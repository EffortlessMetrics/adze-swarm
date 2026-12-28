//! LL(1) and LR(1) membership, from the grammar's own parser construction.

use adze_glr_core::{FirstFollowSets, ItemSetCollection};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
use std::collections::{HashMap, HashSet};

pub(super) struct Classes {
    pub(super) ll1: bool,
    pub(super) lr1: bool,
}

/// `None` when the grammar has no FIRST and FOLLOW sets.
pub(super) fn classify(grammar: &Grammar) -> Option<Classes> {
    Some(Classes {
        ll1: is_ll1(grammar)?,
        lr1: is_lr1(grammar)?,
    })
}

/// Expand optional, repeated and grouped parts, and compute the sets.
fn normalize(mut grammar: Grammar) -> Option<(Grammar, FirstFollowSets)> {
    match FirstFollowSets::compute_normalized(&mut grammar) {
        Ok(sets) => Some((grammar, sets)),
        Err(_) => {
            grammar.drop_iterative();
            None
        }
    }
}

/// The start that table generation uses: the declared one, or the first rule.
fn effective_start(grammar: &Grammar) -> Option<SymbolId> {
    match grammar.explicit_start_symbol() {
        Some(_) => grammar.start_symbol(),
        None => grammar.all_rules().next().map(|rule| rule.lhs),
    }
}

/// Hands out symbol IDs that the grammar doesn't use.
struct FreshIds(u16);

impl FreshIds {
    fn new(grammar: &Grammar) -> Self {
        let externals = grammar.externals.iter().map(|external| external.symbol_id);
        let used = grammar.tokens.keys().chain(grammar.rules.keys()).copied();
        Self(used.chain(externals).map(|id| id.0).max().unwrap_or(0))
    }

    fn next(&mut self) -> Option<SymbolId> {
        self.0 = self.0.checked_add(1)?;
        Some(SymbolId(self.0))
    }
}

fn add_rule(grammar: &mut Grammar, lhs: SymbolId, rhs: Vec<Symbol>) {
    grammar.rules.entry(lhs).or_default().push(Rule {
        lhs,
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    });
}

/// No two rules of one symbol can start with, or be followed by, the same token.
fn is_ll1(grammar: &Grammar) -> Option<bool> {
    let mut grammar = grammar.clone();
    if grammar.explicit_start_symbol().is_none() {
        grammar.start_symbol = effective_start(&grammar);
    }
    // Normalization writes a repeat as a left-recursive rule, which is never
    // LL(1). Write it right-recursively first.
    let mut ids = FreshIds::new(&grammar);
    let mut repeats = Vec::new();
    for rule in grammar.rules.values_mut().flatten() {
        for symbol in &mut rule.rhs {
            lower_repeats(symbol, &mut ids, &mut repeats)?;
        }
    }
    for (id, item) in repeats {
        add_rule(&mut grammar, id, vec![item, Symbol::NonTerminal(id)]);
        add_rule(&mut grammar, id, vec![Symbol::Epsilon]);
    }

    let (grammar, sets) = normalize(grammar)?;
    Some(grammar.rules.iter().all(|(&symbol, rules)| {
        let mut seen = HashSet::new();
        rules.iter().all(|rule| {
            let Ok(mut predict) = sets.first_of_sequence(&rule.rhs) else {
                return false;
            };
            if is_nullable(rule, &sets)
                && let Some(follow) = sets.follow(symbol)
            {
                predict.union_with(follow);
            }
            predict.ones().all(|token| seen.insert(token))
        })
    }))
}

/// Replace each repeat of an item with a new symbol, listed in `repeats`.
fn lower_repeats(
    symbol: &mut Symbol,
    ids: &mut FreshIds,
    repeats: &mut Vec<(SymbolId, Symbol)>,
) -> Option<()> {
    match symbol {
        Symbol::Optional(inner) => lower_repeats(inner, ids, repeats)?,
        Symbol::Choice(items) | Symbol::Sequence(items) => {
            for item in items {
                lower_repeats(item, ids, repeats)?;
            }
        }
        Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            lower_repeats(inner, ids, repeats)?;
            let item = (**inner).clone();
            let id = ids.next()?;
            repeats.push((id, item.clone()));
            let rest = Symbol::NonTerminal(id);
            *symbol = if matches!(symbol, Symbol::Repeat(_)) {
                rest
            } else {
                Symbol::Sequence(vec![item, rest])
            };
        }
        Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) | Symbol::Epsilon => {}
    }
    Some(())
}

fn is_nullable(rule: &Rule, sets: &FirstFollowSets) -> bool {
    rule.rhs.iter().all(|symbol| match symbol {
        Symbol::NonTerminal(id) => sets.is_nullable(*id),
        Symbol::Epsilon => true,
        _ => false,
    })
}

/// No state of the canonical automaton has two actions for one token.
fn is_lr1(grammar: &Grammar) -> Option<bool> {
    let start = effective_start(grammar)?;
    let (mut grammar, _) = normalize(grammar.clone())?;

    // Reducing `accept: start` at the end of input stands for accepting. The
    // end gets its own ID, because a token may use ID zero.
    let mut ids = FreshIds::new(&grammar);
    let (accept, end) = (ids.next()?, ids.next()?);
    let pattern = TokenPattern::String("end of input".into());
    grammar.tokens.insert(
        end,
        Token {
            name: "end".into(),
            pattern,
            fragile: false,
        },
    );
    add_rule(&mut grammar, accept, vec![Symbol::NonTerminal(start)]);
    let sets = FirstFollowSets::compute(&grammar).ok()?;
    let collection = ItemSetCollection::build_canonical_collection_augmented(
        &grammar, &sets, accept, start, end,
    );
    if collection.sets.is_empty() {
        return None;
    }

    Some(collection.sets.iter().all(|set| {
        let mut shifts = HashSet::new();
        let mut reductions = HashMap::new();
        for item in &set.items {
            if item.is_reduce_item(&grammar) {
                if *reductions.entry(item.lookahead).or_insert(item.rule_id) != item.rule_id {
                    return false;
                }
            } else if let Some(Symbol::Terminal(id) | Symbol::External(id)) =
                item.next_symbol(&grammar)
            {
                shifts.insert(*id);
            }
        }
        !reductions.keys().any(|token| shifts.contains(token))
    }))
}

#[cfg(test)]
mod tests {
    use super::super::GLRGrammarValidator;
    use adze_ir::builder::GrammarBuilder;
    use adze_ir::{
        Grammar, ProductionId, Rule, Symbol, Symbol::NonTerminal as N, Symbol::Terminal as T,
        SymbolId, Token, TokenPattern,
    };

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
    #[cfg_attr(
        miri,
        ignore = "building this many item sets is slow under Miri, and reaches no unsafe code"
    )]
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
    /// Classes of rules without a declared start. IDs below 10 are tokens.
    fn raw_classes(rules: &[(u16, Vec<Symbol>)]) -> (bool, bool) {
        let mut grammar = Grammar::new("g".into());
        for id in 0..3 {
            let text = ["z", "a", "b"][usize::from(id)];
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: text.into(),
                    pattern: TokenPattern::String(text.into()),
                    fragile: false,
                },
            );
        }
        for (index, (lhs, rhs)) in rules.iter().enumerate() {
            grammar.add_rule(Rule {
                lhs: SymbolId(*lhs),
                rhs: rhs.clone(),
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(index as u16),
            });
        }
        let result = GLRGrammarValidator::new().validate(&grammar);
        assert!(result.is_valid, "{rules:?}: {:?}", result.errors);
        (result.stats.is_ll1, result.stats.is_lr1)
    }

    #[test]
    fn an_undeclared_start_is_the_first_rule() {
        let (a, s, t) = (SymbolId(1), SymbolId(10), SymbolId(11));
        // `s: t`, `t: s | a` can wrap itself forever.
        let rules = [(10, vec![N(t)]), (11, vec![N(s)]), (11, vec![T(a)])];
        assert_eq!(raw_classes(&rules), (false, false));
        assert_eq!(raw_classes(&[(10, vec![T(a)])]), (true, true));
    }

    #[test]
    fn token_zero_is_not_the_end_of_input() {
        let (z, a) = (SymbolId(0), SymbolId(1));
        // `s: a | a z`
        let rules = [(10, vec![T(a)]), (10, vec![T(a), T(z)])];
        assert_eq!(raw_classes(&rules), (false, true));
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "building this many item sets is slow under Miri, and reaches no unsafe code"
    )]
    fn repeats_are_ll1_when_one_token_ends_them() {
        let (a, b) = (SymbolId(1), SymbolId(2));
        let many = |symbol| Symbol::Repeat(Box::new(symbol));
        let some = |symbol| Symbol::RepeatOne(Box::new(symbol));
        for (rhs, expected) in [
            (vec![many(T(a)), T(b)], (true, true)),
            (vec![some(T(a)), T(b)], (true, true)),
            (
                vec![many(Symbol::Sequence(vec![some(T(a)), T(b)]))],
                (true, true),
            ),
            // `a` can continue the repeat or follow it.
            (vec![many(T(a)), T(a)], (false, true)),
        ] {
            assert_eq!(raw_classes(&[(10, rhs.clone())]), expected, "{rhs:?}");
        }
    }
}
