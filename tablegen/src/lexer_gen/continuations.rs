//! Tokens that could only be mistaken for each other in invalid text.
//!
//! `[[` takes the text of `[` only where another `[` can follow the first one.
//! Tree-sitter looks at that before it joins parser states, in its
//! `TokenConflictMap`.
//!
//! The answer only says which states Tree-sitter has. Joining the parser's own
//! states still heeds every pair. So this follows Tree-sitter where it is
//! inexact: it looks at neighbours in a rule, leaves out what a scanner reads,
//! and lets a token that is still going on win.

use super::dfa::DfaPattern;
use super::interference::{MAX_PAIR_STATES, automaton_of, band};
use adze_ir::{Grammar, SEPARATOR_PRIORITY, Symbol, SymbolId};
use rustc_hash::FxHashSet;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Whether each byte can be next.
type Bytes = [bool; 256];

/// Those of the `pairs` from [`lexical_interference`] in which the first token
/// only wins by going on over text that cannot follow the second one.
///
/// [`lexical_interference`]: super::lexical_interference
pub fn invalid_continuations(
    grammar: &Grammar,
    pairs: &BTreeSet<(SymbolId, SymbolId)>,
) -> BTreeSet<(SymbolId, SymbolId)> {
    let tokens = grammar.tokens.keys();
    let automata: HashMap<_, _> = tokens
        .filter_map(|&id| Some((id, automaton_of(grammar, id)?)))
        .collect();
    let next = next_bytes(grammar, &automata);
    let rank = |id| grammar.lexical_metadata_for(id).lexical_priority;
    let harmless = |&&(added, present): &&(SymbolId, SymbolId)| {
        let (Some(longer), Some(shorter), Some(next)) = (
            automata.get(&added),
            automata.get(&present),
            next.get(&present),
        ) else {
            return false;
        };
        band(rank(added)) == band(rank(present))
            && !can_go_on(longer, shorter, next, rank(added) >= rank(present))
    };
    pairs.iter().filter(harmless).copied().collect()
}

/// The first bytes of what can come right after each token. White space belongs
/// to the token behind it, unless that one is immediate.
fn next_bytes(
    grammar: &Grammar,
    automata: &HashMap<SymbolId, DfaPattern>,
) -> HashMap<SymbolId, Bytes> {
    let (first, last) = (edges(grammar, true), edges(grammar, false));
    let mut after: BTreeMap<SymbolId, BTreeSet<SymbolId>> = BTreeMap::new();
    for rule in grammar.rules.values().flatten() {
        for pair in rule.rhs.windows(2) {
            let [left, right] = pair else { continue };
            let right = tokens_of(right, &first);
            for token in tokens_of(left, &last) {
                after.entry(token).or_default().extend(&right);
            }
        }
    }
    let separates =
        |id: &&SymbolId| grammar.lexical_metadata_for(**id).lexical_priority == SEPARATOR_PRIORITY;
    let (separators, extras): (Vec<_>, Vec<_>) = grammar.extras.iter().partition(separates);
    let begins = |id: &SymbolId, bytes: &mut Bytes| {
        let immediate = grammar.lexical_metadata_for(*id).immediate;
        let before = separators.iter().copied().filter(|_| !immediate);
        for dfa in before.chain([id]).filter_map(|id| automata.get(id)) {
            for (byte, known) in (0..=u8::MAX).zip(bytes.iter_mut()) {
                *known |= !DfaPattern::is_dead(dfa.next(dfa.start(), byte));
            }
        }
    };
    let bytes_after = |id: &SymbolId| {
        let mut bytes = [false; 256];
        if extras.contains(&id) {
            automata.keys().for_each(|id| begins(id, &mut bytes));
        } else {
            let after = after.get(id).into_iter().flatten();
            after
                .chain(extras.iter().copied())
                .for_each(|id| begins(id, &mut bytes));
        }
        (*id, bytes)
    };
    automata.keys().map(bytes_after).collect()
}

/// The tokens at the start or the end of each rule's text.
fn edges(grammar: &Grammar, first: bool) -> HashMap<SymbolId, BTreeSet<SymbolId>> {
    let mut found: HashMap<SymbolId, BTreeSet<SymbolId>> = HashMap::new();
    loop {
        let mut changed = false;
        for rule in grammar.rules.values().flatten() {
            let edge = if first {
                rule.rhs.first()
            } else {
                rule.rhs.last()
            };
            let tokens = edge.map(|edge| tokens_of(edge, &found)).unwrap_or_default();
            let known = found.entry(rule.lhs).or_default();
            let before = known.len();
            known.extend(tokens);
            changed |= known.len() != before;
        }
        if !changed {
            return found;
        }
    }
}

fn tokens_of(symbol: &Symbol, edges: &HashMap<SymbolId, BTreeSet<SymbolId>>) -> BTreeSet<SymbolId> {
    match symbol {
        Symbol::Terminal(id) => BTreeSet::from([*id]),
        Symbol::NonTerminal(id) => edges.get(id).cloned().unwrap_or_default(),
        _ => BTreeSet::new(),
    }
}

/// Whether `longer` matches the same text and `wins_tie`, or goes on behind a
/// match of `shorter` over one of the bytes that can come `next`.
fn can_go_on(longer: &DfaPattern, shorter: &DfaPattern, next: &Bytes, wins_tie: bool) -> bool {
    // A state can also only report a match in front of the last byte.
    let (longer_live, shorter_live) = (longer.live_states(), shorter.live_states());
    let lives = |live: &[bool], state: u16| live.get(usize::from(state)).copied() == Some(true);
    let start = (longer.start(), shorter.start());
    let mut seen = FxHashSet::from_iter([start]);
    let mut pending = vec![start];
    // Bytes that both automata treat alike differ in whether they can come next.
    let mut bytes: Vec<(u8, bool)> = Vec::new();
    let runs = longer.runs_with(shorter);
    let mut runs = runs.into_iter().peekable();
    for (byte, follows) in (0..=u8::MAX).zip(next) {
        let begins = runs.next_if_eq(&byte).is_some();
        if begins || bytes.last().is_none_or(|(_, last)| last != follows) {
            bytes.push((byte, *follows));
        }
    }
    while let Some((left, right)) = pending.pop() {
        if seen.len() > MAX_PAIR_STATES {
            return true;
        }
        let ends = shorter.matches(right);
        if ends && wins_tie && longer.matches(left) {
            return true;
        }
        for &(byte, follows) in &bytes {
            let after = (longer.next(left, byte), shorter.next(right, byte));
            if !lives(&longer_live, after.0) {
                continue;
            }
            if lives(&shorter_live, after.1) {
                if seen.insert(after) {
                    pending.push(after);
                }
            } else if ends && follows {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer_gen::lexical_interference;
    use adze_ir::builder::GrammarBuilder;

    #[test]
    fn a_longer_token_matters_only_where_its_text_can_follow() {
        let harmless = |rule: &[&str]| {
            let grammar = GrammarBuilder::new("brackets")
                .token("open", "\\[")
                .token("double", "\\[\\[")
                .token("name", "[a-z]+")
                .rule("source", vec!["double", "name"])
                .rule("source", rule.to_vec())
                .start("source")
                .build();
            let pairs = lexical_interference(&grammar);
            let names: Vec<_> = invalid_continuations(&grammar, &pairs)
                .into_iter()
                .filter_map(|(added, present)| {
                    let name = |id| grammar.tokens.get(&id).map(|token| token.name.clone());
                    Some((name(added)?, name(present)?))
                })
                .collect();
            names
        };
        let pair = ("double".to_owned(), "open".to_owned());
        assert_eq!(harmless(&["open", "name"]), [pair]);
        assert_eq!(harmless(&["open", "open", "name"]), []);
    }
}
