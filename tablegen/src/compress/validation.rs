//! Validate complete rows against the automaton passed to the public checker.
//! The caller has already checked row counts, offsets and entry bounds.

use super::{CompressedGotoEntry, CompressedTables, abi_leaf_actions, validate_abi_cell};
use crate::{Result, TableGenError};
use adze_glr_core::{Action, ParseTable};

fn row<'a, T>(data: &'a [T], offsets: &[u16], state: usize) -> Result<&'a [T]> {
    let Some(&[start, end]) = offsets.get(state..=state + 1) else {
        return Err(TableGenError::InvalidTable(format!(
            "missing compressed offsets for row {state}"
        )));
    };
    data.get(usize::from(start)..usize::from(end))
        .ok_or_else(|| TableGenError::InvalidTable(format!("invalid compressed row {state}")))
}

// An ordinary table has at most 65,535 explicitly encoded actions.
// Bound the extra prefix search independently of grammar-provided
// widths. The direct shift and nullable EOF checks require no search.
pub(super) const PREFIX_WORK_LIMIT: usize = 262_144;

/// State zero can reduce an empty prefix before the first token of a
/// *nonempty* start. Keep the lookahead fixed and require a real shift.
/// This check only runs when there is no direct shift or nullable EOF.
pub(super) fn can_shift_after_reductions(
    table: &ParseTable,
    column: usize,
    budget: &mut usize,
) -> Result<bool> {
    use adze_ir::{StateId, SymbolId};
    use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};

    // A stack at byte zero is represented by its top state and predecessor
    // edges. A pending reduction waits for a path of exactly rhs_len edges.
    // Reuse each edge and pop request, even for cyclic nullable grammars.
    #[derive(Default)]
    struct Top {
        predecessors: BTreeSet<StateId>,
        waiting: BTreeSet<(SymbolId, u16)>,
    }
    enum Work {
        Read(StateId),
        Reduce(StateId, SymbolId, u16),
    }

    // Limit total queued events across lookaheads, before growing either
    // the agenda or the predecessor graph. One short cycle can otherwise
    // combine every distinct rule LHS with every possible u16 pop length.
    let mut enqueue = |agenda: &mut VecDeque<Work>, event| -> Result<()> {
        *budget = budget.checked_sub(1).ok_or_else(|| TableGenError::Compression(format!(
            "initial reduction search exceeded {PREFIX_WORK_LIMIT} steps at token column {column}"
        )))?;
        agenda.push_back(event);
        Ok(())
    };
    let start = StateId(0);
    let mut tops = BTreeMap::from([(start, Top::default())]);
    let mut work = VecDeque::new();
    enqueue(&mut work, Work::Read(start))?;
    let valid = |state: StateId| {
        state.0 != u16::MAX
            && usize::from(state.0) < table.state_count
            && usize::from(state.0) < table.action_table.len()
    };
    while let Some(step) = work.pop_front() {
        match step {
            Work::Read(state) => {
                let Some(cell) = table
                    .action_table
                    .get(usize::from(state.0))
                    .and_then(|row| row.get(column))
                else {
                    continue;
                };
                validate_abi_cell(cell)?;
                for action in abi_leaf_actions(cell) {
                    match action {
                        Action::Shift(dest) if valid(dest) => return Ok(true),
                        Action::Reduce(id) => {
                            if let Some(rule) = table.rules.get(usize::from(id.0)) {
                                enqueue(&mut work, Work::Reduce(state, rule.lhs, rule.rhs_len))?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Work::Reduce(base, lhs, 0) => {
                let Some(next) = table.goto(base, lhs).filter(|state| valid(*state)) else {
                    continue;
                };
                let top = match tops.entry(next) {
                    Entry::Vacant(entry) => {
                        enqueue(&mut work, Work::Read(next))?;
                        entry.insert(Top::default())
                    }
                    Entry::Occupied(entry) => entry.into_mut(),
                };
                if top.predecessors.insert(base) {
                    // An existing reduction can now pop through this new edge.
                    for &(symbol, remaining) in &top.waiting {
                        enqueue(&mut work, Work::Reduce(base, symbol, remaining))?;
                    }
                }
            }
            Work::Reduce(state, lhs, width) => {
                let remaining = width - 1;
                let top = tops.entry(state).or_default();
                if top.waiting.insert((lhs, remaining)) {
                    for &base in &top.predecessors {
                        enqueue(&mut work, Work::Reduce(base, lhs, remaining))?;
                    }
                }
            }
        }
    }
    Ok(false)
}

impl CompressedTables {
    pub(super) fn check_row_contents(&self, source: &ParseTable) -> Result<()> {
        for (state, (actions, gotos)) in source
            .action_table
            .iter()
            .zip(&source.goto_table)
            .enumerate()
        {
            // Even empty cells get a checked column number in the producer.
            // Older callers can omit the reverse map entirely.
            if actions.len() > usize::from(u16::MAX) + 1
                || actions.len() > source.symbol_count
                || (!source.index_to_symbol.is_empty()
                    && actions.len() > source.index_to_symbol.len())
            {
                return Err(TableGenError::InvalidTable(format!(
                    "action row {state} exceeds the source column domain with {} cells",
                    actions.len()
                )));
            }
            if !matches!(
                self.action_table.default_actions.get(state),
                Some(Action::Error)
            ) {
                return Err(TableGenError::Compression(format!(
                    "action row {state} must use the explicit-action default Error"
                )));
            }
            // The compressor preserves cell and alternative order and emits
            // syntax RuleIds. Equal production metadata cannot replace a rule.
            let mut entries = row(
                &self.action_table.data,
                &self.action_table.row_offsets,
                state,
            )?
            .iter();
            for (column, cell) in actions.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                validate_abi_cell(cell)?;
                for expected in abi_leaf_actions(cell) {
                    if !entries.next().is_some_and(|entry| {
                        usize::from(entry.symbol) == column && entry.action == expected
                    }) {
                        return Err(TableGenError::Compression(format!(
                            "action row {state} differs from the source at column {column}"
                        )));
                    }
                }
            }
            if entries.next().is_some() {
                return Err(TableGenError::Compression(format!(
                    "action row {state} has trailing entries"
                )));
            }

            // Advance over the existing storage row. Direct symbol and
            // mapped GOTO layouts can have different widths. Never allocate
            // an expanded row from caller-provided run lengths.
            let mut remaining = gotos.as_slice();
            for entry in row(&self.goto_table.data, &self.goto_table.row_offsets, state)? {
                let (target, count) = match *entry {
                    CompressedGotoEntry::Single(id) => (id, 1),
                    CompressedGotoEntry::RunLength { state, count } => (state, usize::from(count)),
                };
                let Some((run, tail)) = remaining.split_at_checked(count) else {
                    return Err(TableGenError::Compression(format!(
                        "goto row {state} exceeds its source width {}",
                        gotos.len()
                    )));
                };
                if let Some(index) = run.iter().position(|value| value.0 != target) {
                    return Err(TableGenError::Compression(format!(
                        "goto row {state} differs from the source at column {}",
                        gotos.len() - remaining.len() + index
                    )));
                }
                remaining = tail;
            }
            if !remaining.is_empty() {
                return Err(TableGenError::Compression(format!(
                    "goto row {state} is missing {} of {} cells",
                    remaining.len(),
                    gotos.len()
                )));
            }
        }
        Ok(())
    }
}
