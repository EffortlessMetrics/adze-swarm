//! Give equal patterns one token where the lexer could not choose between them.
//!
//! Each leaf declares a token of its own. The generated lexer returns one token
//! for a text, so where two equal patterns are both allowed, everything behind
//! the other one is out of reach. In `digits | digits ".." digits` one of the
//! two would never match. Tree-sitter has a single token for equal patterns,
//! and the parser decides by what comes next.
//!
//! Tokens become one only if that leaves the parser no choice it did not have
//! before, and if the lexer still returns the same tokens wherever the parser
//! could be. A text that was accepted keeps its reading then.

use super::build_pipeline::BuildTable;
use adze_glr_core::{Action, FirstFollowSets, ParseTable, conflict_inspection::effective_actions};
use adze_ir::{Grammar, LexicalMetadata, RuleId, StateId, Symbol, SymbolId, TokenPattern};
use adze_tablegen::lexer_gen::lexical_interference;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Rules that can end, and whether one can go on, at a token. `None` is the
/// end of the input.
pub(super) type Choice = (Option<SymbolId>, BTreeSet<RuleId>, bool);

/// A copy that is dropped without recursion, as the origins of a field can be
/// deep.
pub(super) struct Scratch(pub(super) Grammar);

impl Drop for Scratch {
    fn drop(&mut self) {
        std::mem::take(&mut self.0).drop_iterative();
    }
}

/// Unite equal pattern tokens in `grammar`. Returns `false` if it is unchanged.
/// `table` belongs to the grammar, and `build` makes a table for another one.
pub(super) fn unite(
    grammar: &mut Grammar,
    table: &ParseTable,
    build: impl Fn(&Grammar, &FirstFollowSets) -> Result<BuildTable>,
) -> Result<bool> {
    let all = equal_patterns(grammar);
    let meeting: Vec<_> = all.iter().filter(|it| meet(table, it)).cloned().collect();
    if meeting.is_empty() {
        return Ok(false);
    }
    // An automaton that cannot be built here is no reason to refuse a grammar
    // that builds without this step.
    let Ok(mut table) = unranked(grammar, &build) else {
        return Ok(false);
    };
    let interference = lexical_interference(grammar);
    let mut choices = open_choices(&table.0);
    let mut changed = false;
    // Leaves that follow two equal patterns are often equal too. They meet once
    // the first ones are one token, so try all groups together at first.
    let mut attempts = vec![all];
    attempts.extend(meeting.into_iter().map(|group| vec![group]));
    for (index, attempt) in attempts.into_iter().enumerate() {
        let mut candidate = Scratch(grammar.clone());
        let mut mapping = HashMap::new();
        for group in attempt {
            if let Some((united, ids)) = united(&candidate.0, &group)? {
                candidate = united;
                mapping.extend(ids);
            }
        }
        if mapping.is_empty() {
            continue;
        }
        let Ok(new_table) = unranked(&candidate.0, &build) else {
            continue;
        };
        let after = open_choices(&new_table.0);
        let known: BTreeSet<Choice> = choices
            .iter()
            .map(|(token, ending, goes_on)| {
                let token = token.map(|id| mapping.get(&id).copied().unwrap_or(id));
                (token, ending.clone(), *goes_on)
            })
            .collect();
        if after.is_subset(&known)
            && reads_the_same(grammar, &table.0, &new_table.0, &mapping, &interference)
        {
            std::mem::swap(grammar, &mut candidate.0);
            choices = after;
            table = new_table;
            changed = true;
            if index == 0 {
                break;
            }
        }
    }
    Ok(changed)
}

/// Tokens with the same pattern and lexical metadata, and no other role.
pub(super) fn equal_patterns(grammar: &Grammar) -> Vec<Vec<SymbolId>> {
    let mut roles: BTreeSet<SymbolId> = grammar.extras.iter().copied().collect();
    roles.extend(grammar.word_token);
    roles.extend(grammar.externals.iter().map(|token| token.symbol_id));
    roles.extend(&grammar.supertypes);
    roles.extend(grammar.conflicts.iter().flat_map(|group| &group.symbols));
    roles.extend(grammar.precedences.iter().flat_map(|group| &group.symbols));
    // An extra can be a rule around its token.
    for extra in &grammar.extras {
        for rule in grammar.rules.get(extra).into_iter().flatten() {
            roles.extend(rule.rhs.iter().filter_map(|symbol| match symbol {
                Symbol::Terminal(id) => Some(*id),
                _ => None,
            }));
        }
    }
    let mut groups: BTreeMap<(&str, bool, i16), Vec<SymbolId>> = BTreeMap::new();
    for (id, token) in &grammar.tokens {
        if let TokenPattern::Regex(pattern) = &token.pattern
            && !roles.contains(id)
        {
            let LexicalMetadata {
                immediate,
                lexical_priority,
            } = grammar.lexical_metadata_for(*id);
            let key = (pattern.as_str(), immediate, lexical_priority);
            groups.entry(key).or_default().push(*id);
        }
    }
    let mut groups: Vec<_> = groups.into_values().filter(|ids| ids.len() > 1).collect();
    groups.sort_unstable();
    groups
}

/// Whether a state allows two of the tokens.
fn meet(table: &ParseTable, group: &[SymbolId]) -> bool {
    let columns: Vec<_> = group
        .iter()
        .filter_map(|id| table.symbol_to_index.get(id).copied())
        .collect();
    table.action_table.iter().any(|row| {
        let allowed = |column: &&usize| row.get(**column).is_some_and(|cell| !cell.is_empty());
        columns.iter().filter(allowed).nth(1).is_some()
    })
}

/// The table before precedence removes any action.
pub(super) fn unranked(
    grammar: &Grammar,
    build: impl Fn(&Grammar, &FirstFollowSets) -> Result<BuildTable>,
) -> Result<BuildTable> {
    let mut unranked = Scratch(grammar.clone());
    for rule in unranked.0.rules.values_mut().flatten() {
        rule.precedence = None;
        rule.associativity = None;
    }
    let sets = FirstFollowSets::compute(&unranked.0)?;
    build(&unranked.0, &sets)
}

/// Every choice that the next token leaves open before precedence decides.
pub(super) fn open_choices(table: &ParseTable) -> BTreeSet<Choice> {
    let end = table.symbol_to_index.get(&table.eof_symbol).copied();
    let mut choices = BTreeSet::new();
    for row in &table.action_table {
        for (column, cell) in row.iter().enumerate() {
            let actions = effective_actions(cell);
            if actions.len() < 2 {
                continue;
            }
            let ending = actions.iter().filter_map(|action| match action {
                Action::Reduce(rule) => Some(*rule),
                _ => None,
            });
            let goes_on = actions.iter().any(|a| matches!(a, Action::Shift(_)));
            let token = table.index_to_symbol.get(column).copied();
            let token = token.filter(|_| Some(column) != end);
            choices.insert((token, ending.collect(), goes_on));
        }
    }
    choices
}

/// Whether the lexer returns the same tokens as before, wherever the parser
/// can be. `new` has one token for each group in `mapping`.
///
/// Both automata walk the same symbols. The new one can allow more tokens
/// there. None of them may take text from a token that was allowed, and the
/// common token must win and lose the ties that the first of its group did.
fn reads_the_same(
    grammar: &Grammar,
    old: &ParseTable,
    new: &ParseTable,
    mapping: &HashMap<SymbolId, SymbolId>,
    interference: &BTreeSet<(SymbolId, SymbolId)>,
) -> bool {
    let common = |id: SymbolId| mapping.get(&id).copied().unwrap_or(id);
    let rank = |id| grammar.lexical_metadata_for(id).lexical_priority;
    let ties = |a, b| {
        rank(a) == rank(b) && (interference.contains(&(a, b)) || interference.contains(&(b, a)))
    };
    let same_tokens = |before: &[SymbolId], state| {
        let kept: BTreeSet<_> = before.iter().map(|id| common(*id)).collect();
        let takes_text = |added: &SymbolId| {
            !kept.contains(added)
                && before
                    .iter()
                    .any(|present| interference.contains(&(*added, *present)))
        };
        if allowed(new, state).iter().any(takes_text) {
            return false;
        }
        // Of equal patterns, the lexer returned the first.
        let mut first = BTreeMap::new();
        for id in before {
            let least = first.entry(common(*id)).or_insert(*id);
            *least = (*least).min(*id);
        }
        first.iter().all(|(token, least)| {
            !mapping.contains_key(least)
                || first.iter().all(|(other, other_least)| {
                    token == other
                        || !ties(*least, *other_least)
                        || (least < other_least) == (token < other)
                })
        })
    };

    let start = (old.initial_state, new.initial_state);
    let mut seen = HashSet::from([start]);
    let mut pending = vec![start];
    while let Some((before, after)) = pending.pop() {
        let tokens = allowed(old, before);
        if !same_tokens(&tokens, after) {
            return false;
        }
        let mut next = Vec::new();
        for id in tokens {
            let Some(target) = shifted(old, before, id) else {
                continue;
            };
            let Some(reached) = shifted(new, after, common(id)) else {
                return false;
            };
            // The rule around a visible token ends right after it.
            if let Some(wrapped) = goto(new, after, id) {
                if !same_tokens(&allowed(old, target), reached) {
                    return false;
                }
                next.push((target, wrapped));
            } else {
                next.push((target, reached));
            }
        }
        for &id in old.nonterminal_to_index.keys() {
            if let Some(target) = goto(old, before, id) {
                let Some(reached) = goto(new, after, id) else {
                    return false;
                };
                next.push((target, reached));
            }
        }
        pending.extend(next.into_iter().filter(|pair| seen.insert(*pair)));
    }
    true
}

fn cell(table: &ParseTable, state: StateId, column: usize) -> &[Action] {
    let row = table.action_table.get(usize::from(state.0));
    row.and_then(|row| row.get(column))
        .map_or(&[], Vec::as_slice)
}

/// The tokens that the lexer looks for in a state.
fn allowed(table: &ParseTable, state: StateId) -> Vec<SymbolId> {
    let columns = table.symbol_to_index.iter();
    columns
        .filter(|(_, column)| !cell(table, state, **column).is_empty())
        .map(|(id, _)| *id)
        .collect()
}

/// No symbol leads back to the first state, so there it marks an empty entry.
fn goto(table: &ParseTable, state: StateId, id: SymbolId) -> Option<StateId> {
    table
        .goto(state, id)
        .filter(|target| *target != table.initial_state)
}

fn shifted(table: &ParseTable, state: StateId, token: SymbolId) -> Option<StateId> {
    let column = *table.symbol_to_index.get(&token)?;
    effective_actions(cell(table, state, column))
        .iter()
        .find_map(|action| match action {
            Action::Shift(target) => Some(*target),
            _ => None,
        })
}

/// The grammar in which `group` is one token, and the new ID of each token.
fn united(
    grammar: &Grammar,
    group: &[SymbolId],
) -> Result<Option<(Scratch, HashMap<SymbolId, SymbolId>)>> {
    let is_visible = |id: &&SymbolId| {
        let token = grammar.tokens.get(*id);
        token.is_some_and(|token| !token.name.starts_with('_'))
    };
    let Some(&token) = group.iter().find(|id| !is_visible(id)) else {
        return Ok(None);
    };
    // Trees show a token without a wrapper by its own kind. It becomes a rule
    // of that kind around the common token.
    let visible: BTreeSet<SymbolId> = group.iter().filter(is_visible).copied().collect();
    let mapping: HashMap<_, _> = group.iter().map(|id| (*id, token)).collect();
    let rename = |symbol: &mut Symbol| {
        if let Symbol::Terminal(id) = symbol {
            if visible.contains(id) {
                *symbol = Symbol::NonTerminal(*id);
            } else if let Some(&new) = mapping.get(id) {
                *id = new;
            }
        }
    };
    let mut copy = Scratch(grammar.clone());
    let united = &mut copy.0;
    for rule in united.rules.values_mut().flatten() {
        rule.rhs.iter_mut().for_each(rename);
    }
    for origin in united.optional_origins.values_mut() {
        rename(&mut origin.present);
    }
    let backs_wrapper = |id: &SymbolId| {
        grammar
            .wrapper_token_relations
            .values()
            .any(|token| token == id)
    };
    if visible.iter().any(backs_wrapper) {
        return Ok(None);
    }
    for backing in united.wrapper_token_relations.values_mut() {
        if let Some(&new) = mapping.get(backing) {
            *backing = new;
        }
    }
    if !united.repeat_field_origins.is_empty() {
        let is_visible_item = |origin: &adze_ir::RepeatFieldOrigin| matches!(origin.item(), Symbol::Terminal(id) if visible.contains(id));
        if united.repeat_field_origins.iter().any(is_visible_item) {
            return Ok(None);
        }
        let ids = united.rules.keys().chain(united.tokens.keys());
        let ids = ids.chain(united.externals.iter().map(|token| &token.symbol_id));
        let all: HashMap<_, _> = ids
            .map(|id| (*id, mapping.get(id).copied().unwrap_or(*id)))
            .collect();
        let count = united.repeat_field_origins.len();
        adze_ir::remap_repeat_field_origins(&mut united.repeat_field_origins, &all);
        if united.repeat_field_origins.len() != count {
            return Ok(None);
        }
    }
    for id in group.iter().filter(|id| **id != token) {
        let Some(removed) = united.tokens.shift_remove(id) else {
            return Ok(None);
        };
        united.lexical_metadata.shift_remove(id);
        if visible.contains(id) {
            united.rule_names.insert(*id, removed.name);
            let production_id = super::alloc_production_id(united)?;
            united.add_rule(adze_ir::Rule {
                lhs: *id,
                rhs: vec![Symbol::Terminal(token)],
                precedence: None,
                associativity: None,
                fields: Vec::new(),
                production_id,
            });
        }
    }
    united.symbol_registry = Some(united.try_build_registry()?);
    united.refresh_production_ids()?;
    Ok(Some((copy, mapping)))
}
