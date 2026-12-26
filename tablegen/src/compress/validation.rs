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
