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
use crate::lexical_commitment::is_operator;
use crate::lr_items::MAX_STATES;
use crate::{Action, ActionCell, GLRError};
use adze_ir::{StateId, SymbolId, Token, TokenPattern};
use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::collections::BTreeSet;

/// Pairs `(added, present)` of tokens where offering `added` in a state that
/// already accepts `present` can change which token the lexer returns.
pub type LexicalInterference = BTreeSet<(SymbolId, SymbolId)>;

pub(super) struct Merger<'a> {
    pub(super) rows: &'a Rows,
    pub(super) collection: &'a CanonicalCollection<'a>,
    /// Symbol of each action column.
    pub(super) symbols: &'a [SymbolId],
    pub(super) externals: &'a BTreeSet<SymbolId>,
    pub(super) extras: &'a [SymbolId],
    pub(super) tokens: &'a IndexMap<SymbolId, Token>,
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
                            cell.extend(steps.iter().map(|(_, step)| action(step)));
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

    pub(super) fn merge(&self, interference: &LexicalInterference) -> Result<Groups, GLRError> {
        let facts = Facts::new(self, interference);
        let mut groups = self.candidates();
        self.split_by_row(&mut groups, &facts);
        self.split_by_target(&mut groups);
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

    fn row(&self, state: usize) -> Option<&Row> {
        self.rows.rows.get(*self.rows.row_of.get(state)?)
    }

    /// Candidates share every rule and dot position, so they also leave
    /// through the same symbols.
    fn candidates(&self) -> Groups {
        let alone: Vec<bool> = self
            .rows
            .rows
            .iter()
            .map(|row| self.expects_extra(row))
            .collect();
        let mut by_shape = vec![Vec::new(); self.collection.shape_count()];
        let mut members = Vec::new();
        for (state, row) in self.rows.row_of.iter().enumerate() {
            // The runtime recognizes a skipped extra by a shift to the same
            // state. Merging must not turn a real shift of such a token into
            // that shape, so its source stays alone.
            let alone = alone.get(*row).copied().unwrap_or(true);
            let shape = self.collection.shape_of(state);
            match shape.and_then(|shape| by_shape.get_mut(shape)) {
                Some(group) if !alone => group.push(state),
                _ => members.push(vec![state]),
            }
        }
        members.extend(by_shape.into_iter().filter(|group| !group.is_empty()));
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
                    let token = facts.entered_by.get(state).copied().flatten();
                    let row = self.rows.row_of.get(state).copied();
                    distinct.entry((row, token)).or_default().push(state);
                }
                let mut rest: Vec<_> = distinct.into_values().collect();
                while !rest.is_empty() {
                    let mut kept = Vec::new();
                    let mut joined = Joined::new(facts);
                    rest.retain_mut(|states| {
                        let stays = states.first().is_some_and(|&state| {
                            let row = self.row(state);
                            row.is_some_and(|row| {
                                joined.admit(row, facts.keeps_out(Some(state), row))
                            })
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
    fn split_by_target(&self, groups: &mut Groups) {
        let sources = Sources::new(self.collection);
        let mut dirty: BTreeSet<usize> = (0..groups.members.len()).collect();
        while !dirty.is_empty() {
            let mut moved = Vec::new();
            for index in std::mem::take(&mut dirty) {
                let Some(group) = groups.members.get_mut(index).filter(|g| g.len() > 1) else {
                    continue;
                };
                let group = std::mem::take(group);
                let mut parts = self.by_target(&group, &groups.group_of).into_iter();
                if let Some(slot) = groups.members.get_mut(index) {
                    *slot = parts.next().unwrap_or_default();
                }
                for part in parts {
                    moved.extend(part.iter().map(|state| (*state, groups.members.len())));
                    groups.members.push(part);
                }
            }
            for &(state, group) in &moved {
                if let Some(slot) = groups.group_of.get_mut(state) {
                    *slot = group;
                }
            }
            for (state, _) in moved {
                let sources = sources.of(state).iter();
                dirty.extend(sources.filter_map(|source| groups.group_of.get(*source as usize)));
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

fn contains(columns: &Columns, column: usize) -> bool {
    columns
        .get(column / 64)
        .is_some_and(|word| word & (1 << (column % 64)) != 0)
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
    pub(super) fn admit(&mut self, row: &'r Row, mut keeps_out: Columns) -> bool {
        let mut present = vec![0; self.present.len()];
        for (column, _) in &row.steps {
            insert(&mut present, *column);
        }
        for (refused, present) in keeps_out.iter_mut().zip(&present) {
            *refused &= !present;
        }
        if overlap(&present, &self.refused)
            || overlap(&self.present, &keeps_out)
            || row
                .cells()
                .any(|(column, cell)| self.cells.get(&column).is_some_and(|known| *known != cell))
        {
            return false;
        }
        add(&mut self.present, &present);
        add(&mut self.refused, &keeps_out);
        self.cells.extend(row.cells());
        true
    }
}

/// What the lexer allows, by action column.
///
/// The active stacks share a token unless one reads a shorter operator or a
/// token from an external scanner (#928), and the lexer runs right after they
/// shifted one. So the states that lex together were all entered by the same
/// token, by operators that end alike, or some by a scanner token.
/// A token that would beat one accepted in any of those states has to stay out
/// of all of them.
pub(super) struct Facts {
    words: usize,
    /// Columns that would take input from a token.
    beaten_by: Vec<Columns>,
    externals: Columns,
    /// The token that enters each state, if one does.
    entered_by: Vec<Option<SymbolId>>,
    /// Columns that no state entered by the token may gain.
    refused: FxHashMap<SymbolId, Columns>,
}

impl Facts {
    fn new(merger: &Merger<'_>, interference: &LexicalInterference) -> Self {
        let mut facts = Self::lexical(merger, interference);
        facts.entered_by = vec![None; merger.collection.len()];
        // One stack lexes for itself, so nothing is shared.
        let mut cells = merger.rows.rows.iter().flat_map(Row::cells);
        if cells.any(|(_, cell)| cell.len() > 1) {
            facts.share_tokens(merger);
        }
        facts
    }

    /// Only what the tokens of one state do to each other.
    pub(super) fn lexical(merger: &Merger<'_>, interference: &LexicalInterference) -> Self {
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
            entered_by: Vec::new(),
            refused: FxHashMap::default(),
        }
    }

    fn no_columns(&self) -> Columns {
        vec![0; self.words]
    }

    /// Merging joins only states that the same token enters. The accepted
    /// tokens behind each entering token therefore stay the same throughout.
    fn share_tokens(&mut self, merger: &Merger<'_>) {
        for state in 0..merger.collection.len() {
            let targets = merger.collection.targets(state);
            for (column, step) in merger.row(state).into_iter().flat_map(|row| &row.steps) {
                if let Step::Shift(to) = step
                    && let Some(to) = targets.get(*to as usize)
                    && let Some(entry) = self.entered_by.get_mut(*to as usize)
                {
                    *entry = merger.symbols.get(*column).copied();
                }
            }
        }
        let mut accepted: FxHashMap<SymbolId, Columns> = FxHashMap::default();
        let entered: BTreeSet<_> = self
            .entered_by
            .iter()
            .zip(&merger.rows.row_of)
            .filter_map(|(token, row)| Some((token.as_ref().copied()?, *row)))
            .collect();
        for (token, row) in entered {
            let present = accepted.entry(token).or_insert_with(|| self.no_columns());
            for (column, _) in merger.rows.rows.get(row).into_iter().flat_map(|r| &r.steps) {
                insert(present, *column);
            }
        }
        // A stack that read `>` twice stands beside one that read `>>`. The
        // last token of one is then the end of the other's.
        let operator = |id: &SymbolId| match &merger.tokens.get(id)?.pattern {
            TokenPattern::String(text) if is_operator(text) => Some(text.as_str()),
            _ => None,
        };
        let operators: Vec<_> = accepted
            .iter()
            .filter_map(|(token, present)| Some((*token, operator(token)?, present.clone())))
            .collect();
        for (token, text, _) in &operators {
            let beside = operators.iter().filter(|(other, end, _)| {
                other != token && (text.ends_with(end) || end.ends_with(text))
            });
            if let Some(present) = accepted.get_mut(token) {
                for (_, _, other) in beside {
                    add(present, other);
                }
            }
        }
        // One stack can skip an extra that another one shifts. The first
        // stays in its state, so it lexes together with the second. A scanner
        // token moves one stack only. It can be empty or end where any token
        // of another stack does, so its states lex together with all others.
        let beside_all =
            |token: &SymbolId| merger.extras.contains(token) || merger.externals.contains(token);
        let mut beside = self.no_columns();
        for (token, present) in &accepted {
            if beside_all(token) {
                add(&mut beside, present);
            }
        }
        for (token, mut present) in accepted {
            add(&mut present, &beside);
            let mut refused = self.no_columns();
            for (column, beaten_by) in self.beaten_by.iter().enumerate() {
                if beside_all(&token) || contains(&present, column) {
                    add(&mut refused, beaten_by);
                }
            }
            self.refused.insert(token, refused);
        }
    }

    /// Columns that a state with this row may not gain. `None` leaves out
    /// what other states have to do with it.
    pub(super) fn keeps_out(&self, state: Option<usize>, row: &Row) -> Columns {
        // A scanner decides from the whole set of tokens it is offered.
        let mut columns = self.externals.clone();
        let token = state.and_then(|state| self.entered_by.get(state).copied().flatten());
        if let Some(refused) = token.and_then(|token| self.refused.get(&token)) {
            add(&mut columns, refused);
        }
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
