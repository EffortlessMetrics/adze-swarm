//! Both rule constructors resolve references against the final declarations.
use adze_ir::{Associativity, Symbol, builder::GrammarBuilder};

#[test]
fn shadowed_scanner_preserves_rule_identity_and_scanner_order() {
    for early in [true, false] {
        let mut b = GrammarBuilder::new("binding").external("before");
        if early {
            b = b.external("x");
        }
        b = b
            .rule("root", vec!["x", "after"])
            .rule("x", vec!["n"])
            .token("n", "1");
        if !early {
            b = b.external("x");
        }
        let g = b.external("after").start("root").try_build().unwrap();
        let root = g.start_symbol().unwrap();
        let rule = g.find_symbol_by_name("x").unwrap();
        assert_eq!(rule.0, if early { 2 } else { 3 });
        assert_eq!(
            g.rules[&root][0].rhs,
            [
                Symbol::NonTerminal(rule),
                Symbol::External(g.externals[2].symbol_id)
            ]
        );
        assert_eq!(
            g.externals
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["before", "x", "after"]
        );
        assert_eq!(g.externals[1].symbol_id.0, 6);
        assert!(!g.rules.contains_key(&g.externals[1].symbol_id));
        let private = &g.rule_names[&g.externals[1].symbol_id];
        assert!(private.starts_with('_'));
        let registry = g.try_build_registry().unwrap();
        let metadata = |name| {
            registry
                .get_metadata(registry.get_id(name).unwrap())
                .unwrap()
        };
        assert!(!metadata("x").terminal);
        assert!(metadata(private).terminal && !metadata(private).visible);
    }
}

#[test]
fn unrelated_rule_label_does_not_replace_a_scanner_declaration() {
    for label in ["root", "_unused"] {
        let mut grammar = GrammarBuilder::new("label")
            .external("scan")
            .rule("root", vec!["scan"])
            .start("root")
            .try_build()
            .unwrap();
        let scan = grammar.externals[0].symbol_id;
        grammar.rule_names.insert(scan, label.into());
        let registry = grammar.try_build_registry().unwrap();
        let metadata = |name| {
            registry
                .get_metadata(registry.get_id(name).unwrap())
                .unwrap()
        };
        assert!(!metadata("root").terminal);
        assert!(metadata("scan").terminal && metadata("scan").visible);
        assert!(registry.get_id("_unused").is_none());
    }
}

#[test]
fn a_private_scanner_kind_cannot_steal_a_user_name() {
    let g = GrammarBuilder::new("collision")
        .external("item")
        .extra("item")
        .rule("root", vec!["item"])
        .rule("item", vec!["_adze_external_4"])
        .token("_adze_external_4", "x")
        .start("root")
        .try_build()
        .unwrap();
    let scanner = g.externals[0].symbol_id;
    assert_eq!(scanner.0, 4);
    assert_eq!(g.extras, [scanner]);
    assert_ne!(g.rule_names[&scanner], "_adze_external_4");
    assert_eq!(g.find_symbol_by_name("_adze_external_4").unwrap().0, 3);
}

#[test]
fn a_shadowed_scanner_must_fit_after_the_last_user_id() {
    let mut builder = GrammarBuilder::new("capacity")
        .rule("root", vec![])
        .external("root");
    for n in 1..u16::MAX {
        builder = builder.token(&format!("n{n}"), "n");
    }
    assert!(matches!(
        builder.try_build(),
        Err(adze_ir::GrammarError::SymbolSpaceExhausted)
    ));
}

#[test]
fn test_builder_symbols_ignore_declaration_order_and_preserve_external_kind() {
    for early in [true, false] {
        let declare = |b: GrammarBuilder| b.token("word", "[a-z]+").external("indent");
        let mut builder = GrammarBuilder::new("deferred");
        if early {
            builder = declare(builder);
        }
        builder = builder
            .rule("root", vec!["word", "indent", "Tail"])
            .rule_with_precedence(
                "root",
                vec!["indent", "word", "Tail"],
                2,
                Associativity::Left,
            )
            .rule("Tail", vec![]);
        if !early {
            builder = declare(builder);
        }
        let grammar = builder.start("root").build();
        let word = Symbol::Terminal(*grammar.tokens.keys().next().unwrap());
        let indent = Symbol::External(grammar.externals[0].symbol_id);
        let tail = Symbol::NonTerminal(grammar.find_symbol_by_name("Tail").unwrap());
        let root = grammar.start_symbol().unwrap();
        let rules = &grammar.rules[&root];
        assert_eq!(rules[0].rhs, [word.clone(), indent.clone(), tail.clone()]);
        assert_eq!(rules[1].rhs, [indent, word, tail]);
    }
}

#[test]
fn test_token_single_slash_is_a_literal_delimited_patterns_stay_regexes() {
    use adze_ir::TokenPattern;

    let g = GrammarBuilder::new("punctuation")
        .token("DIV", "/")
        .token("integer", "/[0-9]+/")
        .rule("ratio", vec!["integer", "DIV", "integer"])
        .build();
    let mut tokens = g.tokens.values();
    assert_eq!(
        tokens.next().unwrap().pattern,
        TokenPattern::String("/".into())
    );
    assert_eq!(
        tokens.next().unwrap().pattern,
        TokenPattern::Regex("[0-9]+".into())
    );
}

#[test]
fn test_explicit_rule_and_external_each_take_priority_over_token_placeholders() {
    for early in [true, false] {
        let placeholders = |b: GrammarBuilder| b.token("A", "a").token("indent", " ");
        let mut builder = GrammarBuilder::new("placeholders");
        if early {
            builder = placeholders(builder);
        }
        builder = builder
            .rule("root", vec!["A", "indent"])
            .rule("A", vec!["word"])
            .token("word", "[a-z]+")
            .external("indent");
        if !early {
            builder = placeholders(builder);
        }
        let grammar = builder.start("root").try_build().unwrap();
        let root = grammar.start_symbol().unwrap();
        let lhs = grammar.find_symbol_by_name("A").unwrap();
        let external = grammar.externals[0].symbol_id;
        assert_eq!(
            grammar.rules[&root][0].rhs,
            [Symbol::NonTerminal(lhs), Symbol::External(external)]
        );
        assert!(grammar.rules.contains_key(&lhs));
        assert!(grammar.tokens.contains_key(&external));
    }
}

#[test]
fn named_operators_are_literals_but_explicit_regexes_stay_regexes() {
    use adze_ir::TokenPattern;
    for op in ["+", "(", ".", "^", "||", "++", "//", "[", "]", "?", "\\"] {
        let grammar = GrammarBuilder::new("operators")
            .token("plain", op)
            .immediate_token("immediate", op)
            .fragile_token("fragile", op)
            .rule("root", vec!["plain", "immediate", "fragile"])
            .start("root")
            .build();
        assert_eq!(grammar.tokens.len(), 3);
        for token in grammar.tokens.values() {
            assert_eq!(
                token.pattern,
                TokenPattern::String(op.into()),
                "{}",
                token.name
            );
        }
    }
    for (pattern, expected) in [
        (r"\+", r"\+"),
        ("/./", "."),
        ("/+/", "+"),
        ("a*", "a*"),
        ("[+]", "[+]"),
        ("[a-z]+", "[a-z]+"),
        ("[Z-A]", "[Z-A]"),
    ] {
        let grammar = GrammarBuilder::new("regex")
            .token("value", pattern)
            .rule("root", vec!["value"])
            .start("root")
            .build();
        assert_eq!(
            grammar.tokens.values().next().unwrap().pattern,
            TokenPattern::Regex(expected.into())
        );
    }
}
