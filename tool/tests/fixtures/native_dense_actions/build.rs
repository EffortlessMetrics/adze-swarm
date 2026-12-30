use adze_ir::{
    AliasSequence, FieldId, Grammar, ProductionId, Rule, RuleId, Symbol, SymbolId, Token,
    TokenPattern,
};
use adze_tool::{BuildOptions, build_parser};

fn fixture(name: &str, reverse: bool) -> Grammar {
    let mut grammar = Grammar::new(name.into());
    for (id, alias, text) in [
        (31, "letter_x", "x"),
        (11, "letter_y", "y"),
        (7, "bang", "!"),
        (19, "space", " "),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: alias.into(),
                pattern: TokenPattern::String(text.into()),
                fragile: false,
            },
        );
    }
    grammar.extras.push(SymbolId(19));
    grammar.fields.insert(FieldId(6), "head".into());
    grammar.fields.insert(FieldId(8), "value".into());
    for (id, name) in [(70, "source_file"), (17, "atom"), (42, "pair")] {
        grammar.rule_names.insert(SymbolId(id), name.into());
    }
    grammar.set_start_symbol(SymbolId(70));
    let mut owners = [17, 42];
    if reverse {
        owners.reverse();
    }
    for child in owners {
        grammar.add_rule(Rule {
            lhs: SymbolId(70),
            rhs: vec![Symbol::NonTerminal(SymbolId(child))],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(8), 0)],
            production_id: ProductionId(9),
        });
    }
    // A single metadata slot is valid for these differently shaped rules.
    // It has identical fields and no alias row.
    for child in owners {
        grammar.add_rule(Rule {
            lhs: SymbolId(child),
            rhs: if child == 17 {
                vec![Symbol::Terminal(SymbolId(31))]
            } else {
                vec![
                    Symbol::Terminal(SymbolId(11)),
                    Symbol::Terminal(SymbolId(7)),
                ]
            },
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(6), 0)],
            production_id: ProductionId(5),
        });
    }
    grammar.alias_sequences.insert(
        ProductionId(9),
        AliasSequence {
            aliases: vec![Some("source_file".into())],
        },
    );
    grammar.max_alias_sequence_length = 1;
    grammar.refresh_production_ids().unwrap();
    let before = grammar.production_ids.clone();
    grammar.validate().unwrap();
    grammar.try_normalize().unwrap();
    assert_eq!(grammar.production_ids, before);
    let copy: Grammar = serde_json::from_slice(&serde_json::to_vec(&grammar).unwrap()).unwrap();
    copy.validate().unwrap();
    for (i, rule) in copy.all_rules().enumerate() {
        assert_eq!(copy.production_ids[&RuleId(i as u16)], rule.production_id);
    }
    copy
}
// #981: the field and alias refer to the authored second child. The
// aliased spelling "c" also names a real, distinct symbol, so we can
// detect either loss of the alias or loss of the token's identity.
fn sequence_origin(name: &str, bind_pair: bool) -> Grammar {
    let mut grammar = Grammar::new(name.into());
    for (id, name, text) in [
        (2, "a", "a"),
        (3, "b", "b"),
        (4, "tail", "c"),
        (17, "c", "x"),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                // The bound prefix uses named targets for checked queries.
                pattern: if bind_pair && matches!(id, 2 | 3) {
                    TokenPattern::Regex(text.into())
                } else {
                    TokenPattern::String(text.into())
                },
                fragile: false,
            },
        );
    }
    grammar
        .rule_names
        .insert(SymbolId(70), "source_file".into());
    grammar.set_start_symbol(SymbolId(70));
    grammar.fields.insert(FieldId(6), "chosen".into());
    let mut fields = vec![(FieldId(6), 1)];
    if bind_pair {
        grammar.fields.insert(FieldId(5), "pair".into());
        fields.insert(0, (FieldId(5), 0));
    }
    let production = ProductionId(7);
    grammar.add_rule(Rule {
        lhs: SymbolId(70),
        rhs: vec![
            Symbol::Sequence(vec![
                Symbol::Terminal(SymbolId(2)),
                Symbol::Terminal(SymbolId(3)),
            ]),
            Symbol::Terminal(SymbolId(4)),
        ],
        precedence: None,
        associativity: None,
        fields,
        production_id: production,
    });
    grammar.alias_sequences.insert(
        production,
        AliasSequence {
            aliases: vec![None, Some("c".into())],
        },
    );
    grammar.max_alias_sequence_length = 2;
    grammar.refresh_production_ids().unwrap();
    grammar.try_normalize().unwrap();
    let normalized: Grammar =
        serde_json::from_slice(&serde_json::to_vec(&grammar).unwrap()).unwrap();
    normalized.validate().unwrap();
    assert_eq!(normalized.production_ids.len(), 1);
    assert_eq!(
        normalized.production_id_for_rule(RuleId(0)),
        Some(production)
    );
    let expected: &[_] = if bind_pair {
        &[(FieldId(5), 0), (FieldId(5), 1), (FieldId(6), 2)]
    } else {
        &[(FieldId(6), 2)]
    };
    assert_eq!(normalized.rules[&SymbolId(70)][0].fields, expected);
    assert_eq!(normalized.max_alias_sequence_length, 3);
    assert_eq!(
        normalized.alias_sequences[&production].aliases,
        [None, None, Some("c".into())]
    );
    let mut repeated = normalized.clone();
    repeated.try_normalize().unwrap();
    assert_eq!(normalized, repeated);
    normalized
}

fn unrelated_list(name: &str, x: u16, z: u16, item: u16) -> Grammar {
    use Symbol::{NonTerminal as N, Terminal as T};
    let mut grammar = Grammar::new(name.into());
    let (x, y, z, item) = (SymbolId(x), SymbolId(2), SymbolId(z), SymbolId(item));
    for (id, spelling) in [(x, "x"), (y, "y"), (z, "z")] {
        grammar.tokens.insert(
            id,
            Token {
                name: spelling.into(),
                pattern: TokenPattern::String(spelling.into()),
                fragile: false,
            },
        );
    }
    let (root, prefix, list, element) = (SymbolId(10), SymbolId(11), SymbolId(12), SymbolId(13));
    for (id, rule) in [
        (root, "root"),
        (prefix, "prefix"),
        (list, "item_vec_contents"),
        (element, "item"),
    ] {
        grammar.rule_names.insert(id, rule.into());
    }
    grammar.set_start_symbol(root);
    for (slot, (lhs, rhs)) in [
        (root, vec![T(y), T(x)]),
        (root, vec![N(prefix), T(x), T(z)]),
        (root, vec![N(list)]),
        (prefix, vec![T(y)]),
        (list, vec![N(element)]),
        (list, vec![N(list), N(element)]),
        (element, vec![T(item)]),
    ]
    .into_iter()
    .enumerate()
    {
        grammar.add_rule(Rule {
            lhs,
            rhs,
            production_id: ProductionId(slot as u16),
            precedence: None,
            associativity: None,
            fields: vec![],
        });
    }
    grammar
}

#[derive(Clone, Copy)]
enum SuffixLayout {
    Distinct,
    Ranked,
    Nested,
    Named,
    Outer,
    Token,
    Immediate,
}

fn wrappers_with_distinct_suffixes(name: &str, layout: SuffixLayout) -> Grammar {
    use adze_tool::grammar_js::{GrammarJs, GrammarJsConverter, Rule};

    let mut source = GrammarJs::new(name.into());
    let literal = |value: &str| Rule::String {
        value: value.into(),
    };
    let symbol = |name: &str| Rule::Symbol { name: name.into() };
    let arm = |wrapper: &str, suffix: &str| Rule::Seq {
        members: vec![
            Rule::Field {
                name: "v".into(),
                content: Box::new(symbol(wrapper)),
            },
            literal(":"),
            literal(suffix),
        ],
    };
    let lexical = |child| match layout {
        SuffixLayout::Token => Rule::Token {
            content: Box::new(child),
        },
        SuffixLayout::Immediate => Rule::ImmediateToken {
            content: Box::new(child),
        },
        _ => child,
    };
    let combined = matches!(layout, SuffixLayout::Token | SuffixLayout::Immediate);
    let prefix = if combined {
        lexical(Rule::Seq {
            members: vec![literal("x"), literal("y")],
        })
    } else {
        literal("x")
    };
    let other = Rule::Seq {
        members: vec![prefix, literal(":"), literal("b")],
    };
    let first = arm("A", "a");
    let second = arm("B", "a");
    let (members, helper) = match layout {
        SuffixLayout::Distinct => (vec![first, arm("B", "b")], None),
        SuffixLayout::Token | SuffixLayout::Immediate => (vec![first, second, other], None),
        SuffixLayout::Ranked => (
            vec![
                Rule::Prec {
                    value: 1,
                    content: Box::new(first),
                },
                Rule::Prec {
                    value: 2,
                    content: Box::new(second),
                },
                other,
            ],
            None,
        ),
        SuffixLayout::Nested => (
            vec![
                first,
                second,
                Rule::Seq {
                    members: vec![
                        Rule::Seq {
                            members: vec![literal("x"), literal(":")],
                        },
                        literal("b"),
                    ],
                },
            ],
            None,
        ),
        SuffixLayout::Named => (vec![first, second, symbol("other")], Some(("other", other))),
        SuffixLayout::Outer => (
            vec![symbol("pair"), other],
            Some((
                "pair",
                Rule::Choice {
                    members: vec![first, second],
                },
            )),
        ),
    };
    source
        .rules
        .insert("source_file".into(), Rule::Choice { members });
    if let Some((helper, rule)) = helper {
        source.rules.insert(helper.into(), rule);
    }
    for wrapper in ["A", "B"] {
        let spelling = if combined { "xy" } else { "x" };
        source
            .wrapper_token_relations
            .insert(wrapper.into(), spelling.into());
        source
            .rules
            .insert(wrapper.into(), lexical(literal(spelling)));
    }
    GrammarJsConverter::new(source).convert().unwrap()
}

fn ranked_units(name: &str, ranks: [Option<i32>; 3], nested: bool) -> Grammar {
    use adze_tool::grammar_js::{GrammarJs, GrammarJsConverter, Rule};

    let mut source = GrammarJs::new(name.into());
    let literal = || Rule::String { value: "x".into() };
    let mut members = Vec::new();
    for (wrapper, rank) in ["", "A", "B"].into_iter().zip(ranks) {
        let (field, child) = if wrapper.is_empty() {
            if rank.is_none() {
                continue;
            }
            ("other", literal())
        } else {
            source
                .wrapper_token_relations
                .insert(wrapper.into(), "x".into());
            source.rules.insert(wrapper.into(), literal());
            (
                "v",
                Rule::Symbol {
                    name: wrapper.into(),
                },
            )
        };
        let arm = Rule::Field {
            name: field.into(),
            content: Box::new(child),
        };
        members.push(match rank {
            Some(value) if nested => Rule::Prec {
                value,
                content: Box::new(Rule::Seq { members: vec![arm] }),
            },
            Some(value) => Rule::Prec {
                value,
                content: Box::new(arm),
            },
            None => arm,
        });
    }
    let mut body = Rule::Choice { members };
    if nested {
        body = Rule::Seq {
            members: vec![
                Rule::String { value: "[".into() },
                body,
                Rule::String { value: "]".into() },
            ],
        };
    }
    source.rules.shift_insert(0, "source_file".into(), body);
    // Use the same start identity as an import. The nested choice allocates
    // an auxiliary rule before the first source production is inserted.
    adze_tool::grammar_js::infer_imported_compiler_identity(&mut source);
    GrammarJsConverter::new(source).convert().unwrap()
}

fn competing_units(name: &str, sequence: bool, helper: bool) -> Grammar {
    use adze_tool::grammar_js::{
        GrammarJs, GrammarJsConverter, Rule, infer_imported_compiler_identity,
    };

    let mut source = GrammarJs::new(name.into());
    let literal = || Rule::String { value: "x".into() };
    let symbol = |name: &str| Rule::Symbol { name: name.into() };
    let field = |name: &str, child| Rule::Field {
        name: name.into(),
        content: Box::new(child),
    };
    let mut members = vec![
        Rule::Prec {
            value: 1,
            content: Box::new(field("low", literal())),
        },
        Rule::Prec {
            value: 2,
            content: Box::new(field("high", literal())),
        },
    ];
    let pair = ["A", "B"].map(|name| {
        let arm = field("v", symbol(name));
        if sequence {
            Rule::Seq { members: vec![arm] }
        } else {
            arm
        }
    });
    if helper {
        members.push(symbol("pair"));
        source.rules.insert(
            "pair".into(),
            Rule::Choice {
                members: pair.into(),
            },
        );
    } else {
        members.extend(pair);
    }
    source
        .rules
        .shift_insert(0, "source_file".into(), Rule::Choice { members });
    for name in ["A", "B"] {
        source
            .wrapper_token_relations
            .insert(name.into(), "x".into());
        source.rules.insert(name.into(), literal());
    }
    infer_imported_compiler_identity(&mut source);
    GrammarJsConverter::new(source).convert().unwrap()
}

fn hidden_supertypes() {
    #[derive(Clone, Copy)]
    enum Shape {
        Wrapped,
        Siblings,
        Hoisted,
        Two,
        Maybe,
        NonEmpty,
    }
    use Shape::*;
    for (name, compress_tables, conflicts, shape) in [
        ("dense_super", false, 0, Wrapped),
        ("paired_super", true, 0, Wrapped),
        ("dense_super_glr", false, 1, Wrapped),
        ("paired_super_glr", true, 1, Wrapped),
        ("dense_siblings", false, 0, Siblings),
        ("paired_siblings", true, 1, Siblings),
        ("dense_hoisted", false, 0, Hoisted),
        ("paired_hoisted", true, 1, Hoisted),
        ("dense_super_many", false, 0, Two),
        ("paired_super_many", true, 2, Two),
        ("dense_super_optional", false, 0, Maybe),
        ("paired_super_optional", true, 1, Maybe),
        ("dense_super_plus", false, 0, NonEmpty),
        ("paired_super_plus", true, 3, NonEmpty),
    ] {
        let rhs = match shape {
            Wrapped | Siblings => vec!["_wrapped", "bang"],
            Hoisted => vec!["_wrapped"],
            Two => vec!["_wrapped", "bang", "_value"],
            Maybe | NonEmpty => vec!["_value", "bang"],
        };
        let entry = if matches!(shape, Siblings) {
            "entry"
        } else {
            "source_file"
        };
        let mut builder = adze_ir::builder::GrammarBuilder::new(name)
            .token("digits", "/[0-9]+/")
            .token("letters", "/[a-z]+/")
            .token("bang", "!")
            .rule(entry, rhs);
        if matches!(shape, Wrapped | Siblings | Two) {
            builder = builder.rule("_wrapped", vec!["_value"]);
        } else if matches!(shape, Hoisted) {
            builder = builder.rule("_wrapped", vec!["_value", "bang"]);
        }
        builder = builder
            .rule("_value", vec!["number"])
            .rule("_value", vec!["name"])
            .rule("number", vec!["digits"])
            .rule("name", vec!["letters"])
            .supertype("_value")
            .start(entry);
        if matches!(shape, Siblings) {
            builder = builder
                .rule(entry, vec!["bang", "_also_number", "bang"])
                .rule(entry, vec!["bang", "_also_name", "bang"])
                .rule("_also_number", vec!["number"])
                .rule("_also_name", vec!["name"])
                .rule("source_file", vec![entry])
                .start("source_file");
        }
        if conflicts > 0 {
            // A real reduce/reduce conflict keeps the streaming route active.
            builder = builder.rule("number", vec!["digits"]);
        }
        let mut grammar = builder.build();
        grammar.fields.insert(FieldId(1), "part".into());
        if matches!(shape, Siblings) {
            let root = grammar.start_symbol().unwrap();
            grammar.fields.insert(FieldId(2), "item".into());
            grammar.rules.get_mut(&root).unwrap()[0]
                .fields
                .push((FieldId(2), 0));
        }
        let root = grammar.find_symbol_by_name(entry).unwrap();
        assert_eq!(root, SymbolId(4));
        let field_owner = if matches!(shape, Hoisted) {
            SymbolId(5)
        } else {
            root
        };
        let owner = &mut grammar.rules.get_mut(&field_owner).unwrap()[0];
        owner.fields.push((FieldId(1), 0));
        match shape {
            Wrapped | Siblings | Hoisted => {}
            Two => owner.fields.push((FieldId(1), 2)),
            Maybe | NonEmpty => {
                let value = Box::new(owner.rhs[0].clone());
                owner.rhs[0] = match shape {
                    Maybe => Symbol::Optional(value),
                    _ => Symbol::RepeatOne(value),
                };
                grammar.try_normalize().unwrap();
            }
        }
        let built = build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        assert_eq!(built.build_stats.conflict_cells, conflicts, "{name}");
        let types: Vec<serde_json::Value> = serde_json::from_str(&built.node_types_json).unwrap();
        let row = |kind: &str| {
            let mut nodes = types.iter().filter(|r| r["type"] == kind);
            let result = nodes.next().unwrap();
            assert!(nodes.next().is_none());
            result
        };
        assert!(!types.iter().any(|r| r["type"] == "_wrapped"));
        assert_eq!(
            row("_value"),
            &serde_json::json!({
                "type":"_value", "named":true, "subtypes":[
                    {"type":"name","named":true},{"type":"number","named":true}
                ]
            })
        );
        let many = matches!(shape, Two | NonEmpty);
        let required = !matches!(shape, Maybe | Siblings);
        assert_eq!(
            row(entry)["fields"],
            serde_json::json!({
                "part":{"multiple":many, "required":required, "types":[{"type":"_value","named":true}]}
            })
        );
    }
}

// An uppercase external is recorded only in grammar.externals. A field
// which reaches that declaration through a supertype still needs a wrapper.
fn external_supertype() {
    let mut grammar = adze_ir::builder::GrammarBuilder::new("scanner_super")
        .token("digits", "/[0-9]+/")
        .external("INDENT")
        .token("bang", "!")
        .rule("source_file", vec!["_wrapped", "bang"])
        .rule("_wrapped", vec!["_value"])
        .rule("_value", vec!["number"])
        .rule("_value", vec!["INDENT"])
        .rule("number", vec!["digits"])
        .supertype("_value")
        .start("source_file")
        .build();
    assert!(
        !grammar
            .rule_names
            .contains_key(&grammar.externals[0].symbol_id)
    );
    grammar.fields.insert(FieldId(1), "part".into());
    let root = grammar.start_symbol().unwrap();
    grammar.rules.get_mut(&root).unwrap()[0]
        .fields
        .push((FieldId(1), 0));
    build_parser(grammar, BuildOptions::default()).unwrap();
}

fn compound_supertypes() {
    for (name, conflict, nested, literal) in [
        ("dense_compound", false, false, false),
        ("paired_compound", true, false, false),
        ("dense_nested", false, true, false),
        ("paired_nested", true, true, false),
        ("dense_anonymous", false, true, true),
        ("paired_anonymous", true, true, true),
        ("dense_optional_pair", false, true, false),
        ("paired_optional_pair", true, true, false),
    ] {
        let mut builder = adze_ir::builder::GrammarBuilder::new(name)
            .token("digits", if literal { "1" } else { "/[0-9]+/" })
            .token("letters", if literal { "a" } else { "/[a-z]+/" })
            .token("bang", "!")
            .rule("source_file", vec!["_value", "bang"])
            .rule("source_file", vec!["bang"]);
        builder = if literal {
            builder
                .rule("_value", vec!["_inner"])
                .rule("_inner", vec!["digits", "letters"])
        } else if nested {
            builder
                .rule("_value", vec!["_inner"])
                .rule("_inner", vec!["number", "name"])
        } else {
            builder.rule("_value", vec!["number", "name"])
        };
        if !literal {
            builder = builder
                .rule("number", vec!["digits"])
                .rule("name", vec!["letters"]);
        }
        builder = builder.supertype("_value").start("source_file");
        if conflict {
            builder = if literal {
                builder.rule("_inner", vec!["digits", "letters"])
            } else {
                builder.rule("number", vec!["digits"])
            };
        }
        let mut grammar = builder.build();
        grammar.fields.insert(FieldId(1), "part".into());
        grammar.fields.insert(FieldId(2), "tail".into());
        let root = grammar.start_symbol().unwrap();
        let owners = grammar.rules.get_mut(&root).unwrap();
        owners[0].fields.extend([(FieldId(1), 0), (FieldId(2), 1)]);
        owners[1].fields.push((FieldId(2), 0));
        if name.ends_with("_optional_pair") {
            let inner = grammar.find_symbol_by_name("_inner").unwrap();
            let slot = &mut grammar.rules.get_mut(&inner).unwrap()[0].rhs[1];
            *slot = Symbol::Optional(Box::new(slot.clone()));
            grammar.try_normalize().unwrap();
        }
        let generated = build_parser(
            grammar,
            BuildOptions {
                compress_tables: conflict,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        // The optional suffix permits both a name and the terminator
        // after the deliberately duplicated number reduction.
        let expected = if name == "paired_optional_pair" {
            2
        } else {
            usize::from(conflict)
        };
        assert_eq!(generated.build_stats.conflict_cells, expected, "{name}");
        assert!(!generated.parser_code.contains("fn part_number"));
        assert!(!generated.parser_code.contains("fn part_name"));
    }
}

fn tagged_overlap() {
    for (name, kind) in [("overlap", "_value"), ("wrapped_overlap", "_wrapped")] {
        let mut builder = adze_ir::builder::GrammarBuilder::new(name)
            .token("digits", "/[0-9]+/")
            .token("letters", "/[a-z]+/")
            .token("bang", "!")
            .rule("source_file", vec!["number", "bang"])
            .rule("source_file", vec![kind, "bang"])
            .rule("_value", vec!["number"])
            .rule("_value", vec!["name"])
            .rule("number", vec!["digits"])
            .rule("name", vec!["letters"])
            .supertype("_value")
            .start("source_file");
        if kind == "_wrapped" {
            builder = builder.rule("_wrapped", vec!["_value"]);
        }
        let mut g = builder.build();
        g.fields.insert(adze_ir::FieldId(1), "part".into());
        g.fields.insert(adze_ir::FieldId(2), "special".into());
        let root = g.start_symbol().unwrap();
        g.rules.get_mut(&root).unwrap()[0]
            .fields
            .push((adze_ir::FieldId(2), 0));
        g.rules.get_mut(&root).unwrap()[1]
            .fields
            .push((adze_ir::FieldId(1), 0));
        let result = build_parser(
            g,
            BuildOptions {
                compress_tables: false,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        assert_eq!(result.build_stats.conflict_cells, 1);
    }
    for (name, conflict, carrier) in [
        ("dense_optional_direct", false, Carrier::Optional),
        ("paired_optional_direct", true, Carrier::Optional),
        ("dense_plus_direct", false, Carrier::Plus),
        ("paired_plus_direct", true, Carrier::Plus),
        ("dense_star_direct", false, Carrier::Star),
        ("paired_star_direct", true, Carrier::Star),
        ("dense_choice_direct", false, Carrier::Choice),
        ("paired_choice_direct", true, Carrier::Choice),
        ("dense_sequence_direct", false, Carrier::Sequence),
        ("paired_sequence_direct", true, Carrier::Sequence),
    ] {
        let generated = build_parser(
            normalized_direct(name, conflict, carrier),
            BuildOptions {
                compress_tables: conflict,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        assert_eq!(generated.build_stats.conflict_cells, usize::from(conflict));
    }
}

#[derive(Copy, Clone)]
enum Carrier {
    Optional,
    Plus,
    Star,
    Choice,
    Sequence,
}
fn normalized_direct(label: &str, conflict: bool, carrier: Carrier) -> adze_ir::Grammar {
    let mut builder = adze_ir::builder::GrammarBuilder::new(label)
        .token("digits", "/[0-9]+/")
        .token("letters", "/[a-z]+/")
        .token("bang", "!")
        .token("open", "(")
        .rule("source_file", vec!["open", "_value", "bang"])
        .rule("source_file", vec!["bang"])
        .rule("_value", vec!["number"])
        .rule("_value", vec!["name"])
        .rule("number", vec!["digits"])
        .rule("name", vec!["letters"])
        .supertype("_value")
        .start("source_file");
    if matches!(carrier, Carrier::Choice | Carrier::Sequence) {
        builder = builder
            .token("more", "?")
            .rule("extra_suffix", vec!["more"]);
    }
    if conflict {
        builder = builder.rule("number", vec!["digits"]);
    }
    let mut g = builder.build();
    g.fields.insert(adze_ir::FieldId(1), "part".into());
    g.fields.insert(adze_ir::FieldId(2), "tail".into());
    let root = g.start_symbol().unwrap();
    let rules = g.rules.get_mut(&root).unwrap();
    rules[0]
        .fields
        .extend([(adze_ir::FieldId(1), 1), (adze_ir::FieldId(2), 2)]);
    rules[1].fields.push((adze_ir::FieldId(2), 0));
    let value = g.find_symbol_by_name("_value").unwrap();
    let extra = g.find_symbol_by_name("extra_suffix");
    let slot = &mut g.rules.get_mut(&value).unwrap()[1].rhs[0];
    use adze_ir::Symbol;
    *slot = match carrier {
        Carrier::Optional => Symbol::Optional(Box::new(slot.clone())),
        Carrier::Plus => Symbol::RepeatOne(Box::new(slot.clone())),
        Carrier::Star => Symbol::Repeat(Box::new(slot.clone())),
        Carrier::Choice => Symbol::Choice(vec![slot.clone(), Symbol::NonTerminal(extra.unwrap())]),
        Carrier::Sequence => {
            Symbol::Sequence(vec![slot.clone(), Symbol::NonTerminal(extra.unwrap())])
        }
    };
    g.try_normalize().unwrap();
    g
}

fn main() {
    hidden_supertypes();
    external_supertype();
    compound_supertypes();
    tagged_overlap();
    enum RankSite {
        Whole,
        Nested,
        Wrapper,
    }
    for (name, compress_tables, site) in [
        ("dense_whole", false, RankSite::Whole),
        ("paired_whole", true, RankSite::Whole),
        ("dense_outer", false, RankSite::Nested),
        ("paired_outer", true, RankSite::Nested),
        ("dense_related", false, RankSite::Wrapper),
        ("paired_related", true, RankSite::Wrapper),
    ] {
        use adze_tool::grammar_js::{
            GrammarJs, GrammarJsConverter, Rule, infer_imported_compiler_identity,
        };
        let mut source = GrammarJs::new(name.into());
        let literal = |text: &str| Rule::String { value: text.into() };
        let symbol = |name: &str| Rule::Symbol { name: name.into() };
        let field = |name: &str, child| Rule::Field {
            name: name.into(),
            content: Box::new(child),
        };
        let suffix = if matches!(site, RankSite::Nested) {
            Rule::Prec {
                value: 2,
                content: Box::new(literal("x")),
            }
        } else {
            literal("x")
        };
        let first = if matches!(site, RankSite::Wrapper) {
            source
                .wrapper_token_relations
                .insert("low".into(), "x".into());
            source.rules.insert(
                "low".into(),
                Rule::Prec {
                    value: 1,
                    content: Box::new(suffix),
                },
            );
            Rule::Seq {
                members: vec![literal("!"), symbol("low")],
            }
        } else {
            Rule::Prec {
                value: 1,
                content: Box::new(Rule::Seq {
                    members: vec![literal("!"), suffix],
                }),
            }
        };
        source.rules.shift_insert(
            0,
            "source_file".into(),
            Rule::Choice {
                members: vec![
                    first,
                    Rule::Prec {
                        value: 2,
                        content: Box::new(field("high", literal("x"))),
                    },
                    symbol("pair"),
                ],
            },
        );
        source.rules.insert(
            "pair".into(),
            field(
                "v",
                Rule::Choice {
                    members: vec![symbol("A"), symbol("B")],
                },
            ),
        );
        for name in ["A", "B"] {
            source
                .wrapper_token_relations
                .insert(name.into(), "x".into());
            source.rules.insert(name.into(), literal("x"));
        }
        infer_imported_compiler_identity(&mut source);
        build_parser(
            GrammarJsConverter::new(source).convert().unwrap(),
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables, sequence, helper) in [
        ("dense_overloaded", false, true, false),
        ("paired_overloaded", true, true, false),
        ("dense_indirect", false, true, true),
        ("paired_indirect", true, true, true),
        ("dense_direct", false, false, false),
        ("paired_direct", true, false, false),
        ("dense_direct_helper", false, false, true),
        ("paired_direct_helper", true, false, true),
    ] {
        build_parser(
            competing_units(name, sequence, helper),
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables, ranks, nested) in [
        ("dense_unit", false, [Some(1), Some(2), Some(3)], false),
        ("paired_unit", true, [Some(1), Some(2), Some(3)], false),
        ("dense_only", false, [None, Some(2), Some(3)], false),
        ("paired_only", true, [None, Some(2), Some(3)], false),
        // An unranked rule can inherit the terminal's sole level.
        // Use an explicit lower level for the competing field.
        ("dense_stronger", false, [Some(4), Some(2), Some(2)], false),
        ("paired_stronger", true, [Some(4), Some(2), Some(2)], false),
        (
            "dense_nested_unit",
            false,
            [Some(1), Some(2), Some(3)],
            true,
        ),
        (
            "paired_nested_unit",
            true,
            [Some(1), Some(2), Some(3)],
            true,
        ),
    ] {
        build_parser(
            ranked_units(name, ranks, nested),
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables, layout) in [
        ("dense_suffix", false, SuffixLayout::Distinct),
        ("paired_suffix", true, SuffixLayout::Distinct),
        ("dense_ranked", false, SuffixLayout::Ranked),
        ("paired_ranked", true, SuffixLayout::Ranked),
        ("dense_nested_suffix", false, SuffixLayout::Nested),
        ("paired_nested_suffix", true, SuffixLayout::Nested),
        ("dense_named_suffix", false, SuffixLayout::Named),
        ("paired_named_suffix", true, SuffixLayout::Named),
        ("dense_outer_suffix", false, SuffixLayout::Outer),
        ("paired_outer_suffix", true, SuffixLayout::Outer),
        ("dense_token_suffix", false, SuffixLayout::Token),
        ("paired_token_suffix", true, SuffixLayout::Token),
        ("dense_immediate_suffix", false, SuffixLayout::Immediate),
        ("paired_immediate_suffix", true, SuffixLayout::Immediate),
    ] {
        build_parser(
            wrappers_with_distinct_suffixes(name, layout),
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    // The same lookahead starts the optional list and the required tail.
    // Dropping even just the empty-list reduction would lose the one-token input.
    for (name, compressed) in [("dense_empty_list", false), ("paired_empty_list", true)] {
        let grammar = adze_ir::builder::GrammarBuilder::new(name)
            .token("x", "x")
            .rule("root", vec!["item_vec_contents", "x"])
            .rule("item_vec_contents", vec![])
            .rule("item_vec_contents", vec!["item"])
            .rule("item", vec!["x"])
            .start("root")
            .build();
        build_parser(
            grammar,
            BuildOptions {
                compress_tables: compressed,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compressed, x, z, item) in [
        ("dense_near", false, 0, 1, 1),
        ("paired_near", true, 0, 1, 1),
        ("dense_far", false, 0, 7, 7),
        ("paired_far", true, 0, 7, 7),
        ("dense_same", false, 1, 7, 1),
        ("paired_same", true, 1, 7, 1),
    ] {
        build_parser(
            unrelated_list(name, x, z, item),
            BuildOptions {
                compress_tables: compressed,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    // Column zero belongs to EOF. Public grammar ID zero can belong to
    // a token or the declared start and must survive either layout.
    for (name, compress_tables, root_id, token_id) in [
        ("dense_zero", false, 3, 0),
        ("paired_zero", true, 3, 0),
        ("dense_zero_start", false, 0, 3),
        ("paired_zero_start", true, 0, 3),
        ("dense_zero_conflict", false, 3, 0),
        ("paired_zero_conflict", true, 3, 0),
        ("dense_zero_start_conflict", false, 0, 3),
        ("paired_zero_start_conflict", true, 0, 3),
    ] {
        let mut grammar = Grammar::new(name.into());
        let root = SymbolId(root_id);
        let token = SymbolId(token_id);
        grammar.tokens.insert(
            token,
            Token {
                name: "number".into(),
                pattern: TokenPattern::Regex("[0-9]+".into()),
                fragile: false,
            },
        );
        grammar.rule_names.insert(root, "root".into());
        grammar.set_start_symbol(root);
        grammar.add_rule(Rule {
            lhs: root,
            rhs: vec![Symbol::Terminal(token)],
            production_id: ProductionId(0),
            precedence: None,
            associativity: None,
            fields: vec![],
        });
        if name.ends_with("_conflict") {
            let alias = SymbolId(7);
            grammar.rule_names.insert(alias, "alternative".into());
            for (slot, lhs, child) in [
                (1, root, Symbol::NonTerminal(alias)),
                (2, alias, Symbol::Terminal(token)),
            ] {
                grammar.add_rule(Rule {
                    lhs,
                    rhs: vec![child],
                    production_id: ProductionId(slot),
                    precedence: None,
                    associativity: None,
                    fields: vec![],
                });
            }
        }
        build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    let mut accepted = Vec::new();
    for (name, compress_tables, bind_pair) in [
        ("dense_origin", false, false),
        ("paired_origin", true, false),
        ("dense_bound", false, true),
        ("paired_bound", true, true),
    ] {
        let options = BuildOptions {
            compress_tables,
            ..BuildOptions::default()
        };
        let grammar = sequence_origin(name, bind_pair);
        let output = build_parser(grammar.clone(), options.clone()).unwrap();
        if bind_pair {
            let types: Vec<serde_json::Value> =
                serde_json::from_str(&output.node_types_json).unwrap();
            let owners: Vec<_> = types
                .iter()
                .filter(|t| t["type"] == "source_file")
                .collect();
            assert_eq!(owners.len(), 1);
            assert_eq!(
                owners[0]["fields"],
                serde_json::json!({
                    "pair": {"multiple": true, "required": true, "types": [
                        {"type": "a", "named": true}, {"type": "b", "named": true}
                    ]},
                    "chosen": {"multiple": false, "required": true, "types": [
                        {"type": "c", "named": false}
                    ]}
                })
            );
        }
        let original = std::fs::read(&output.parser_path).unwrap();
        // Stale pre-normalization positions must be refused, even when the
        // physical stride is wide enough to hold the row.
        for aliases in [
            vec![None, Some("c".into())],
            vec![None, None, Some("c".into()), None],
            vec![],
        ] {
            let len = aliases.len();
            let mut stale = grammar.clone();
            stale
                .alias_sequences
                .insert(ProductionId(7), AliasSequence { aliases });
            assert!(matches!(
                stale.validate(),
                Err(adze_ir::GrammarError::AliasLengthMismatch { .. })
            ));
            match build_parser(stale, options.clone()) {
                Ok(_) => accepted.push((
                    name,
                    len,
                    std::fs::read(&output.parser_path).unwrap() != original,
                )),
                Err(error) => {
                    let reason = format!("{error:#}");
                    for detail in [
                        name,
                        "production 7",
                        "alias",
                        &format!("{len} entries"),
                        "3 RHS",
                    ] {
                        assert!(reason.contains(detail), "missing {detail} in {reason}");
                    }
                    assert_eq!(std::fs::read(&output.parser_path).unwrap(), original);
                }
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted stale alias rows (grammar, length, replaced): {accepted:?}"
    );
    for (name, compress_tables) in [("dense_handoff", false), ("paired_handoff", true)] {
        let grammar = adze_ir::builder::GrammarBuilder::new(name)
            .external("handoff")
            .rule("root", vec!["handoff"])
            .start("root")
            .build();
        build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables) in [("dense_slots", false), ("paired_slots", true)] {
        let grammar = adze_ir::builder::GrammarBuilder::new(name)
            .token("a", "a")
            .external("required")
            .external("trivia")
            .rule("root", vec!["required", "a"])
            .rule("comment", vec!["trivia"])
            .extra("comment")
            .start("root")
            .build();
        build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables, extra, reserved) in [
        ("dense_shadow", false, false, false),
        ("paired_shadow", true, false, false),
        ("dense_shadow_extra", false, true, false),
        ("paired_shadow_extra", true, true, false),
        ("dense_shadow_reserved", false, true, true),
        ("paired_shadow_reserved", true, true, true),
    ] {
        let builder = adze_ir::builder::GrammarBuilder::new(name)
            .external("item")
            .rule("root", vec!["item"])
            .token("value", "a")
            .start("root");
        let mut grammar = if extra {
            builder
                .extra("item")
                .rule("item", vec!["value", "end_item"])
                .token("end_item", "b")
        } else {
            builder.rule("item", vec!["value"])
        }
        .try_build()
        .unwrap();
        if reserved {
            grammar
                .rules
                .entry(grammar.externals[0].symbol_id)
                .or_default();
        }
        build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables, wrapped) in [
        ("dense_external", false, false),
        ("paired_external", true, false),
        ("dense_wrapped", false, true),
        ("paired_wrapped", true, true),
    ] {
        let builder = adze_ir::builder::GrammarBuilder::new(name)
            .token("a", "a")
            .external("trivia")
            .rule("root", vec!["a"])
            .start("root");
        let grammar = if wrapped {
            builder.rule("comment", vec!["trivia"]).extra("comment")
        } else {
            builder.extra("trivia")
        }
        .build();
        assert_eq!(grammar.extras[0] != grammar.externals[0].symbol_id, wrapped);
        build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, compress_tables, relation) in [
        ("dense_comment", false, false),
        ("paired_comment", true, false),
        ("dense_relation", false, true),
        ("paired_relation", true, true),
    ] {
        let mut grammar = adze_ir::builder::GrammarBuilder::new(name)
            .token("a", "a")
            .token("ws", " ")
            .rule("root", vec!["a"])
            .rule("comment", vec!["ws"])
            .extra("comment")
            .start("root")
            .build();
        let wrapper = grammar.extras[0];
        assert!(grammar.rules.contains_key(&wrapper));
        if relation {
            let ws = *grammar
                .tokens
                .iter()
                .find(|(_, token)| token.name == "ws")
                .unwrap()
                .0;
            grammar.set_wrapper_token_relation(wrapper, ws);
            let mut compound = grammar.clone();
            compound.rules.get_mut(&wrapper).unwrap()[0]
                .rhs
                .push(Symbol::Terminal(ws));
            for bucket in [true, false] {
                if bucket {
                    grammar.rules.get_mut(&wrapper).unwrap().clear();
                } else {
                    grammar.rules.shift_remove(&wrapper);
                }
                grammar.refresh_production_ids().unwrap();
                let mut stale = grammar.clone();
                stale.set_wrapper_token_relation(wrapper, SymbolId(u16::MAX));
                for invalid in [compound.clone(), stale] {
                    let error = build_parser(
                        invalid,
                        BuildOptions {
                            compress_tables,
                            ..BuildOptions::default()
                        },
                    )
                    .unwrap_err();
                    assert!(
                        format!("{error:#}").contains("single-token extra"),
                        "{error:#}"
                    );
                }
                if bucket {
                    build_parser(
                        grammar.clone(),
                        BuildOptions {
                            compress_tables,
                            ..BuildOptions::default()
                        },
                    )
                    .unwrap();
                }
            }
        }
        build_parser(
            grammar,
            BuildOptions {
                compress_tables,
                ..BuildOptions::default()
            },
        )
        .unwrap();
    }
    for (name, reverse, compress_tables) in [
        ("dense", false, false),
        ("paired", false, true),
        ("dense_rev", true, false),
        ("paired_rev", true, true),
    ] {
        let options = BuildOptions {
            compress_tables,
            ..BuildOptions::default()
        };
        let grammar = fixture(name, reverse);
        let path = build_parser(grammar.clone(), options.clone())
            .unwrap()
            .parser_path;
        let original = std::fs::read(&path).unwrap();
        for conflict in ["fields", "aliases"] {
            let mut bad = grammar.clone();
            if conflict == "fields" {
                bad.rules[&SymbolId(42)][0].fields.clear();
            } else {
                // This row fits atom but is too short for pair.
                bad.alias_sequences.insert(
                    ProductionId(5),
                    AliasSequence {
                        aliases: vec![Some("source_file".into())],
                    },
                );
            }
            assert!(matches!(
                bad.validate(),
                Err(adze_ir::GrammarError::ConflictingProductionShare {
                    production_id: ProductionId(5),
                    ..
                })
            ));
            let error = match build_parser(bad, options.clone()) {
                Ok(_) => panic!("silently accepted {conflict} conflict in {name}"),
                Err(e) => format!("{e:#}"),
            };
            assert!(
                error.contains('5') && error.to_lowercase().contains("production"),
                "{error}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
    }
    let emitted = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/lib.rs"),
        BuildOptions {
            compress_tables: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(emitted.len(), 2);
    let labels = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/field_labels.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(labels.len(), 13);
    let roots = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/source_file_root.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(roots.len(), 2);
    let typed = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/typed_shapes.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(typed.len(), 5);
    let lists = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/optional_lists.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(lists.len(), 2);
    let words = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/words.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(words.len(), 4);
    let elements = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/optional_elements.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(elements.len(), 2);
    let shared = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/shared_patterns.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(shared.len(), 7);
    let alternatives = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/alternatives.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(alternatives.len(), 7);
    let shapes = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/constructor_shapes.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(shapes.len(), 11);
    let accessors = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/accessor_names.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(accessors.len(), 1);
    let mixed = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/mixed.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(mixed.len(), 5);
    let terminals = adze_tool::build_parser_for_crate(
        std::path::Path::new("src/mixed_terminals.rs"),
        BuildOptions {
            compress_tables: std::env::var_os("CARGO_FEATURE_GLR").is_some(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(terminals.len(), 4);
    let data = mixed
        .iter()
        .find(|it| it.grammar_name == "mixed_fields")
        .unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_str(&data.node_types_json).unwrap();
    for (owner, field, required, multiple, targets) in [
        (
            "Row",
            "value",
            true,
            true,
            &[("Entry", true), ("_/[0-9]+/", false), ("_/[a-z]+/", false)][..],
        ),
        (
            "Entry",
            "part",
            false,
            false,
            &[("_/[0-9]+/", false), ("_/[a-z]+/", false)][..],
        ),
    ] {
        let nodes = rows
            .iter()
            .filter(|row| row["type"] == owner)
            .collect::<Vec<_>>();
        assert_eq!(nodes.len(), 1);
        let expected = targets
            .iter()
            .map(|(kind, named)| serde_json::json!({"type":kind,"named":named}))
            .collect::<Vec<_>>();
        assert_eq!(
            nodes[0]["fields"][field],
            serde_json::json!({"multiple":multiple,"required":required,"types":expected}),
            "{owner}.{field}"
        );
    }
}
