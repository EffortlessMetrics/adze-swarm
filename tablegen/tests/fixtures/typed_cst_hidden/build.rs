use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

fn main() {
    generate_variants();
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    let mut grammar = Grammar::new("schema_hidden_consumer".into());
    grammar.start_symbol = Some(SymbolId(10));
    for (id, name, pattern) in [(1, "word", "[a-z]+"), (2, "_sep", r"\s+")] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern: TokenPattern::Regex(pattern.into()),
                fragile: false,
            },
        );
    }
    grammar
        .rule_names
        .insert(SymbolId(10), "source_file".into());
    grammar.rule_names.insert(SymbolId(11), "item".into());
    grammar.fields.insert(FieldId(1), "value".into());
    grammar.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![
            Symbol::NonTerminal(SymbolId(11)),
            Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2)))),
        ],
        precedence: None,
        associativity: None,
        fields: vec![(FieldId(1), 0), (FieldId(1), 1)],
        production_id: ProductionId(0),
    });
    grammar.add_rule(Rule {
        lhs: SymbolId(11),
        rhs: vec![Symbol::Terminal(SymbolId(1))],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(1),
    });
    // Exercise the helper-mediated target that the old raw-RHS walk missed.
    // Preserve the previously sole wrapped target when the second target
    // is a declared external token.
    let mut mixed = grammar.clone();
    mixed.name = "external_field_consumer".into();
    mixed.tokens.shift_remove(&SymbolId(2));
    mixed.externals.push(adze_ir::ExternalToken {
        name: "indent".into(),
        symbol_id: SymbolId(2),
    });
    mixed.rules.get_mut(&SymbolId(10)).unwrap()[0].rhs[1] =
        Symbol::Optional(Box::new(Symbol::External(SymbolId(2))));
    // Exercise downstream method resolution and Rust 2024 identifier parsing.
    // Keep each optional distinct so its presence remains unambiguous.
    for (field_id, name, token_id) in [
        (2, "text", 3),
        (3, "node_id", 4),
        (4, "async", 5),
        (5, "gen", 6),
    ] {
        mixed.fields.insert(FieldId(field_id), name.into());
        mixed.externals.push(adze_ir::ExternalToken {
            name: format!("ext_{name}"),
            symbol_id: SymbolId(token_id),
        });
        let rule = &mut mixed.rules.get_mut(&SymbolId(10)).unwrap()[0];
        rule.fields.push((FieldId(field_id), rule.rhs.len()));
        rule.rhs
            .push(Symbol::Optional(Box::new(Symbol::External(SymbolId(
                token_id,
            )))));
    }
    mixed.try_normalize().unwrap();
    let mixed_parser = adze_tool::pure_rust_builder::build_parser(
        mixed,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .unwrap();
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("mixed.rs"),
        mixed_parser.parser_code,
    )
    .unwrap();

    grammar.normalize();
    let result = adze_tool::pure_rust_builder::build_parser(
        grammar,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("normalized hidden-target parser generation");
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("generated.rs"),
        result.parser_code,
    )
    .unwrap();
    let mut foreign = Grammar::new("schema_hidden_consumer".into());
    foreign.start_symbol = Some(SymbolId(10));
    foreign.tokens.insert(
        SymbolId(2),
        Token {
            name: "foreign_token".into(),
            pattern: TokenPattern::String("z".into()),
            fragile: false,
        },
    );
    foreign
        .rule_names
        .insert(SymbolId(10), "source_file".into());
    foreign.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![Symbol::Terminal(SymbolId(2))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
    });
    let generated = adze_tool::pure_rust_builder::build_parser(
        foreign,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .unwrap();
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("foreign_generated.rs"),
        generated.parser_code,
    )
    .unwrap();
}

/// A repeated binding inside a single hidden variant and a sibling with
/// no binding. The middle number has the same kind but no FIELD edge.
fn generate_variants() {
    let mut grammar = Grammar::new("schema_hidden_variants".into());
    grammar.start_symbol = Some(SymbolId(10));
    for (id, name, pattern) in [
        (1, "num", TokenPattern::Regex(r"\d+".into())),
        (2, "word", TokenPattern::Regex("[a-z]+".into())),
        (3, "comma", TokenPattern::String(",".into())),
        (4, "dash", TokenPattern::String("-".into())),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern,
                fragile: false,
            },
        );
    }
    generate_split_repeat_one(grammar.clone());
    for (id, name) in [(10, "source_file"), (11, "_Numbers"), (12, "_Word")] {
        grammar.rule_names.insert(SymbolId(id), name.into());
    }
    grammar.fields.insert(FieldId(1), "value".into());
    let t = |id| Symbol::Terminal(SymbolId(id));
    let n = |id| Symbol::NonTerminal(SymbolId(id));
    for (id, lhs, rhs, fields) in [
        (0, 10, vec![n(11)], vec![]),
        (1, 10, vec![n(12)], vec![]),
        (2, 10, vec![t(4)], vec![]),
        // Declaration order deliberately differs from source order.
        (
            3,
            11,
            vec![t(1), t(3), t(1), t(3), t(1)],
            vec![(FieldId(1), 4), (FieldId(1), 0)],
        ),
        (4, 12, vec![t(2)], vec![(FieldId(1), 0)]),
    ] {
        grammar.add_rule(Rule {
            lhs: SymbolId(lhs),
            rhs,
            fields,
            precedence: None,
            associativity: None,
            production_id: ProductionId(id),
        });
    }
    grammar.normalize();
    emit_variant_parser(grammar, "variants.rs");
}

/// The optimizer splits the required first number from the nullable tail.
fn generate_split_repeat_one(mut split: Grammar) {
    split.name = "schema_split_repeat_one".into();
    split.tokens.retain(|id, _| id.0 <= 2);
    split.tokens.get_mut(&SymbolId(1)).unwrap().pattern = TokenPattern::Regex("[0-9]".into());
    split.rule_names.insert(SymbolId(10), "source_file".into());
    split.rule_names.insert(SymbolId(11), "Payload".into());
    split.fields.insert(FieldId(1), "value".into());
    for (id, lhs, symbol, fields) in [
        (0, 10, Symbol::NonTerminal(SymbolId(11)), vec![]),
        (
            1,
            11,
            Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1)))),
            vec![(FieldId(1), 0)],
        ),
        (2, 11, Symbol::Terminal(SymbolId(2)), vec![(FieldId(1), 0)]),
    ] {
        split.add_rule(Rule {
            lhs: SymbolId(lhs),
            rhs: vec![symbol],
            fields,
            precedence: None,
            associativity: None,
            production_id: ProductionId(id),
        });
    }
    split.normalize();
    adze_ir::GrammarOptimizer::new().optimize(&mut split);
    emit_variant_parser(split, "split.rs");
}

fn emit_variant_parser(grammar: Grammar, output: &str) {
    let generated = adze_tool::pure_rust_builder::build_parser(
        grammar,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .unwrap();
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join(output),
        generated.parser_code,
    )
    .unwrap();
}
