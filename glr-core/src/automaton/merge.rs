//! Number the final states, and merge those that differ only in the
//! lookaheads of their reductions.
//!
//! A canonical LR(1) automaton repeats each state once per following context.
//! For the grammar of a real language that is ten or more copies. Like
//! Tree-sitter, this joins copies whose rows agree wherever both have an
//! action. A joined state may reduce on a token that one copy rejected. The
//! parser still reports the error before it shifts that token.

use super::rows::{Row, Rows, Step};
use crate::canonical::{CanonicalCollection, Core};
use crate::lr_items::MAX_STATES;
use crate::{Action, ActionCell, GLRError};
use adze_ir::{StateId, SymbolId};
use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::collections::BTreeSet;

/// Pairs `(added, present)` of tokens where offering `added` in a state that
/// already accepts `present` can change which token the lexer returns.
pub type LexicalInterference = BTreeSet<(SymbolId, SymbolId)>;

/// A shift holds its target beside the bit that marks a reduction.
const MAX_SHIFT_TARGETS: usize = 1 << 15;

pub(super) struct Merger<'a> {
    pub(super) rows: &'a Rows,
    pub(super) collection: &'a CanonicalCollection<'a>,
    /// Symbol of each action column.
    pub(super) symbols: &'a [SymbolId],
    pub(super) externals: &'a BTreeSet<SymbolId>,
    pub(super) extras: &'a [SymbolId],
}

/// The canonical states behind each final state, which are the group's
/// number. Members are in ascending order and have one shape.
pub(super) struct Groups {
    members: Vec<Vec<usize>>,
    group_of: Vec<usize>,
}

impl Groups {
    /// One canonical state behind each final state.
    pub(super) fn first_members(&self) -> impl Iterator<Item = usize> + '_ {
        self.members
            .iter()
            .map(|group| group.first().copied().unwrap_or_default())
    }

    /// The canonical states behind each final state.
    pub(super) fn members(&self) -> impl Iterator<Item = &[usize]> + '_ {
        self.members.iter().map(Vec::as_slice)
    }

    /// Build the rows of the final states.
    pub(super) fn tables(&self, merger: &Merger<'_>) -> (Vec<Vec<ActionCell>>, Vec<Vec<StateId>>) {
        // The number of groups was checked, so each one fits a state number.
        let state = |canonical: u32| {
            let group = self.group_of.get(canonical as usize);
            StateId(group.map_or(0, |group| *group as u16))
        };
        let width = merger.symbols.len();
        self.members
            .iter()
            .map(|group| {
                let mut actions = vec![ActionCell::new(); width];
                let mut gotos = vec![StateId(0); width];
                let Some(&first) = group.first() else {
                    return (actions, gotos);
                };
                // All members lead to the same groups.
                let targets = merger.collection.targets(first);
                for (column, target) in merger.columns(first).iter().zip(targets) {
                    if let Some(goto) = column.and_then(|column| gotos.get_mut(column)) {
                        *goto = state(*target);
                    }
                }
                let action = |step: &Step| match step {
                    Step::Shift(to) | Step::Repeat(to) => Action::Shift(
                        targets
                            .get(*to as usize)
                            .map_or(StateId(0), |to| state(*to)),
                    ),
                    Step::Skip => Action::Shift(state(first as u32)),
                    Step::Reduce(rule) => Action::Reduce(*rule),
                    Step::Accept => Action::Accept,
                };
                let rows: IndexSet<usize, FxBuildHasher> = group
                    .iter()
                    .filter_map(|member| merger.rows.row_of.get(*member).copied())
                    .collect();
                for row in rows.iter().filter_map(|row| merger.rows.rows.get(*row)) {
                    for (column, steps) in row.cells() {
                        if let Some(cell) = actions.get_mut(column)
                            && cell.is_empty()
                        {
                            *cell = steps.iter().map(|(_, step)| action(step)).collect();
                        }
                    }
                }
                (actions, gotos)
            })
            .unzip()
    }
}

impl Merger<'_> {
    /// Every canonical state becomes a final state. The caller limited how
    /// many there are.
    pub(super) fn keep_all(&self) -> Groups {
        let states = 0..self.collection.len();
        Groups {
            members: states.clone().map(|state| vec![state]).collect(),
            group_of: states.collect(),
        }
    }

    /// Tree-sitter always offers a keyword beside the word token. So a name
    /// that is a keyword elsewhere can become an error. Adze only does that,
    /// for the pairs in `keywords`, if there are too many states otherwise.
    ///
    /// States with different numbers in `reference` stay apart.
    pub(super) fn merge(
        &self,
        interference: &LexicalInterference,
        keywords: &LexicalInterference,
        reference: &[usize],
    ) -> Result<Groups, GLRError> {
        let mut groups = self.merge_by(interference, reference);
        if groups.members.len() > MAX_SHIFT_TARGETS && !keywords.is_disjoint(interference) {
            let rest = interference.difference(keywords).copied().collect();
            groups = self.merge_by(&rest, reference);
        }
        let Groups {
            mut members,
            mut group_of,
        } = groups;
        if members.len() > MAX_STATES {
            return Err(GLRError::StateMachine(format!(
                "State ID overflow: {} LR(1) states remain after merging {}",
                members.len(),
                group_of.len()
            )));
        }
        // Keep discovery order, which also keeps the initial state first.
        members.sort_unstable_by_key(|group| group.first().copied());
        assign(&members, &mut group_of);
        Ok(Groups { members, group_of })
    }

    fn merge_by(&self, interference: &LexicalInterference, reference: &[usize]) -> Groups {
        let facts = Facts::new(self, interference);
        let mut groups = self.candidates(reference);
        self.split_by_row(&mut groups, &facts);
        self.split_by_target(&mut groups.members, &mut groups.group_of);
        groups
    }

    /// The items of a state that have read something.
    pub(super) fn kernel(&self, state: usize) -> impl Iterator<Item = Core> + '_ {
        let shape = self.collection.shape_of(state);
        shape
            .into_iter()
            .flat_map(|shape| self.collection.cores(shape))
            .map(|(core, _)| *core)
            .filter(|(_, position)| *position > 0)
    }

    /// Column of each transition of a state.
    fn columns(&self, state: usize) -> &[Option<usize>] {
        self.collection
            .shape_of(state)
            .and_then(|shape| self.rows.columns.get(shape))
            .map_or(&[], Vec::as_slice)
    }

    /// Candidates share every rule and dot position, so they also leave
    /// through the same symbols.
    fn candidates(&self, reference: &[usize]) -> Groups {
        let alone: Vec<bool> = self
            .rows
            .rows
            .iter()
            .map(|row| self.expects_extra(row))
            .collect();
        let mut shared: IndexMap<_, Vec<usize>, FxBuildHasher> = IndexMap::default();
        let mut members = Vec::new();
        for (state, row) in self.rows.row_of.iter().enumerate() {
            // The runtime recognizes a skipped extra by a shift to the same
            // state. Merging must not turn a real shift of such a token into
            // that shape, so its source stays alone.
            let alone = alone.get(*row).copied().unwrap_or(true);
            let shape = self.collection.shape_of(state);
            if alone {
                members.push(vec![state]);
            } else {
                let key = (shape, reference.get(state));
                shared.entry(key).or_default().push(state);
            }
        }
        members.extend(shared.into_values());
        let mut group_of = vec![0; self.collection.len()];
        assign(&members, &mut group_of);
        Groups { members, group_of }
    }

    fn expects_extra(&self, row: &Row) -> bool {
        row.steps.iter().any(|(column, step)| {
            !matches!(step, Step::Repeat(_) | Step::Skip)
                && self
                    .symbols
                    .get(*column)
                    .is_some_and(|symbol| self.extras.contains(symbol))
        })
    }

    /// Members that lead to different groups cannot stay together. Return
    /// those that can, in the order of their first member.
    fn by_target(&self, group: &[usize], group_of: &[usize]) -> Vec<Vec<usize>> {
        let mut parts: IndexMap<Vec<usize>, Vec<usize>, FxBuildHasher> = IndexMap::default();
        for &state in group {
            let targets = self
                .columns(state)
                .iter()
                .zip(self.collection.targets(state));
            let key = targets
                .filter(|(column, _)| column.is_some())
                .map(|(_, target)| group_of.get(*target as usize).copied().unwrap_or(0))
                .collect();
            parts.entry(key).or_default().push(state);
        }
        parts.into_values().collect()
    }

    /// Split each group until its members agree wherever two have an action
    /// and none keeps another from gaining one. A member moves out if it
    /// disagrees with an earlier one that stays.
    fn split_by_row(&self, groups: &mut Groups, facts: &Facts) {
        let columns = RowColumns::of_all(&self.rows.rows, facts);
        let mut members = Vec::with_capacity(groups.members.len());
        for group in &groups.members {
            if group.len() < 2 {
                members.push(group.clone());
                continue;
            }
            for part in self.by_target(group, &groups.group_of) {
                // Most members share their row, so compare each of them once.
                let mut distinct: IndexMap<_, Vec<usize>, FxBuildHasher> = IndexMap::default();
                for state in part {
                    let row = self.rows.row_of.get(state).copied();
                    distinct.entry(row).or_default().push(state);
                }
                let mut rest: Vec<_> = distinct.into_values().collect();
                while !rest.is_empty() {
                    let mut kept = Vec::new();
                    let mut joined = Joined::new(facts);
                    rest.retain_mut(|states| {
                        let stays = states.first().is_some_and(|&state| {
                            let row = self.rows.row_of.get(state).copied();
                            row.and_then(|row| {
                                Some(Member {
                                    row: self.rows.rows.get(row)?,
                                    columns: columns.get(row)?,
                                })
                            })
                            .is_some_and(|member| joined.admit(&member))
                        });
                        if stays || kept.is_empty() {
                            kept.append(states);
                        }
                        !states.is_empty()
                    });
                    kept.sort_unstable();
                    members.push(kept);
                }
            }
        }
        assign(&members, &mut groups.group_of);
        groups.members = members;
    }

    /// Splitting one group can separate the targets of another, so repeat
    /// for the sources of every state that moved.
    pub(super) fn split_by_target(&self, members: &mut Vec<Vec<usize>>, group_of: &mut [usize]) {
        let sources = Sources::new(self.collection);
        let mut dirty: BTreeSet<usize> = (0..members.len()).collect();
        while !dirty.is_empty() {
            let mut moved = Vec::new();
            for index in std::mem::take(&mut dirty) {
                let Some(group) = members.get_mut(index).filter(|g| g.len() > 1) else {
                    continue;
                };
                let group = std::mem::take(group);
                let mut parts = self.by_target(&group, group_of).into_iter();
                if let Some(slot) = members.get_mut(index) {
                    *slot = parts.next().unwrap_or_default();
                }
                for part in parts {
                    moved.extend(part.iter().map(|state| (*state, members.len())));
                    members.push(part);
                }
            }
            for &(state, group) in &moved {
                if let Some(slot) = group_of.get_mut(state) {
                    *slot = group;
                }
            }
            for (state, _) in moved {
                let sources = sources.of(state).iter();
                dirty.extend(sources.filter_map(|source| group_of.get(*source as usize)));
            }
        }
    }
}

/// The states that lead to each state.
struct Sources {
    /// Where the sources of each state end.
    ends: Vec<usize>,
    sources: Vec<u32>,
}

impl Sources {
    fn new(collection: &CanonicalCollection<'_>) -> Self {
        let mut ends = vec![0; collection.len()];
        for state in 0..collection.len() {
            for target in collection.targets(state) {
                if let Some(count) = ends.get_mut(*target as usize) {
                    *count += 1;
                }
            }
        }
        let mut total = 0;
        for end in &mut ends {
            total += *end;
            *end = total - *end;
        }
        // Each entry now holds a start. Filling the slots moves it to the end.
        let mut sources = vec![0; total];
        for (source, state) in (0u32..).zip(0..collection.len()) {
            for target in collection.targets(state) {
                if let Some(next) = ends.get_mut(*target as usize) {
                    if let Some(slot) = sources.get_mut(*next) {
                        *slot = source;
                    }
                    *next += 1;
                }
            }
        }
        Self { ends, sources }
    }

    fn of(&self, state: usize) -> &[u32] {
        let start = state
            .checked_sub(1)
            .and_then(|before| self.ends.get(before));
        let end = self.ends.get(state).copied().unwrap_or_default();
        self.sources
            .get(start.copied().unwrap_or_default()..end)
            .unwrap_or_default()
    }
}

/// One bit per action column.
type Columns = Vec<u64>;

fn insert(columns: &mut Columns, column: usize) {
    if let Some(word) = columns.get_mut(column / 64) {
        *word |= 1 << (column % 64);
    }
}

fn overlap(left: &Columns, right: &Columns) -> bool {
    left.iter().zip(right).any(|(a, b)| a & b != 0)
}

fn add(into: &mut Columns, from: &Columns) {
    for (into, from) in into.iter_mut().zip(from) {
        *into |= from;
    }
}

/// The rows that stay together so far.
pub(super) struct Joined<'r> {
    /// Columns that at least one of them occupies.
    present: Columns,
    /// Columns that at least one of them neither occupies nor may gain.
    refused: Columns,
    cells: FxHashMap<usize, &'r [(usize, Step)]>,
}

impl<'r> Joined<'r> {
    pub(super) fn new(facts: &Facts) -> Self {
        Self {
            present: facts.no_columns(),
            refused: facts.no_columns(),
            cells: FxHashMap::default(),
        }
    }

    /// Add a row that may not gain the columns in `keeps_out`, unless it
    /// disagrees with a row that is already here.
    pub(super) fn admit(&mut self, member: &Member<'r>) -> bool {
        let Member { row, columns } = member;
        if overlap(&columns.present, &self.refused)
            || overlap(&self.present, &columns.refused)
            || (row.cells())
                .any(|(column, cell)| self.cells.get(&column).is_some_and(|known| *known != cell))
        {
            return false;
        }
        add(&mut self.present, &columns.present);
        add(&mut self.refused, &columns.refused);
        self.cells.reserve(row.cells().count());
        self.cells.extend(row.cells());
        true
    }
}

/// The columns that decide which rows one can stay with.
pub(super) struct RowColumns {
    present: Columns,
    /// Columns that it neither occupies nor may gain.
    refused: Columns,
}

impl RowColumns {
    pub(super) fn of_all(rows: &[Row], facts: &Facts) -> Vec<Self> {
        let columns = rows.iter().map(|row| {
            let mut present = facts.no_columns();
            for (column, _) in &row.steps {
                insert(&mut present, *column);
            }
            let mut refused = facts.keeps_out(row);
            for (refused, present) in refused.iter_mut().zip(&present) {
                *refused &= !present;
            }
            Self { present, refused }
        });
        columns.collect()
    }
}

/// A row with its columns.
pub(super) struct Member<'r> {
    pub(super) row: &'r Row,
    pub(super) columns: &'r RowColumns,
}

impl Member<'_> {
    /// Whether the two rows alone could stay together, as [`Joined::admit`]
    /// decides it.
    pub(super) fn agrees(&self, other: &Self) -> bool {
        if overlap(&self.columns.present, &other.columns.refused)
            || overlap(&other.columns.present, &self.columns.refused)
        {
            return false;
        }
        // Steps are sorted by column.
        let mut cells = other.row.cells().peekable();
        self.row.cells().all(|(column, cell)| {
            while cells.next_if(|(next, _)| *next < column).is_some() {}
            cells
                .next_if(|(next, _)| *next == column)
                .is_none_or(|(_, known)| known == cell)
        })
    }
}

/// What the lexer allows, by action column. Each stack lexes for itself, so
/// only the tokens of one state matter to each other.
pub(super) struct Facts {
    words: usize,
    /// Columns that would take input from a token.
    beaten_by: Vec<Columns>,
    externals: Columns,
}

impl Facts {
    pub(super) fn new(merger: &Merger<'_>, interference: &LexicalInterference) -> Self {
        let words = merger.symbols.len().div_ceil(64);
        let mut column_of: FxHashMap<SymbolId, usize> = FxHashMap::default();
        let mut externals = vec![0; words];
        for (column, symbol) in merger.symbols.iter().enumerate() {
            column_of.insert(*symbol, column);
            if merger.externals.contains(symbol) {
                insert(&mut externals, column);
            }
        }
        let mut beaten_by = vec![vec![0; words]; merger.symbols.len()];
        for (added, present) in interference {
            if let (Some(&added), Some(&present)) = (column_of.get(added), column_of.get(present))
                && let Some(beaten_by) = beaten_by.get_mut(present)
            {
                insert(beaten_by, added);
            }
        }
        Self {
            words,
            beaten_by,
            externals,
        }
    }

    fn no_columns(&self) -> Columns {
        vec![0; self.words]
    }

    /// Columns that a state with this row may not gain.
    fn keeps_out(&self, row: &Row) -> Columns {
        // A scanner decides from the whole set of tokens it is offered.
        let mut columns = self.externals.clone();
        for (column, _) in &row.steps {
            if let Some(beaten_by) = self.beaten_by.get(*column) {
                add(&mut columns, beaten_by);
            }
        }
        columns
    }
}

pub(super) fn assign(groups: &[Vec<usize>], group_of: &mut [usize]) {
    for (index, group) in groups.iter().enumerate() {
        for &state in group {
            if let Some(slot) = group_of.get_mut(state) {
                *slot = index;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::RuleId;

    #[test]
    fn two_rows_agree_exactly_when_one_admits_the_other() {
        // Offering column 2 would take input from column 0. Column 3 belongs to
        // the scanner.
        let facts = Facts {
            words: 1,
            beaten_by: vec![vec![0b100], vec![0], vec![0], vec![0]],
            externals: vec![0b1000],
        };
        let cells = [None, Some(Step::Reduce(RuleId(1))), Some(Step::Accept)];
        let mut rows = Vec::new();
        for mut number in 0..81usize {
            let mut steps = Vec::new();
            for column in 0..4 {
                let step = cells.get(number % 3).copied().flatten();
                steps.extend(step.map(|step| (column, step)));
                number /= 3;
            }
            rows.push(Row { steps });
        }
        let columns = RowColumns::of_all(&rows, &facts);
        let members: Vec<_> = rows
            .iter()
            .zip(&columns)
            .map(|(row, columns)| Member { row, columns })
            .collect();
        let mut agreeing = 0;
        for left in &members {
            for right in &members {
                let mut joined = Joined::new(&facts);
                assert!(joined.admit(left));
                assert_eq!(left.agrees(right), joined.admit(right));
                agreeing += usize::from(left.agrees(right));
            }
        }
        assert!((82..81 * 81).contains(&agreeing), "{agreeing}");
    }
}
