//! Merge states that differ only in the lookaheads of their reductions.
//!
//! A canonical LR(1) automaton repeats each state once per following context.
//! For the grammar of a real language that is ten or more copies. Like
//! Tree-sitter, this joins copies whose rows agree wherever both have an
//! action. A joined state may reduce on a token that one copy rejected. The
//! parser still reports the error before it shifts that token.

use crate::canonical::CanonicalCollection;
use crate::{Action, ActionCell};
use adze_ir::{StateId, SymbolId};
use indexmap::IndexMap;
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::collections::BTreeSet;

/// Pairs `(added, present)` of tokens where offering `added` in a state that
/// already accepts `present` can change which token the lexer returns.
pub type LexicalInterference = BTreeSet<(SymbolId, SymbolId)>;

pub(super) struct Merger<'a> {
    pub(super) actions: &'a [Vec<ActionCell>],
    pub(super) gotos: &'a [Vec<StateId>],
    pub(super) collection: &'a CanonicalCollection<'a>,
    /// Symbol of each action column.
    pub(super) symbols: &'a [SymbolId],
    pub(super) externals: &'a BTreeSet<SymbolId>,
    pub(super) extras: &'a BTreeSet<SymbolId>,
    pub(super) interference: &'a LexicalInterference,
}

/// The new number of every old state, and one old member per new state.
pub(super) struct Merged {
    pub(super) state_of: Vec<u16>,
    pub(super) members: Vec<Vec<usize>>,
}

impl Merged {
    /// Build the rows of the new states.
    pub(super) fn apply(
        &self,
        actions: &[Vec<ActionCell>],
        gotos: &[Vec<StateId>],
    ) -> (Vec<Vec<ActionCell>>, Vec<Vec<StateId>>) {
        let renumber = |state: &StateId| {
            StateId(
                self.state_of
                    .get(usize::from(state.0))
                    .copied()
                    .unwrap_or(state.0),
            )
        };
        let mut action_rows = Vec::with_capacity(self.members.len());
        let mut goto_rows = Vec::with_capacity(self.members.len());
        for group in &self.members {
            let mut action_row: Vec<ActionCell> = Vec::new();
            let mut goto_row: Vec<StateId> = Vec::new();
            for &member in group {
                let (Some(old_actions), Some(old_gotos)) = (actions.get(member), gotos.get(member))
                else {
                    continue;
                };
                action_row.resize(old_actions.len(), ActionCell::new());
                goto_row.resize(old_gotos.len(), StateId(0));
                for (new, old) in action_row.iter_mut().zip(old_actions) {
                    if new.is_empty() {
                        new.extend(old.iter().map(|action| match action {
                            Action::Shift(to) => Action::Shift(renumber(to)),
                            other => other.clone(),
                        }));
                    }
                }
                for (new, old) in goto_row.iter_mut().zip(old_gotos) {
                    if new.0 == 0 {
                        *new = renumber(old);
                    }
                }
            }
            action_rows.push(action_row);
            goto_rows.push(goto_row);
        }
        (action_rows, goto_rows)
    }
}

impl Merger<'_> {
    pub(super) fn run(&self) -> Merged {
        let facts = Facts::new(self);
        let mut groups = self.cores();
        let mut group_of = vec![0; self.actions.len()];
        assign(&groups, &mut group_of);
        // Splitting one group can separate the targets of another, so repeat
        // until every group is stable. Each round only adds groups.
        loop {
            let before = groups.len();
            let mut cells = Cells::default();
            let mut next = Vec::with_capacity(before);
            for group in groups {
                if group.len() < 2 {
                    next.push(group);
                } else {
                    self.split(&group, &group_of, &facts, &mut cells, &mut next);
                }
            }
            groups = next;
            assign(&groups, &mut group_of);
            if groups.len() == before {
                break;
            }
        }
        // Keep discovery order, which also keeps the initial state first.
        groups.sort_unstable_by_key(|group| group.first().copied());
        let mut state_of = vec![0u16; self.actions.len()];
        for (new, group) in (0u16..).zip(&groups) {
            for &old in group {
                if let Some(slot) = state_of.get_mut(old) {
                    *slot = new;
                }
            }
        }
        Merged {
            state_of,
            members: groups,
        }
    }

    /// Candidates share every rule and dot position.
    fn cores(&self) -> Vec<Vec<usize>> {
        let mut seen: FxHashMap<Vec<(u16, usize)>, usize> = FxHashMap::default();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for state in 0..self.collection.len() {
            let core: Vec<_> = self
                .collection
                .cores(StateId(state as u16))
                .into_iter()
                .flatten()
                .filter(|((_, position), _)| *position > 0)
                .map(|((rule, position), _)| (rule.0, *position))
                .collect();
            // The runtime recognizes a skipped extra by a shift to the same
            // state. Merging must not turn a real shift of such a token into
            // that shape, so its source stays alone.
            if core.is_empty() || self.shifts_extra(state) {
                groups.push(vec![state]);
                continue;
            }
            let next = groups.len();
            let index = *seen.entry(core).or_insert(next);
            match groups.get_mut(index) {
                Some(group) => group.push(state),
                None => groups.push(vec![state]),
            }
        }
        groups
    }

    fn shifts_extra(&self, state: usize) -> bool {
        let Some(row) = self.actions.get(state) else {
            return true;
        };
        row.iter().zip(self.symbols).any(|(cell, symbol)| {
            self.extras.contains(symbol)
                && cell.iter().any(
                    |action| !matches!(action, Action::Shift(to) if usize::from(to.0) == state),
                )
        })
    }

    /// Move each member that disagrees with an earlier one to a new group.
    /// The members that remain are pairwise compatible, so a column has at
    /// most one distinct cell among them.
    fn split(
        &self,
        group: &[usize],
        group_of: &[usize],
        facts: &Facts,
        cells: &mut Cells,
        out: &mut Vec<Vec<usize>>,
    ) {
        // Equal rows always stay together, so compare each of them once.
        let mut distinct: IndexMap<Row, Vec<usize>, FxBuildHasher> = IndexMap::default();
        for &state in group {
            let row = self.row(state, group_of, facts, cells);
            distinct.entry(row).or_default().push(state);
        }
        let mut rest: Vec<_> = distinct.into_iter().collect();
        while !rest.is_empty() {
            let mut kept: Vec<(Row, Vec<usize>)> = Vec::new();
            let mut moved = Vec::new();
            for (row, states) in rest {
                if kept.iter().all(|(other, _)| facts.compatible(other, &row)) {
                    kept.push((row, states));
                } else {
                    moved.push((row, states));
                }
            }
            let mut kept: Vec<_> = kept.into_iter().flat_map(|(_, states)| states).collect();
            kept.sort_unstable();
            out.push(kept);
            rest = moved;
        }
    }

    /// Describe what `state` does in terms of the current groups.
    fn row(&self, state: usize, group_of: &[usize], facts: &Facts, cells: &mut Cells) -> Row {
        let target = |action: &Action| match action {
            Action::Shift(to) if usize::from(to.0) == state => (0, usize::MAX),
            Action::Shift(to) => (0, group_of.get(usize::from(to.0)).copied().unwrap_or(0)),
            Action::Reduce(rule) => (1, usize::from(rule.0)),
            Action::Accept => (2, 0),
            _ => (3, 0),
        };
        let mut present = facts.no_columns();
        let mut actions = Vec::new();
        for (column, cell) in self.actions.get(state).into_iter().flatten().enumerate() {
            if !cell.is_empty() {
                insert(&mut present, column);
                actions.push((column, cells.number(cell.iter().map(target).collect())));
            }
        }
        // Zero marks a missing transition. The initial state has no source.
        let gotos = self.gotos.get(state).into_iter().flatten().enumerate();
        let gotos = gotos
            .filter(|(_, to)| to.0 != 0)
            .map(|(column, to)| {
                (
                    column,
                    group_of.get(usize::from(to.0)).copied().unwrap_or(0),
                )
            })
            .collect();
        Row {
            entered_by: facts.entered_by.get(state).copied().flatten(),
            present,
            actions,
            gotos,
        }
    }
}

/// One bit per action column.
type Columns = Vec<u64>;

fn insert(columns: &mut Columns, column: usize) {
    if let Some(word) = columns.get_mut(column / 64) {
        *word |= 1 << (column % 64);
    }
}

fn contains(columns: &Columns, column: usize) -> bool {
    columns
        .get(column / 64)
        .is_some_and(|word| word & (1 << (column % 64)) != 0)
}

fn overlap(left: &Columns, right: &Columns) -> bool {
    left.iter().zip(right).any(|(a, b)| a & b != 0)
}

/// Numbers for the distinct action cells of one round.
#[derive(Default)]
struct Cells(FxHashMap<Vec<(u8, usize)>, usize>);

impl Cells {
    fn number(&mut self, cell: Vec<(u8, usize)>) -> usize {
        let next = self.0.len();
        *self.0.entry(cell).or_insert(next)
    }
}

/// The occupied cells of one state, by column.
#[derive(PartialEq, Eq, Hash)]
struct Row {
    entered_by: Option<SymbolId>,
    present: Columns,
    actions: Vec<(usize, usize)>,
    gotos: Vec<(usize, usize)>,
}

/// What the lexer allows, by action column.
///
/// The lexer runs right after the active stacks shifted a token, so the states
/// that lex at one position were all entered by the same token. A token that
/// would beat one accepted in any of those states stays out of all of them.
/// This is stricter than the driver needs since each stack reads its own token
/// (#928).
struct Facts {
    words: usize,
    /// Columns that a token would take input from.
    beats: Vec<Columns>,
    externals: Columns,
    /// The token that enters each state, if one does.
    entered_by: Vec<Option<SymbolId>>,
    /// Columns that no state entered by the token may gain.
    refused: FxHashMap<SymbolId, Columns>,
}

impl Facts {
    fn new(merger: &Merger<'_>) -> Self {
        let words = merger.symbols.len().div_ceil(64);
        let mut column_of: FxHashMap<SymbolId, usize> = FxHashMap::default();
        let mut externals = vec![0; words];
        for (column, symbol) in merger.symbols.iter().enumerate() {
            column_of.insert(*symbol, column);
            if merger.externals.contains(symbol) {
                insert(&mut externals, column);
            }
        }
        let mut beats = vec![vec![0; words]; merger.symbols.len()];
        for (added, present) in merger.interference {
            if let (Some(&added), Some(&present)) = (column_of.get(added), column_of.get(present))
                && let Some(beaten) = beats.get_mut(added)
            {
                insert(beaten, present);
            }
        }
        let mut facts = Self {
            words,
            beats,
            externals,
            entered_by: vec![None; merger.actions.len()],
            refused: FxHashMap::default(),
        };
        // One stack lexes for itself, so nothing is shared.
        if merger.actions.iter().flatten().any(|cell| cell.len() > 1) {
            facts.share_tokens(merger);
        }
        facts
    }

    fn no_columns(&self) -> Columns {
        vec![0; self.words]
    }

    /// Merging joins only states that the same token enters. The accepted
    /// tokens behind each entering token therefore stay the same throughout.
    fn share_tokens(&mut self, merger: &Merger<'_>) {
        for (state, row) in merger.actions.iter().enumerate() {
            for (cell, symbol) in row.iter().zip(merger.symbols) {
                for action in cell {
                    if let Action::Shift(to) = action
                        && usize::from(to.0) != state
                        && let Some(entry) = self.entered_by.get_mut(usize::from(to.0))
                    {
                        *entry = Some(*symbol);
                    }
                }
            }
        }
        // One stack can skip an extra that another one shifts. The first
        // stays in its state, so it lexes together with the second.
        let mut beside_extra = self.no_columns();
        let mut accepted: FxHashMap<SymbolId, Columns> = FxHashMap::default();
        for (token, row) in self.entered_by.iter().zip(merger.actions) {
            let Some(token) = token else { continue };
            let present = accepted.entry(*token).or_insert_with(|| self.no_columns());
            for (column, cell) in row.iter().enumerate() {
                if !cell.is_empty() {
                    insert(present, column);
                    if merger.extras.contains(token) {
                        insert(&mut beside_extra, column);
                    }
                }
            }
        }
        for (token, present) in accepted {
            let mut refused = self.no_columns();
            for (added, beaten) in self.beats.iter().enumerate() {
                let any = merger.extras.contains(&token) && beaten.iter().any(|word| *word != 0);
                if any || overlap(beaten, &present) || overlap(beaten, &beside_extra) {
                    insert(&mut refused, added);
                }
            }
            self.refused.insert(token, refused);
        }
    }

    fn compatible(&self, left: &Row, right: &Row) -> bool {
        pairs(&left.gotos, &right.gotos).all(|pair| match pair {
            (_, Some(a), Some(b)) => a == b,
            _ => true,
        }) && pairs(&left.actions, &right.actions).all(|pair| match pair {
            (_, Some(a), Some(b)) => a == b,
            (column, Some(_), None) => self.can_add(column, right),
            (column, None, _) => self.can_add(column, left),
        })
    }

    fn can_add(&self, column: usize, row: &Row) -> bool {
        let refused = row.entered_by.and_then(|token| self.refused.get(&token));
        // A scanner decides from the whole set of tokens it is offered.
        !contains(&self.externals, column)
            && !refused.is_some_and(|refused| contains(refused, column))
            && self
                .beats
                .get(column)
                .is_none_or(|beaten| !overlap(beaten, &row.present))
    }
}

/// Walk two sorted sparse rows together.
fn pairs<'a>(
    left: &'a [(usize, usize)],
    right: &'a [(usize, usize)],
) -> impl Iterator<Item = (usize, Option<usize>, Option<usize>)> + 'a {
    let (mut left, mut right) = (left.iter().peekable(), right.iter().peekable());
    std::iter::from_fn(move || {
        let column = match (left.peek(), right.peek()) {
            (Some(a), Some(b)) => a.0.min(b.0),
            (Some(one), None) | (None, Some(one)) => one.0,
            (None, None) => return None,
        };
        let a = left.next_if(|cell| cell.0 == column).map(|cell| cell.1);
        let b = right.next_if(|cell| cell.0 == column).map(|cell| cell.1);
        Some((column, a, b))
    })
}

fn assign(groups: &[Vec<usize>], group_of: &mut [usize]) {
    for (index, group) in groups.iter().enumerate() {
        for &state in group {
            if let Some(slot) = group_of.get_mut(state) {
                *slot = index;
            }
        }
    }
}
