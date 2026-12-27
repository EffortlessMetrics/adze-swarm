//! LL(1) and LR(1) membership, from the grammar's own parser construction.

use adze_glr_core::{FirstFollowSets, ItemSetCollection};
use adze_ir::{Grammar, Rule, Symbol, SymbolId};
use std::collections::{HashMap, HashSet};

/// End of input in FOLLOW sets and item lookaheads.
const EOF: SymbolId = SymbolId(0);

pub(super) struct Classes {
    pub(super) ll1: bool,
    pub(super) lr1: bool,
}

/// `None` when the grammar has no FIRST and FOLLOW sets.
pub(super) fn classify(grammar: &Grammar) -> Option<Classes> {
    let mut grammar = grammar.clone();
    let Ok(sets) = FirstFollowSets::compute_normalized(&mut grammar) else {
        grammar.drop_iterative();
        return None;
    };
    Some(Classes {
        ll1: is_ll1(&grammar, &sets),
        lr1: is_lr1(&grammar, &sets),
    })
}

/// No two rules of one symbol can start with, or be followed by, the same token.
fn is_ll1(grammar: &Grammar, sets: &FirstFollowSets) -> bool {
    grammar.rules.iter().all(|(&symbol, rules)| {
        let mut seen = HashSet::new();
        rules.iter().all(|rule| {
            let Ok(mut predict) = sets.first_of_sequence(&rule.rhs) else {
                return false;
            };
            if is_nullable(rule, sets)
                && let Some(follow) = sets.follow(symbol)
            {
                predict.union_with(follow);
            }
            predict.ones().all(|token| seen.insert(token))
        })
    })
}

fn is_nullable(rule: &Rule, sets: &FirstFollowSets) -> bool {
    rule.rhs.iter().all(|symbol| match symbol {
        Symbol::NonTerminal(id) => sets.is_nullable(*id),
        Symbol::Epsilon => true,
        _ => false,
    })
}

/// No state of the canonical automaton has two actions for one token.
fn is_lr1(grammar: &Grammar, sets: &FirstFollowSets) -> bool {
    let collection = ItemSetCollection::build_canonical_collection(grammar, sets);
    let Some(initial) = collection.sets.first() else {
        return false;
    };
    // The collection has no item for accepting, so find the state after a
    // complete start symbol. Input ends there.
    let accepting = grammar
        .start_symbol()
        .and_then(|start| collection.goto_table.get(&(initial.id, start)));

    collection.sets.iter().all(|set| {
        let mut shifts = HashSet::new();
        let mut reductions = HashMap::new();
        for item in &set.items {
            if item.is_reduce_item(grammar) {
                if *reductions.entry(item.lookahead).or_insert(item.rule_id) != item.rule_id {
                    return false;
                }
            } else if let Some(Symbol::Terminal(id) | Symbol::External(id)) =
                item.next_symbol(grammar)
            {
                shifts.insert(*id);
            }
        }
        let accepts_early = accepting == Some(&set.id) && reductions.contains_key(&EOF);
        !accepts_early && !reductions.keys().any(|token| shifts.contains(token))
    })
}

#[cfg(test)]
mod tests {
    use super::super::GLRGrammarValidator;
    use adze_ir::builder::GrammarBuilder;

    /// `(is_ll1, is_lr1)` for rules written as `lhs: a b c`, starting at `s`.
    fn classes(rules: &[&str]) -> (bool, bool) {
        let mut builder = GrammarBuilder::new("g");
        for token in ["a", "b", "c", "+", "(", ")"] {
            builder = builder.token(token, token);
        }
        for rule in rules {
            let (lhs, rhs) = rule.split_once(':').unwrap();
            builder = builder.rule(lhs, rhs.split_whitespace().collect());
        }
        let result = GLRGrammarValidator::new().validate(&builder.start("s").build());
        assert!(result.is_valid, "{rules:?}: {:?}", result.errors);
        (result.stats.is_ll1, result.stats.is_lr1)
    }

    #[test]
    fn grammars_get_their_textbook_class() {
        for (rules, expected) in [
            // One token decides.
            (&["s: a s", "s: b"][..], (true, true)),
            (&["s: a t", "t: b t", "t:"], (true, true)),
            // A common prefix needs more than one token top down.
            (&["s: a b", "s: a c"], (false, true)),
            // An empty rule whose FOLLOW overlaps the other rule.
            (&["s: t a", "t: a", "t:"], (false, false)),
            (&["s: s + a", "s: a"], (false, true)),
            // LR(1) but not LALR(1): merging states would add a conflict.
            (
                &[
                    "s: a x b", "s: b y b", "s: a y c", "s: b x c", "x: +", "y: +",
                ],
                (false, true),
            ),
            // Ambiguous.
            (&["s: s + s", "s: a"], (false, false)),
            // Both rules of `s` end together on `a b`.
            (&["s: a s", "s: b", "s: a b"], (false, false)),
            // `s` can wrap itself forever.
            (&["s: t", "t: s", "t: a"], (false, false)),
        ] {
            assert_eq!(classes(rules), expected, "{rules:?}");
        }
    }
}
