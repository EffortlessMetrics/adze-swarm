//! Merge states that differ only in the lookaheads of their reductions.
//!
//! A canonical LR(1) automaton repeats each state once per following context.
//! For the grammar of a real language that is ten or more copies. Like
//! Tree-sitter, this joins copies whose rows agree wherever both have an
//! action. A joined state may reduce on a token that one copy rejected. The
//! parser still reports the error before it shifts that token.

use crate::{Action, ActionCell, ItemSetCollection};
use adze_ir::{StateId, SymbolId};
use rustc_hash::FxHashMap;
use std::collections::BTreeSet;

/// Pairs `(added, present)` of tokens where offering `added` in a state that
/// already accepts `present` can change which token the lexer returns.
pub type LexicalInterference = BTreeSet<(SymbolId, SymbolId)>;

pub(super) struct Merger<'a> {
    pub(super) actions: &'a [Vec<ActionCell>],
    pub(super) gotos: &'a [Vec<StateId>],
    pub(super) collection: &'a ItemSetCollection,
    /// Symbol of each action column.
    pub(super) symbols: &'a [SymbolId],
    pub(super) externals: &'a BTreeSet<SymbolId>,
    pub(super) extras: &'a BTreeSet<SymbolId>,
    pub(super) interference: &'a LexicalInterference,
}

/// Tokens that a state may not gain because another stack could need the text.
///
/// All active stacks take the same token (#928), and the lexer runs right
/// after they shifted one. So the states that lex together were all entered
/// by the same token. A token that would beat one accepted in any of those
/// states has to stay out of all of them.
#[derive(Default)]
struct SharedTokens {
    /// The token that enters each state, if one does.
    entered_by: Vec<Option<SymbolId>>,
    refused: FxHashMap<SymbolId, BTreeSet<SymbolId>>,
}

impl SharedTokens {
    fn refuses(&self, state: usize, added: SymbolId) -> bool {
        self.entered_by
            .get(state)
            .copied()
            .flatten()
            .and_then(|token| self.refused.get(&token))
            .is_some_and(|refused| refused.contains(&added))
    }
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
        let shared = self.shared_tokens();
        let mut groups = self.cores();
        let mut group_of = vec![0; self.actions.len()];
        assign(&groups, &mut group_of);
        // Splitting one group can separate the targets of another, so repeat
        // until every group is stable. Each round only adds groups.
        loop {
            let before = groups.len();
            let mut next = Vec::with_capacity(before);
            for group in groups {
                self.split(group, &group_of, &shared, &mut next);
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

    /// Merging joins only states that the same token enters. The accepted
    /// tokens behind each entering token therefore stay the same throughout.
    fn shared_tokens(&self) -> SharedTokens {
        // One stack lexes for itself, so nothing is shared.
        if self.actions.iter().flatten().all(|cell| cell.len() < 2) {
            return SharedTokens::default();
        }
        let mut entered_by = vec![None; self.actions.len()];
        for (state, row) in self.actions.iter().enumerate() {
            for (cell, symbol) in row.iter().zip(self.symbols) {
                for action in cell {
                    if let Action::Shift(to) = action
                        && usize::from(to.0) != state
                        && let Some(entry) = entered_by.get_mut(usize::from(to.0))
                    {
                        *entry = Some(*symbol);
                    }
                }
            }
        }
        let mut accepted: FxHashMap<SymbolId, BTreeSet<SymbolId>> = FxHashMap::default();
        for (token, row) in entered_by.iter().zip(self.actions) {
            if let Some(token) = token {
                let present = row.iter().zip(self.symbols);
                accepted.entry(*token).or_default().extend(
                    present
                        .filter(|(cell, _)| !cell.is_empty())
                        .map(|(_, symbol)| *symbol),
                );
            }
        }
        // One stack can skip an extra that another one shifts. The first
        // stays in its state, so it lexes together with the second.
        let is_extra = |token: &SymbolId| self.extras.contains(token);
        let beside_extra: BTreeSet<SymbolId> = accepted
            .iter()
            .filter(|(token, _)| is_extra(token))
            .flat_map(|(_, present)| present.iter().copied())
            .collect();
        let refused = accepted
            .iter()
            .map(|(token, present)| {
                let refused = self
                    .interference
                    .iter()
                    .filter(|(_, other)| {
                        is_extra(token) || present.contains(other) || beside_extra.contains(other)
                    })
                    .map(|(added, _)| *added)
                    .collect();
                (*token, refused)
            })
            .collect();
        SharedTokens {
            entered_by,
            refused,
        }
    }

    /// Candidates share every rule and dot position.
    fn cores(&self) -> Vec<Vec<usize>> {
        let mut seen: FxHashMap<Vec<(u16, usize)>, usize> = FxHashMap::default();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for (state, set) in self.collection.sets.iter().enumerate() {
            let mut core: Vec<_> = set
                .items
                .iter()
                .filter(|item| item.position > 0)
                .map(|item| (item.rule_id.0, item.position))
                .collect();
            core.dedup();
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
        group: Vec<usize>,
        group_of: &[usize],
        shared: &SharedTokens,
        out: &mut Vec<Vec<usize>>,
    ) {
        let mut rest = group;
        while !rest.is_empty() {
            let mut kept: Vec<usize> = Vec::with_capacity(rest.len());
            let mut moved = Vec::new();
            for state in rest {
                if kept
                    .iter()
                    .all(|&other| self.compatible(other, state, group_of, shared))
                {
                    kept.push(state);
                } else {
                    moved.push(state);
                }
            }
            out.push(kept);
            rest = moved;
        }
    }

    fn compatible(
        &self,
        left: usize,
        right: usize,
        group_of: &[usize],
        shared: &SharedTokens,
    ) -> bool {
        let (Some(left_row), Some(right_row)) = (self.actions.get(left), self.actions.get(right))
        else {
            return false;
        };
        // Zero marks a missing transition. The initial state has no source.
        let same_gotos = self
            .gotos
            .get(left)
            .zip(self.gotos.get(right))
            .is_some_and(|(a, b)| {
                a.iter().zip(b).all(|(a, b)| {
                    a == b
                        || a.0 == 0
                        || b.0 == 0
                        || group_of.get(usize::from(a.0)) == group_of.get(usize::from(b.0))
                })
            });
        if !same_gotos {
            return false;
        }
        let target = |action: &Action, state: usize| match action {
            Action::Shift(to) if usize::from(to.0) == state => (0, usize::MAX),
            Action::Shift(to) => (0, group_of.get(usize::from(to.0)).copied().unwrap_or(0)),
            Action::Reduce(rule) => (1, usize::from(rule.0)),
            Action::Accept => (2, 0),
            _ => (3, 0),
        };
        left_row
            .iter()
            .zip(right_row)
            .zip(self.symbols)
            .all(|((a, b), &symbol)| match (a.is_empty(), b.is_empty()) {
                (true, true) => true,
                (true, false) => {
                    !shared.refuses(left, symbol) && self.can_add(symbol, left_row)
                },
                (false, true) => {
                    !shared.refuses(right, symbol) && self.can_add(symbol, right_row)
                },
                (false, false) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(a, b)| target(a, left) == target(b, right))
                }
            })
    }

    fn can_add(&self, symbol: SymbolId, row: &[ActionCell]) -> bool {
        // A scanner decides from the whole set of tokens it is offered.
        !self.externals.contains(&symbol)
            && row.iter().zip(self.symbols).all(|(cell, present)| {
                cell.is_empty() || !self.interference.contains(&(symbol, *present))
            })
    }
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
