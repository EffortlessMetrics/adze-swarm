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
use adze_ir::{Grammar, Rule, RuleId, Symbol, SymbolId};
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
            let steps = cell.into_iter().flat_map(|(_, steps)| steps);
            let rules = steps.filter_map(|(_, step)| match step {
                Step::Reduce(rule) => Some(*rule),
                _ => None,
            });
            rules.collect()
        })
        .collect();
    let reduces = |state: usize| {
        let row = merger.rows.row_of.get(state);
        row.and_then(|row| reduces.get(*row))
            .map(Vec::as_slice)
            .unwrap_or_default()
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

    let mut by_lhs: FxHashMap<SymbolId, Vec<usize>> = FxHashMap::default();
    for (index, rule) in rules.iter().enumerate() {
        by_lhs.entry(rule.lhs).or_default().push(index);
    }
    let symbols: Vec<FxHashMap<SymbolId, usize>> = (0..collection.shape_count())
        .map(|shape| collection.symbols(shape).zip(0..).collect())
        .collect();
    // The state that a stack in `state` is in after some symbols.
    let go = |state: usize, passed: &[Symbol]| {
        passed.iter().try_fold(state, |state, symbol| match symbol {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                let at = symbols.get(collection.shape_of(state)?)?.get(id)?;
                Some(*collection.targets(state).get(*at)? as usize)
            }
            Symbol::Epsilon => Some(state),
            _ => None,
        })
    };

    // Behind a rule, the set comes from the rule that follows, if one does. A
    // token that follows has none, not even the word itself.
    let first = first_sets(steps, &rules, word);
    type Followed<'a> = (&'a [Symbol], SymbolId, usize);
    let mut starts: FxHashMap<SymbolId, Vec<Followed<'_>>> = FxHashMap::default();
    for rule in &rules {
        for (at, pair) in rule.rhs.windows(2).enumerate() {
            if let [Symbol::NonTerminal(ended), Symbol::NonTerminal(next)] = pair
                && let Some(&set) = first.get(next).filter(|set| **set > 0)
                && let Some(before) = rule.rhs.get(..at)
            {
                starts
                    .entry(rule.lhs)
                    .or_default()
                    .push((before, *ended, set));
            }
        }
    }
    let mut behind: FxHashMap<(usize, SymbolId), usize> = FxHashMap::default();
    let mut pending = Vec::new();
    for state in 0..collection.len() {
        let shape = collection.shape_of(state).into_iter();
        for symbol in shape.flat_map(|shape| collection.symbols(shape)) {
            for (before, ended, set) in starts.get(&symbol).into_iter().flatten() {
                pending.extend(go(state, before).map(|state| (state, *ended, *set)));
            }
        }
    }
    // The start symbol has no transition, so its rules begin in the first state.
    if let Some(start) = grammar.start_symbol() {
        for (before, ended, set) in starts.get(&start).into_iter().flatten() {
            pending.extend(go(0, before).map(|state| (state, *ended, *set)));
        }
    }
    while let Some((state, ended, set)) = pending.pop() {
        let known = behind.entry((state, ended)).or_default();
        if *known >= set {
            continue;
        }
        *known = set;
        for rule in by_lhs.get(&ended).into_iter().flatten() {
            let Some(rule) = rules.get(*rule) else {
                continue;
            };
            let Some((last, before)) = rule.rhs.split_last() else {
                continue;
            };
            let Some(state) = go(state, before) else {
                continue;
            };
            // What is behind the rule is behind its last part.
            if let Symbol::NonTerminal(part) = last {
                pending.push((state, *part, set));
            }
            // Rules that make the same node have one reduction.
            let ends = |other: &RuleId| {
                let other = rules.get(usize::from(other.0));
                other
                    .is_some_and(|other| other.lhs == rule.lhs && other.rhs.len() == rule.rhs.len())
            };
            if let Some(end) = go(state, std::slice::from_ref(last))
                && reduces(end).iter().any(ends)
                && let Some(known) = sets.get_mut(end)
            {
                *known = (*known).max(Some(set));
            }
        }
    }
    sets
}

/// The highest set among the first steps of each symbol's rules, for symbols
/// that can begin with the word.
fn first_sets(
    steps: &StepPrecedences,
    rules: &[&Rule],
    word: SymbolId,
) -> FxHashMap<SymbolId, usize> {
    let mut sets: FxHashMap<SymbolId, (usize, bool)> = FxHashMap::default();
    loop {
        let mut changed = false;
        for rule in rules {
            let own = steps.reserved_steps.get(&(rule.production_id, 0));
            let own = own.copied().unwrap_or(0);
            let (set, begins) = match rule.rhs.first() {
                Some(Symbol::NonTerminal(first)) => {
                    let (set, begins) = sets.get(first).copied().unwrap_or_default();
                    (set.max(own), begins)
                }
                Some(Symbol::Terminal(first)) => (own, *first == word),
                _ => (own, false),
            };
            let known = sets.entry(rule.lhs).or_default();
            let joined = (known.0.max(set), known.1 || begins);
            changed |= *known != joined;
            *known = joined;
        }
        if !changed {
            break;
        }
    }
    let sets = sets.into_iter().filter(|(_, (_, begins))| *begins);
    sets.map(|(symbol, (set, _))| (symbol, set)).collect()
}
