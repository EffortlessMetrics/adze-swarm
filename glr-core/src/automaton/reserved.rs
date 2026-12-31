//! The `reserved` words of an imported grammar.
//!
//! Where a state has no action for a keyword, the lexer reads it as the word
//! token. A reserved word is still read as the keyword, which is an error
//! there. So `def` is no name in Python. This follows `add_actions` and
//! `merge_compatible_states` in `tree-sitter-generate`.

use super::merge::{Groups, Merger};
use super::rows::Step;
use super::steps::StepPrecedences;
use crate::ActionCell;
use adze_ir::{Grammar, RuleId, Symbol, SymbolId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;

/// For each final state, the columns of reserved words that it has no action
/// for. `reference` has Tree-sitter's state behind each canonical one.
pub(super) fn unused_columns(
    grammar: &Grammar,
    steps: &StepPrecedences,
    merger: &Merger<'_>,
    groups: &Groups,
    reference: &[usize],
    action_table: &[Vec<ActionCell>],
) -> Vec<BTreeSet<usize>> {
    let Some(word) = grammar.word_token else {
        return Vec::new();
    };
    if steps.reserved.iter().all(BTreeSet::is_empty) {
        return Vec::new();
    }
    let sets: Vec<BTreeSet<usize>> = steps
        .reserved
        .iter()
        .map(|set| {
            let columns = merger.symbols.iter().enumerate();
            let columns = columns.filter(|(_, symbol)| set.contains(symbol));
            columns.map(|(column, _)| column).collect()
        })
        .collect();
    let own = sets_by_state(grammar, steps, merger, word);
    // Tree-sitter's state joins the sets of its states, and does not reserve
    // what one of them has an action for.
    let mut joined: FxHashMap<Option<&usize>, (BTreeSet<usize>, BTreeSet<usize>)> =
        FxHashMap::default();
    for (state, set) in own.iter().enumerate() {
        let (sets, _) = joined.entry(reference.get(state)).or_default();
        sets.extend(set);
    }
    let mut seen = FxHashSet::default();
    for (state, row) in merger.rows.row_of.iter().enumerate() {
        let behind = reference.get(state);
        if seen.insert((behind, row))
            && let Some((_, used)) = joined.get_mut(&behind)
            && let Some(row) = merger.rows.rows.get(*row)
        {
            used.extend(row.cells().map(|(column, _)| column));
        }
    }
    let columns = |set: &usize| sets.get(*set).into_iter().flatten().copied();
    groups
        .members()
        .zip(action_table)
        .map(|(members, row)| {
            let behind = members.first().and_then(|state| reference.get(*state));
            let (known, used) = joined.get(&behind).cloned().unwrap_or_default();
            let mut reserved: BTreeSet<usize> = known.iter().flat_map(columns).collect();
            reserved.retain(|column| !used.contains(column));
            // Tree-sitter reads a word that only its other states use as the
            // keyword, and goes back to the name once the rules before it end,
            // unless the state behind them reserves the word. Here, the states
            // have to agree on that.
            let own = members.iter().filter_map(|state| *own.get(*state)?);
            let own: BTreeSet<usize> = own.collect();
            if let Some(first) = own.first() {
                let agreed = columns(first).filter(|column| {
                    (own.iter()).all(|set| sets.get(*set).is_some_and(|set| set.contains(column)))
                });
                reserved.extend(agreed);
            }
            reserved.retain(|column| row.get(*column).is_some_and(Vec::is_empty));
            reserved
        })
        .collect()
}

/// The set of each canonical state that accepts the word: the last one that
/// holds for a word in this place.
fn sets_by_state(
    grammar: &Grammar,
    steps: &StepPrecedences,
    merger: &Merger<'_>,
    word: SymbolId,
) -> Vec<Option<usize>> {
    let collection = merger.collection;
    let rules: Vec<_> = grammar.all_rules().collect();
    // The set for a word that is read next, by shape.
    let own: Vec<Option<usize>> = (0..collection.shape_count())
        .map(|shape| {
            let cores = collection.cores(shape).iter();
            let sets = cores.filter_map(|((rule, position), _)| {
                let rule = rules.get(usize::from(rule.0))?;
                let next = rule.rhs.get(*position)?;
                let set = steps.reserved_steps.get(&(rule.production_id, *position));
                (*next == Symbol::Terminal(word)).then(|| set.copied().unwrap_or(0))
            });
            sets.max()
        })
        .collect();
    let reduces: Vec<Vec<RuleId>> = merger
        .rows
        .rows
        .iter()
        .map(|row| {
            let mut cells = row.cells();
            let cell = cells.find(|(column, _)| merger.symbols.get(*column) == Some(&word));
            let steps = cell.map_or(&[][..], |(_, steps)| steps);
            let rules = steps.iter().filter_map(|(_, step)| match step {
                Step::Reduce(rule) => Some(*rule),
                _ => None,
            });
            rules.collect()
        })
        .collect();
    let reduces = |state: usize| {
        let row = merger.rows.row_of.get(state);
        row.and_then(|row| reduces.get(*row))
            .map_or(&[][..], Vec::as_slice)
    };
    let mut sets: Vec<Option<usize>> = (0..collection.len())
        .map(|state| {
            let own = collection
                .shape_of(state)
                .and_then(|shape| *own.get(shape)?);
            own.or_else(|| (!reduces(state).is_empty()).then_some(0))
        })
        .collect();
    if steps.reserved_steps.is_empty() {
        return sets;
    }

    // A state that ends a rule before the word has the sets of the states
    // that this leads to.
    let mut by_lhs: FxHashMap<SymbolId, Vec<usize>> = FxHashMap::default();
    for (index, rule) in rules.iter().enumerate() {
        by_lhs.entry(rule.lhs).or_default().push(index);
    }
    let symbols: Vec<FxHashMap<SymbolId, usize>> = (0..collection.shape_count())
        .map(|shape| collection.symbols(shape).zip(0..).collect())
        .collect();
    let go = |state: usize, symbol: &SymbolId| {
        let at = symbols.get(collection.shape_of(state)?)?.get(symbol)?;
        Some(*collection.targets(state).get(*at)? as usize)
    };
    let mut before: FxHashMap<usize, FxHashSet<usize>> = FxHashMap::default();
    for state in 0..collection.len() {
        for symbol in collection
            .shape_of(state)
            .into_iter()
            .flat_map(|shape| collection.symbols(shape))
        {
            let Some(rules_of) = by_lhs.get(&symbol) else {
                continue;
            };
            let Some(behind) =
                go(state, &symbol).filter(|behind| sets.get(*behind).is_some_and(Option::is_some))
            else {
                continue;
            };
            for index in rules_of {
                let Some(rule) = rules.get(*index) else {
                    continue;
                };
                let end = rule
                    .rhs
                    .iter()
                    .try_fold(state, |state, symbol| match symbol {
                        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                            go(state, id)
                        }
                        Symbol::Epsilon => Some(state),
                        _ => None,
                    });
                if let Some(end) = end
                    && reduces(end)
                        .iter()
                        .any(|rule| usize::from(rule.0) == *index)
                {
                    before.entry(behind).or_default().insert(end);
                }
            }
        }
    }
    let mut pending: Vec<usize> = before.keys().copied().collect();
    while let Some(behind) = pending.pop() {
        let set = sets.get(behind).copied().flatten();
        for state in before.get(&behind).into_iter().flatten() {
            if let Some(known) = sets.get_mut(*state)
                && *known < set
            {
                *known = set;
                pending.push(*state);
            }
        }
    }
    sets
}
