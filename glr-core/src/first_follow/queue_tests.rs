//! Compare the rule queue with plain sweeps over every rule, and bound the
//! work it does on long chains.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

type Sets = BTreeMap<SymbolId, BTreeSet<usize>>;

fn grammar(rules: impl IntoIterator<Item = (u16, Vec<Symbol>)>, tokens: u16) -> Grammar {
    let mut grammar = Grammar::new("queue".to_string());
    for id in 1..=tokens {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: format!("t{id}"),
                pattern: TokenPattern::String(format!("t{id}")),
                fragile: false,
            },
        );
    }
    for (index, (lhs, rhs)) in rules.into_iter().enumerate() {
        let lhs = SymbolId(lhs);
        if index == 0 {
            grammar.set_start_symbol(lhs);
        }
        grammar.rule_names.insert(lhs, format!("r{}", lhs.0));
        grammar.add_rule(Rule {
            lhs,
            rhs,
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(index as u16),
        });
    }
    grammar
}

/// The textbook definition: repeat every rule until a pass adds nothing.
fn sweep(grammar: &Grammar) -> (Sets, Sets, BTreeSet<SymbolId>) {
    let (mut first, mut follow) = (Sets::new(), Sets::new());
    let mut nullable = BTreeSet::new();
    let start = crate::grammar_start::analysis_start_symbol(grammar).unwrap();
    follow.entry(start).or_default().insert(0);
    loop {
        let size = |sets: &Sets| sets.values().map(BTreeSet::len).sum::<usize>();
        let before = (size(&first), size(&follow), nullable.len());
        for rule in grammar.all_rules() {
            // FIRST of the suffix after each position, and whether it is empty.
            let mut after = (BTreeSet::new(), true);
            for symbol in rule.rhs.iter().rev() {
                match symbol {
                    Symbol::Terminal(id) => after = (BTreeSet::from([usize::from(id.0)]), false),
                    Symbol::NonTerminal(id) => {
                        let mut add = after.0.clone();
                        if after.1 {
                            add.extend(follow.get(&rule.lhs).into_iter().flatten());
                        }
                        follow.entry(*id).or_default().extend(add);
                        if !nullable.contains(id) {
                            after = (BTreeSet::new(), false);
                        }
                        after.0.extend(first.get(id).into_iter().flatten());
                    }
                    Symbol::Epsilon => {}
                    other => panic!("not normalized: {other:?}"),
                }
            }
            first.entry(rule.lhs).or_default().extend(after.0);
            if after.1 {
                nullable.insert(rule.lhs);
            }
        }
        if before == (size(&first), size(&follow), nullable.len()) {
            return (first, follow, nullable);
        }
    }
}

#[test]
fn random_grammars_match_plain_sweeps() {
    const TOKENS: u16 = 5;
    let mut random = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |limit: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random >> 16) % limit
    };
    let mut nullable_rules = 0;
    for case in 0..3_000 {
        let owners = 1 + below(9) as u16;
        let mut rules = Vec::new();
        for owner in 0..owners {
            for _ in 0..1 + below(3) {
                let rhs = (0..below(5))
                    .map(|_| match below(5) {
                        0 | 1 => Symbol::Terminal(SymbolId(1 + below(TOKENS.into()) as u16)),
                        _ => Symbol::NonTerminal(SymbolId(10 + below(owners.into()) as u16)),
                    })
                    .collect::<Vec<_>>();
                let rhs = if rhs.is_empty() {
                    vec![Symbol::Epsilon]
                } else {
                    rhs
                };
                rules.push((10 + owner, rhs));
            }
        }
        let grammar = grammar(rules, TOKENS);
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        let (first, follow, nullable) = sweep(&grammar);
        nullable_rules += nullable.len();
        for id in grammar.rules.keys() {
            let actual = |set: Option<&FixedBitSet>| set.unwrap().ones().collect::<BTreeSet<_>>();
            let expected = |sets: &Sets| sets.get(id).cloned().unwrap_or_default();
            assert_eq!(
                actual(sets.first(*id)),
                expected(&first),
                "case {case} FIRST {id:?}"
            );
            assert_eq!(
                actual(sets.follow(*id)),
                expected(&follow),
                "case {case} FOLLOW {id:?}"
            );
            assert_eq!(
                sets.is_nullable(*id),
                nullable.contains(id),
                "case {case} {id:?}"
            );
        }
    }
    assert!(nullable_rules > 1_000, "{nullable_rules}");
}

#[test]
fn a_chain_visits_each_rule_a_few_times() {
    // FIRST travels from the last rule to the first, against rule order. Plain
    // sweeps visit all 4,000 rules once per link, 16 million visits.
    const LINKS: u16 = 4_000;
    let link = |i: u16| {
        let next = if i + 1 < LINKS {
            Symbol::NonTerminal(SymbolId(11 + i))
        } else {
            Symbol::Terminal(SymbolId(1))
        };
        (10 + i, vec![next])
    };
    let grammar = grammar((0..LINKS).map(link), 1);
    let mut builder = FirstFollowBuilder::new(&grammar, BTreeSet::new());
    let mut visits = 0;
    let mut work = builder.first_queue();
    while let Some(rule) = work.next() {
        visits += 1;
        if builder.absorb_rule_first_set(rule).unwrap() {
            work.changed(rule.lhs);
        }
    }
    assert!(visits <= 2 * usize::from(LINKS), "{visits} visits");
    assert!(
        builder
            .first
            .values()
            .all(|set| set.contains(1) || set.is_clear())
    );
    assert!(builder.first.get(&SymbolId(10)).unwrap().contains(1));
}
