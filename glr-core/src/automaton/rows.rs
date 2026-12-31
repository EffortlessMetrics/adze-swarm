//! What each state does on each token, before states have their final number.
//!
//! The grammar of a whole language can have 100,000 canonical states and
//! hundreds of symbols, while merging leaves far fewer states. So nothing
//! here holds a cell for every state and symbol. A row depends only on the
//! shape of its state and on the lookaheads of its completed rules, and most
//! states share theirs with others.

use crate::GLRError;
use crate::canonical::{CanonicalCollection, Core};
use crate::lr_items::RuleIndex;
use adze_ir::{RuleId, SymbolId};
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};

/// One action of a state. Unlike [`crate::Action`] it names no other state, so
/// it means the same in every state of a shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Step {
    /// Follow the transition with this position among those of the shape.
    Shift(u32),
    /// Follow such a transition back into the same state.
    Repeat(u32),
    /// Shift an extra that the grammar does not expect here.
    Skip,
    Reduce(RuleId),
    Accept,
}

impl Step {
    pub(super) fn shifts(&self) -> bool {
        matches!(self, Step::Shift(_) | Step::Repeat(_) | Step::Skip)
    }
}

/// A cell with more than one action.
pub(super) struct Conflict<'a> {
    pub(super) column: usize,
    /// Items of the state.
    pub(super) items: &'a [(Core, usize)],
    /// Items of the state that a shift leads to. Skipping an extra leads
    /// nowhere.
    pub(super) shifted: Option<&'a [(Core, usize)]>,
}

pub(super) struct Row {
    /// Actions by column. A cell with several actions takes several entries.
    pub(super) steps: Vec<(usize, Step)>,
}

impl Row {
    /// The columns with an action, each with all of its actions.
    pub(super) fn cells(&self) -> impl Iterator<Item = (usize, &[(usize, Step)])> {
        self.steps
            .chunk_by(|left, right| left.0 == right.0)
            .filter_map(|cell| Some((cell.first()?.0, cell)))
    }
}

pub(super) struct Rows {
    pub(super) rows: Vec<Row>,
    /// The row of each state.
    pub(super) row_of: Vec<usize>,
    /// Column of each transition, by shape.
    pub(super) columns: Vec<Vec<Option<usize>>>,
}

pub(super) struct RowBuilder<'a> {
    pub(super) collection: &'a CanonicalCollection<'a>,
    pub(super) rules: &'a RuleIndex<'a>,
    pub(super) symbol_to_index: &'a BTreeMap<SymbolId, usize>,
    pub(super) extras: &'a [SymbolId],
    /// Its completed rule accepts, and only at the end of input.
    pub(super) augmented_start: SymbolId,
    pub(super) eof: SymbolId,
    /// Rules that are only reduced at the end of input.
    pub(super) ends: Option<&'a BTreeSet<SymbolId>>,
}

/// Everything that a row depends on.
#[derive(PartialEq, Eq, Hash)]
struct RowKey {
    shape: usize,
    /// Lookaheads of the completed rules.
    lookaheads: Vec<u64>,
    /// Transitions that lead back to the state itself.
    loops: Vec<u32>,
}

impl RowBuilder<'_> {
    /// `resolve` picks the actions that remain in a cell with several.
    pub(super) fn build(
        &self,
        resolve: impl Fn(&Conflict<'_>, &mut Vec<Step>),
    ) -> Result<Rows, GLRError> {
        let collection = self.collection;
        let column = |symbol: SymbolId| self.symbol_to_index.get(&symbol).copied();
        let columns: Vec<Vec<_>> = (0..collection.shape_count())
            .map(|shape| collection.symbols(shape).map(column).collect())
            .collect();
        let completed: Vec<Vec<_>> = (0..collection.shape_count())
            .map(|shape| collection.completed(shape).collect())
            .collect();
        let mut known: FxHashMap<RowKey, usize> = FxHashMap::default();
        let mut rows = Vec::new();
        let mut row_of = Vec::with_capacity(collection.len());
        let mut cells = vec![Vec::new(); self.symbol_to_index.len()];
        for state in 0..collection.len() {
            let shape = collection.shape_of(state).unwrap_or_default();
            let completed = completed.get(shape).map(Vec::as_slice).unwrap_or_default();
            let targets = collection.targets(state);
            let key = RowKey {
                shape,
                lookaheads: completed
                    .iter()
                    .flat_map(|(_, slot)| collection.lookaheads(state, *slot))
                    .copied()
                    .collect(),
                loops: (0..)
                    .zip(targets)
                    .filter(|(_, target)| **target as usize == state)
                    .map(|(transition, _)| transition)
                    .collect(),
            };
            if let Some(&row) = known.get(&key) {
                row_of.push(row);
                continue;
            }
            self.shifts(shape, &key.loops, &columns, &mut cells);
            // In Tree-sitter, a reduction also keeps an extra from being skipped.
            let imported = self.ends.is_some();
            if !imported {
                self.skips(&mut cells);
            }
            self.reductions(state, completed, &mut cells)?;
            if imported {
                self.skips(&mut cells);
            }
            let mut steps = Vec::new();
            for (column, cell) in cells.iter_mut().enumerate() {
                if cell.len() > 1 {
                    let shifted = cell.iter().find_map(|step| match step {
                        Step::Shift(to) | Step::Repeat(to) => targets.get(*to as usize),
                        _ => None,
                    });
                    let conflict = Conflict {
                        column,
                        items: collection.cores(shape),
                        shifted: shifted
                            .and_then(|state| collection.shape_of(*state as usize))
                            .map(|shape| collection.cores(shape)),
                    };
                    resolve(&conflict, cell);
                    cell.sort_unstable();
                }
                steps.extend(cell.drain(..).map(|step| (column, step)));
            }
            let row = rows.len();
            rows.push(Row { steps });
            known.insert(key, row);
            row_of.push(row);
        }
        Ok(Rows {
            rows,
            row_of,
            columns,
        })
    }

    fn shifts(
        &self,
        shape: usize,
        loops: &[u32],
        columns: &[Vec<Option<usize>>],
        cells: &mut [Vec<Step>],
    ) {
        let terminal = &self.collection.symbol_is_terminal;
        let symbols = self.collection.symbols(shape);
        let columns = columns.get(shape).into_iter().flatten();
        for ((transition, symbol), column) in (0u32..).zip(symbols).zip(columns) {
            let is_terminal = terminal.get(&symbol).copied().unwrap_or(symbol == self.eof);
            if is_terminal && let Some(cell) = column.and_then(|column| cells.get_mut(column)) {
                cell.push(if loops.contains(&transition) {
                    Step::Repeat(transition)
                } else {
                    Step::Shift(transition)
                });
            }
        }
    }

    /// An extra may appear anywhere. Where the grammar does not expect it,
    /// the parser skips it and stays in the same state.
    fn skips(&self, cells: &mut [Vec<Step>]) {
        for extra in self.extras {
            if let Some(&column) = self.symbol_to_index.get(extra)
                && let Some(cell) = cells.get_mut(column)
                && cell.is_empty()
            {
                cell.push(Step::Skip);
            }
        }
    }

    /// An LR(1) reduction is specific to its item's lookahead, including empty
    /// alternatives. Global FOLLOW would fork on tokens reachable only after a
    /// different prefix.
    fn reductions(
        &self,
        state: usize,
        completed: &[(RuleId, usize)],
        cells: &mut [Vec<Step>],
    ) -> Result<(), GLRError> {
        for &(rule, slot) in completed {
            let source = self
                .rules
                .get(rule)
                .ok_or_else(|| GLRError::StateMachine(format!("Unknown LR(1) rule {}", rule.0)))?;
            let only_at_end = self.ends.is_some_and(|ends| ends.contains(&source.lhs));
            if only_at_end {
                // Its lookaheads are those of what follows the token.
                let cell = self.symbol_to_index.get(&self.eof);
                if let Some(cell) = cell.and_then(|&column| cells.get_mut(column)) {
                    cell.push(Step::Reduce(rule));
                }
                continue;
            }
            let set = self.collection.lookaheads(state, slot);
            for lookahead in self.collection.members(set) {
                let step = if source.lhs != self.augmented_start {
                    Step::Reduce(rule)
                } else if lookahead == self.eof {
                    Step::Accept
                } else {
                    continue;
                };
                if let Some(&column) = self.symbol_to_index.get(&lookahead)
                    && let Some(cell) = cells.get_mut(column)
                    && !cell.contains(&step)
                {
                    cell.push(step);
                }
            }
        }
        Ok(())
    }
}
