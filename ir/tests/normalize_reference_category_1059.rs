//! #1059: rules and scanner slots need distinct columns. Normalization
//! checks the role of each declared symbol before expanding helpers.
//!
//! Table construction dispatches on the reference variant. A rule owner
//! named as a terminal becomes a token the lexer never produces; a token or
//! external token named as a nonterminal becomes a symbol that derives
//! nothing. Both used to build silently.

use adze_glr_core::FirstFollowSets;
use adze_ir::{
    AliasSequence, ExternalToken, FieldId, Grammar, GrammarError, ProductionId, Rule, Symbol,
    SymbolId, Token, TokenPattern,
};

fn token(name: &str) -> Token {
    Token {
        name: name.to_string(),
        pattern: TokenPattern::String(name.to_string()),
        fragile: false,
    }
}

fn rule(lhs: u16, rhs: Vec<Symbol>, production: u16) -> Rule {
    Rule {
        lhs: SymbolId(lhs),
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(production),
    }
}

/// Start `1`, token `2`, second rule owner `3 -> 2`, external token `4`.
fn base(start_rhs: Vec<Symbol>) -> Grammar {
    let mut grammar = Grammar::new("category".to_string());
    grammar.start_symbol = Some(SymbolId(1));
    grammar.tokens.insert(SymbolId(2), token("a"));
    grammar.externals.push(ExternalToken {
        name: "scanned".to_string(),
        symbol_id: SymbolId(4),
    });
    grammar.add_rule(rule(1, start_rhs, 0));
    grammar.add_rule(rule(3, vec![Symbol::Terminal(SymbolId(2))], 1));
    grammar
}

fn assert_refused(start_rhs: Vec<Symbol>, symbol: u16, referenced_as: &str, defined_as: &str) {
    let mut grammar = base(start_rhs);
    let before = grammar.clone();

    let error = grammar.try_normalize().expect_err("mismatch is refused");

    match error {
        GrammarError::SymbolCategoryMismatch {
            symbol: found,
            referencing_rule,
            referenced_as: found_reference,
            defined_as: found_definition,
        } => {
            assert_eq!(found, SymbolId(symbol));
            assert_eq!(referencing_rule, SymbolId(1));
            assert_eq!(found_reference, referenced_as);
            assert_eq!(found_definition, defined_as);
        }
        other => panic!("expected SymbolCategoryMismatch, got {other:?}"),
    }
    assert_eq!(grammar, before, "refusal must not mutate the grammar");
}

#[test]
fn test_normalize_rule_owner_named_as_terminal_is_refused() {
    assert_refused(vec![Symbol::Terminal(SymbolId(3))], 3, "terminal", "rule");
}

#[test]
fn test_normalize_token_named_as_nonterminal_is_refused() {
    assert_refused(
        vec![Symbol::NonTerminal(SymbolId(2))],
        2,
        "nonterminal",
        "token",
    );
}

#[test]
fn test_normalize_external_named_as_nonterminal_is_refused() {
    assert_refused(
        vec![Symbol::NonTerminal(SymbolId(4))],
        4,
        "nonterminal",
        "external token",
    );
}

#[test]
fn test_normalize_nested_mismatch_is_refused() {
    assert_refused(
        vec![Symbol::Repeat(Box::new(Symbol::Choice(vec![
            Symbol::Terminal(SymbolId(2)),
            Symbol::Sequence(vec![Symbol::NonTerminal(SymbolId(2))]),
        ])))],
        2,
        "nonterminal",
        "token",
    );
}

#[test]
fn test_first_follow_reports_mismatch_instead_of_empty_first_set() {
    // Downstream witness: without admission the token named as a
    // nonterminal contributes an empty FIRST set and the start derives
    // nothing, while every builder reports success.
    let grammar = base(vec![
        Symbol::NonTerminal(SymbolId(4)),
        Symbol::Terminal(SymbolId(2)),
    ]);

    let error = FirstFollowSets::compute(&grammar).expect_err("mismatch reaches the caller");

    assert!(
        error.to_string().contains("external token"),
        "expected the category mismatch, got {error}"
    );
}

fn reject_conflict_before_rewrite(grammar: Grammar, reason: &str) {
    let mut input = grammar.clone();
    let saved = serde_json::to_vec(&input).unwrap();
    let ordinary = input.try_normalize().expect_err("invalid input role");
    assert_eq!(input, grammar);
    let recording = input
        .try_normalize_with_repeat_field_origins()
        .expect_err("invalid repeat input role");
    assert_eq!(input, grammar);
    assert_eq!(serde_json::to_vec(&input).unwrap(), saved);
    let direct = grammar
        .validate()
        .expect_err("validator accepts invalid roles");
    for error in [ordinary, recording, direct] {
        let GrammarError::ConflictError(message) = error else {
            panic!("expected input-role conflict, got {error:?}")
        };
        assert!(
            message.contains(reason)
                && message.contains("category")
                && message.contains("distinct"),
            "{message}"
        );
    }
    assert!(FirstFollowSets::compute(&grammar).is_err());
    assert!(FirstFollowSets::compute_normalized(&mut input).is_err());
    assert_eq!(input, grammar);
}

#[test]
fn input_role_conflict_rejects_consumed_rule_even_with_token_metadata() {
    let mut grammar = base(vec![
        Symbol::RepeatOne(Box::new(Symbol::Optional(Box::new(Symbol::Terminal(
            SymbolId(5),
        ))))),
        Symbol::NonTerminal(SymbolId(5)),
    ]);
    grammar.tokens.insert(SymbolId(5), token("dual"));
    grammar.add_rule(rule(5, vec![Symbol::Terminal(SymbolId(2))], 2));
    grammar.fields.insert(FieldId(0), "body".into());
    grammar.rules.get_mut(&SymbolId(1)).unwrap()[0].fields = vec![(FieldId(0), 0)];
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![None, Some("value".into())],
        },
    );
    reject_conflict_before_rewrite(grammar, "rule owner");
}

#[test]
fn input_role_conflict_rejects_an_external_reference_on_a_rule() {
    let grammar = base(vec![Symbol::Optional(Box::new(Symbol::External(
        SymbolId(3),
    )))]);
    reject_conflict_before_rewrite(grammar, "rule owner");
}

#[test]
fn input_role_conflict_rejects_undeclared_eof_as_an_extra() {
    let mut grammar = base(vec![Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(
        2,
    ))))]);
    grammar.extras.push(SymbolId(0));
    reject_conflict_before_rewrite(grammar, "EOF");
}

#[test]
fn declared_extra_can_precede_its_wrapper_production() {
    for wrapper in [SymbolId(0), SymbolId(11)] {
        for empty_bucket in [false, true] {
            let mut g = base(vec![Symbol::Optional(Box::new(Symbol::Terminal(
                SymbolId(2),
            )))]);
            g.extras.push(wrapper);
            g.tokens.insert(SymbolId(5), token(" "));
            g.set_wrapper_token_relation(wrapper, SymbolId(5));
            if empty_bucket {
                g.rules.entry(wrapper).or_default();
            }
            g.validate()
                .expect("the compiler can materialize the wrapper rule");
            let mut recorded = g.clone();
            g.try_normalize().unwrap();
            recorded.try_normalize_with_repeat_field_origins().unwrap();
            assert_eq!(g, recorded);
            g.validate().unwrap();
            assert_eq!(g.wrapper_token_for(wrapper), Some(SymbolId(5)));
            assert_eq!(
                g.rules.get(&wrapper).map(Vec::len),
                empty_bucket.then_some(0)
            );
        }
    }
}

#[test]
fn extra_relation_requires_a_token_and_does_not_register_an_input() {
    for backing in [SymbolId(3), SymbolId(4), SymbolId(17)] {
        let mut g = base(vec![Symbol::Terminal(SymbolId(2))]);
        g.extras.push(SymbolId(11));
        g.set_wrapper_token_relation(SymbolId(11), backing);
        let error = g.validate().expect_err("rule, scanner or missing token");
        assert!(error.to_string().contains("extra symbol 11"), "{error}");
        g.extras = vec![SymbolId(0)];
        g.set_wrapper_token_relation(SymbolId(0), backing);
        reject_conflict_before_rewrite(g, "EOF");
    }
    let mut consumed = base(vec![Symbol::Terminal(SymbolId(0))]);
    consumed.extras.push(SymbolId(0));
    consumed.set_wrapper_token_relation(SymbolId(0), SymbolId(2));
    let before = consumed.clone();
    for error in [
        consumed.validate().unwrap_err(),
        consumed.try_normalize().unwrap_err(),
        consumed
            .try_normalize_with_repeat_field_origins()
            .unwrap_err(),
    ] {
        assert!(
            matches!(
                error,
                GrammarError::SymbolCategoryMismatch {
                    symbol: SymbolId(0),
                    referenced_as: "terminal",
                    defined_as: "rule",
                    ..
                }
            ),
            "{error}"
        );
        assert_eq!(consumed, before);
    }
}

#[test]
fn a_rule_can_reference_a_declared_pattern_wrapper() {
    for nested_extra in [true, false] {
        for empty_bucket in [false, true] {
            let wrapper = SymbolId(11);
            let mut g = base(vec![Symbol::NonTerminal(wrapper)]);
            if nested_extra {
                g.extras.push(SymbolId(1));
                g.set_start_symbol(SymbolId(3));
            }
            g.tokens.insert(SymbolId(5), token(" "));
            g.set_wrapper_token_relation(wrapper, SymbolId(5));
            if empty_bucket {
                g.rules.entry(wrapper).or_default();
            }
            g.validate().expect("the builder supplies the unit rule");
            g.try_normalize_with_repeat_field_origins().unwrap();
            g.validate().unwrap();
            g.add_rule(rule(11, vec![Symbol::Terminal(SymbolId(5))], 2));
            g.validate().unwrap();
            FirstFollowSets::compute(&g).unwrap();
        }
    }
}

#[test]
fn a_wrapper_cannot_consume_rule_metadata_as_input() {
    let mut g = base(vec![Symbol::Terminal(SymbolId(2))]);
    g.tokens.insert(SymbolId(3), token(" "));
    g.extras.push(SymbolId(11));
    g.set_wrapper_token_relation(SymbolId(11), SymbolId(3));
    reject_conflict_before_rewrite(g.clone(), "rule owner");
    // A real production means that the builder never creates the latent
    // terminal reference, even if the relation names a rule owner.
    g.add_rule(rule(11, vec![Symbol::NonTerminal(SymbolId(3))], 2));
    g.validate().unwrap();
    g.try_normalize().unwrap();
    FirstFollowSets::compute(&g).unwrap();
}

#[test]
fn a_scanner_must_not_share_a_wrapper_that_will_gain_a_rule() {
    let mut g = base(vec![Symbol::Terminal(SymbolId(2))]);
    g.tokens.insert(SymbolId(5), token(" "));
    g.extras.push(SymbolId(4));
    g.set_wrapper_token_relation(SymbolId(4), SymbolId(5));
    let before = g.clone();
    for error in [
        g.validate().unwrap_err(),
        g.try_normalize().unwrap_err(),
        g.try_normalize_with_repeat_field_origins().unwrap_err(),
    ] {
        assert!(
            matches!(error, GrammarError::ConflictError(ref message)
            if message.contains("scanner") && message.contains("symbol 4")),
            "{error}"
        );
        assert_eq!(g, before);
    }
    g.add_rule(rule(4, vec![Symbol::Terminal(SymbolId(5))], 2));
    reject_conflict_before_rewrite(g, "scanner");
}

#[test]
fn scanner_only_wrapper_is_a_syntax_rule_but_needs_a_token_for_extra_preflight() {
    let wrapper = SymbolId(11);
    for empty_bucket in [true, false] {
        let mut g = base(vec![Symbol::NonTerminal(wrapper)]);
        if empty_bucket {
            g.rules.entry(wrapper).or_default();
        }
        g.set_wrapper_token_relation(wrapper, SymbolId(4));
        g.validate().unwrap();
        g.try_normalize().unwrap();
        g.validate().unwrap();
        g.extras.push(wrapper);
        let error = g.validate().unwrap_err();
        assert!(error.to_string().contains("extra symbol 11"), "{error}");
        g.tokens.insert(SymbolId(4), token(" "));
        g.validate().unwrap();
    }
}

fn check_pending_role_conflict(mut g: Grammar, expected: &str) {
    let before = g.clone();
    for error in [
        g.try_normalize().unwrap_err(),
        g.try_normalize_with_repeat_field_origins().unwrap_err(),
        g.validate().unwrap_err(),
    ] {
        assert!(
            matches!(error,GrammarError::ConflictError(ref reason) if reason.contains(expected)),
            "{error}"
        );
        assert_eq!(g, before);
    }
}

#[test]
fn scanner_slots_cannot_supply_pending_rule_owners() {
    let mut g = base(vec![Symbol::Terminal(SymbolId(2))]);
    g.externals.push(ExternalToken {
        name: "item".into(),
        symbol_id: SymbolId(5),
    });
    g.extras.push(SymbolId(4));
    g.set_wrapper_token_relation(SymbolId(4), SymbolId(5));
    check_pending_role_conflict(g, "scanner");
}

#[test]
fn normalization_must_not_activate_a_scanner_collision_by_moving_a_rule() {
    let mut g = base(vec![Symbol::Terminal(SymbolId(2))]);
    g.rules
        .entry(SymbolId(4))
        .or_default()
        .push(rule(3, vec![Symbol::Terminal(SymbolId(2))], 2));
    g.set_wrapper_token_relation(SymbolId(4), SymbolId(2));
    check_pending_role_conflict(g, "scanner");
}

#[test]
fn pending_wrappers_are_checked_before_their_rules_are_referenced() {
    let mut g = base(vec![Symbol::Terminal(SymbolId(2))]);
    let wrapper = SymbolId(11);
    for (id, reason) in [(0, "EOF"), (3, "rule owner"), (11, "rule owner")] {
        g.set_wrapper_token_relation(wrapper, SymbolId(id));
        check_pending_role_conflict(g.clone(), reason);
    }
    g.set_wrapper_token_relation(wrapper, SymbolId(17));
    g.try_normalize().unwrap();
    assert!(matches!(
        g.validate(),
        Err(GrammarError::UnresolvedSymbolInRule {
            symbol: SymbolId(17),
            referencing_rule: SymbolId(11),
            ..
        })
    ));
}

#[test]
fn extras_may_reserve_an_id_but_need_a_definition_to_validate() {
    let missing = SymbolId(11);
    let mut g = base(vec![Symbol::Optional(Box::new(Symbol::Terminal(
        SymbolId(2),
    )))]);
    g.extras = vec![SymbolId(2), SymbolId(3), SymbolId(4)];
    g.validate().expect("token, wrapper and scanner extras");
    g.extras.push(missing);
    g.rules.entry(missing).or_default();
    for _ in 0..2 {
        let err = g.validate().expect_err("missing extra definition");
        assert!(
            matches!(err, GrammarError::ConflictError(ref message)
            if message.contains("category") && message.contains("extra symbol 11")
                && message.contains("Declare")),
            "{err}"
        );
        g.try_normalize().expect("reserve a forward reference");
        assert!(g.rules[&missing].is_empty());
        assert!(g.all_rules().all(|rule| rule.lhs != missing));
        let before = g.clone();
        let err = FirstFollowSets::compute_normalized(&mut g).unwrap_err();
        assert!(err.to_string().contains("extra symbol 11"), "{err}");
        assert_eq!(g, before);
    }
    g.tokens.insert(missing, token("fixed"));
    g.validate().unwrap();
    FirstFollowSets::compute(&g).unwrap();
}

#[test]
fn token_metadata_alone_does_not_register_a_scanner() {
    for id in [SymbolId(0), SymbolId(2)] {
        let mut g = base(vec![Symbol::Optional(Box::new(Symbol::External(id)))]);
        g.tokens.insert(id, token("declared"));
        let before = g.clone();
        for error in [
            g.validate().unwrap_err(),
            g.try_normalize().unwrap_err(),
            g.try_normalize_with_repeat_field_origins().unwrap_err(),
        ] {
            assert!(
                matches!(error, GrammarError::UnresolvedExternalSymbolInRule {
                symbol, referencing_rule: SymbolId(1), ..
            } if symbol == id),
                "{error}"
            );
        }
        assert_eq!(g, before);
        assert!(FirstFollowSets::compute_normalized(&mut g).is_err());
        assert_eq!(g, before);
    }
}

#[test]
fn registered_zero_is_a_real_input_with_a_separate_end_marker() {
    let id = SymbolId(0);
    for (scanner, metadata, input) in [
        (false, true, Symbol::Terminal(id)),
        (true, false, Symbol::Terminal(id)),
        (true, false, Symbol::External(id)),
        (true, true, Symbol::External(id)),
    ] {
        let mut g = base(vec![Symbol::RepeatOne(Box::new(input))]);
        if scanner {
            g.externals.push(ExternalToken {
                name: "zero".into(),
                symbol_id: id,
            });
        }
        if metadata {
            g.tokens.insert(id, token("zero"));
        }
        g.extras.push(id);
        g.validate().expect("registered zero");
        let mut tracked = g.clone();
        g.try_normalize().unwrap();
        tracked.try_normalize_with_repeat_field_origins().unwrap();
        assert_eq!(g, tracked);
        tracked.try_normalize().unwrap();
        assert_eq!(g, tracked);
        assert!(!g.rules.contains_key(&id));
        g.validate().expect("normalized input");
        let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
        assert_eq!(
            ff.first(SymbolId(1)).unwrap().ones().collect::<Vec<_>>(),
            [0]
        );
        let follow = ff.follow(SymbolId(1)).unwrap();
        assert_eq!(follow.ones().collect::<Vec<_>>(), [follow.len() - 1]);
        assert!(follow.len() > 1);
    }
}

#[test]
fn unassigned_nonzero_references_preserve_the_forward_declaration_boundary() {
    let id = SymbolId(11);
    for input in [
        Symbol::Terminal(id),
        Symbol::NonTerminal(id),
        Symbol::External(id),
    ] {
        let mut g = base(vec![Symbol::Optional(Box::new(input))]);
        g.try_normalize().unwrap();
        assert!(!g.rules.contains_key(&id));
        assert!(matches!(g.validate(),
            Err(GrammarError::UnresolvedSymbolInRule { symbol, .. }
                | GrammarError::UnresolvedExternalSymbolInRule { symbol, .. }) if symbol == id
        ));
    }
}

#[test]
fn input_role_conflict_rejects_undeclared_eof_inside_choices() {
    for zero in [Symbol::Terminal(SymbolId(0)), Symbol::External(SymbolId(0))] {
        let grammar = base(vec![Symbol::Choice(vec![
            Symbol::Terminal(SymbolId(2)),
            zero,
        ])]);
        reject_conflict_before_rewrite(grammar, "EOF");
    }
}

#[test]
fn input_role_conflict_rejects_a_scanner_slot_on_a_rule() {
    let mut grammar = base(vec![Symbol::Optional(Box::new(Symbol::NonTerminal(
        SymbolId(3),
    )))]);
    grammar.externals[0].symbol_id = SymbolId(3);
    reject_conflict_before_rewrite(grammar, "scanner");
}

#[test]
fn input_role_conflict_rejects_duplicate_scanner_slots() {
    let mut grammar = base(vec![Symbol::Repeat(Box::new(Symbol::External(SymbolId(
        4,
    ))))]);
    grammar.externals.push(ExternalToken {
        name: "other".into(),
        symbol_id: SymbolId(4),
    });
    reject_conflict_before_rewrite(grammar, "scanner");
}

#[test]
fn test_normalize_matching_and_metadata_only_overlap_are_admitted() {
    // A token entry can carry the rule's metadata. Its column is a
    // GOTO, so the optional input uses a separate token instead.
    let mut grammar = base(vec![
        Symbol::Terminal(SymbolId(2)),
        Symbol::NonTerminal(SymbolId(3)),
        Symbol::External(SymbolId(4)),
        Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(6)))),
        Symbol::NonTerminal(SymbolId(5)),
    ]);
    grammar.tokens.insert(SymbolId(5), token("dual"));
    grammar.tokens.insert(SymbolId(6), token("input"));
    grammar.add_rule(rule(5, vec![Symbol::Terminal(SymbolId(2))], 2));

    grammar
        .try_normalize()
        .expect("matching references normalize");
    grammar.validate().expect("normalized grammar validates");
}

/// A bucket key alone does not make a symbol a rule owner: only a rule
/// whose own `lhs` is the symbol does. These grammars carry a key for the
/// token or external token with no such rule behind it.
fn phantom_owner_cases() -> Vec<(&'static str, Grammar, u16, &'static str)> {
    let mut empty_token_bucket = base(vec![Symbol::NonTerminal(SymbolId(2))]);
    empty_token_bucket.rules.entry(SymbolId(2)).or_default();

    let mut empty_external_bucket = base(vec![Symbol::NonTerminal(SymbolId(4))]);
    empty_external_bucket.rules.entry(SymbolId(4)).or_default();

    let mut foreign_bucket = base(vec![Symbol::NonTerminal(SymbolId(2))]);
    foreign_bucket
        .rules
        .entry(SymbolId(2))
        .or_default()
        .push(rule(3, vec![Symbol::Terminal(SymbolId(2))], 2));

    vec![
        ("empty token bucket", empty_token_bucket, 2, "token"),
        (
            "empty external bucket",
            empty_external_bucket,
            4,
            "external token",
        ),
        ("bucket holding another owner", foreign_bucket, 2, "token"),
    ]
}

#[test]
fn test_normalize_bucket_key_without_owned_rule_is_refused_on_first_call() {
    for (label, mut grammar, symbol, defined_as) in phantom_owner_cases() {
        let before = grammar.clone();

        let error = grammar
            .try_normalize()
            .expect_err("a key without an owned rule is not a rule owner");

        assert!(
            matches!(
                error,
                GrammarError::SymbolCategoryMismatch {
                    symbol: found,
                    referenced_as: "nonterminal",
                    defined_as: found_definition,
                    ..
                } if found == SymbolId(symbol) && found_definition == defined_as
            ),
            "{label}: expected SymbolCategoryMismatch, got {error:?}"
        );
        assert_eq!(grammar, before, "{label}: refusal must not mutate");
    }
}

#[test]
fn test_first_follow_refuses_bucket_key_without_owned_rule() {
    for (label, grammar, _, defined_as) in phantom_owner_cases() {
        let error = FirstFollowSets::compute(&grammar)
            .expect_err("a key without an owned rule is not a rule owner");

        assert!(
            error.to_string().contains(defined_as),
            "{label}: expected the category mismatch, got {error}"
        );
    }
}

#[test]
fn test_normalize_rule_owner_under_foreign_key_named_as_terminal_is_refused() {
    // Rule owner 6 lives only under bucket key 7. It is still a rule owner,
    // so naming it as a terminal is a mismatch on the first call.
    let mut grammar = base(vec![Symbol::Terminal(SymbolId(6))]);
    grammar.rules.entry(SymbolId(7)).or_default().push(rule(
        6,
        vec![Symbol::Terminal(SymbolId(2))],
        2,
    ));
    let before = grammar.clone();

    let error = grammar.try_normalize().expect_err("mismatch is refused");

    assert!(
        matches!(
            error,
            GrammarError::SymbolCategoryMismatch {
                symbol: SymbolId(6),
                referenced_as: "terminal",
                defined_as: "rule",
                ..
            }
        ),
        "expected SymbolCategoryMismatch, got {error:?}"
    );
    assert_eq!(grammar, before);
}

#[test]
fn test_normalize_helper_avoids_rule_owner_stored_under_foreign_key() {
    // #978: rule owner 1007 lives under bucket key 7. The allocator's first
    // candidate is the maximum occupied ID plus 1000; if only the key
    // counted as occupied, the optional's helper would be 1007 and absorb
    // the unrelated production, putting token 2 in FIRST(start).
    let mut grammar = base(vec![Symbol::Optional(Box::new(Symbol::External(
        SymbolId(4),
    )))]);
    grammar.rules.entry(SymbolId(7)).or_default().push(rule(
        1007,
        vec![Symbol::Terminal(SymbolId(2))],
        2,
    ));

    let before = FirstFollowSets::compute(&grammar).expect("first/follow");
    let first_before: Vec<usize> = before
        .first(SymbolId(1))
        .expect("start has a FIRST set")
        .ones()
        .collect();

    grammar.try_normalize().expect("normalizes");

    let after = FirstFollowSets::compute(&grammar).expect("first/follow");
    let first_after: Vec<usize> = after
        .first(SymbolId(1))
        .expect("start has a FIRST set")
        .ones()
        .collect();
    let owned_by_1007 = grammar
        .all_rules()
        .filter(|rule| rule.lhs == SymbolId(1007))
        .count();

    assert_eq!(
        owned_by_1007, 1,
        "a helper took an existing rule owner's ID"
    );
    assert_eq!(
        first_before,
        vec![4],
        "only the external starts the optional"
    );
    assert_eq!(first_after, vec![4]);
}
