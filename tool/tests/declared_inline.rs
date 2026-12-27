//! The explicit inline list is an instruction to the generated parser.
use adze_ir::{FieldId, Grammar, builder::GrammarBuilder};
use adze_tool::pure_rust_builder::{
    BuildOptions, build_parser, build_parser_from_grammar_js, build_parser_from_json,
};
use serde_json::{Value, json};

fn options(dir: &tempfile::TempDir, compressed: bool) -> BuildOptions {
    BuildOptions {
        out_dir: dir.path().display().to_string(),
        emit_artifacts: false,
        compress_tables: compressed,
    }
}

fn words() -> GrammarBuilder {
    GrammarBuilder::new("inlined")
        .token("a", "a")
        .token("b", "b")
        .token("stop", "!")
        .start("source_file")
}

fn pair() -> Grammar {
    words()
        .rule("source_file", vec!["pair", "stop"])
        .rule("pair", vec!["a", "b"])
        .inline("pair")
        .build()
}

#[test]
fn declaration_removes_only_the_named_production() {
    let dir = tempfile::tempdir().unwrap();
    for compressed in [false, true] {
        let mut ordinary = pair();
        ordinary.inline_rules.clear();
        let unchanged = build_parser(ordinary, options(&dir, compressed)).unwrap();
        assert!(unchanged.node_types_json.contains("\"pair\""));
        let result = build_parser(pair(), options(&dir, compressed)).unwrap();
        let schema: Value = serde_json::from_str(&result.node_types_json).unwrap();
        assert!(
            schema
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k["type"] == "source_file")
        );
        assert!(!result.node_types_json.contains("\"pair\""), "{schema}");
        assert!(
            !result.parser_code.contains("struct Pair "),
            "a wrapper survived substitution"
        );
    }
}

#[test]
fn unsupported_field_preserves_the_existing_parser() {
    let dir = tempfile::tempdir().unwrap();
    let working = build_parser(
        words().rule("source_file", vec!["stop"]).build(),
        options(&dir, true),
    )
    .unwrap();
    let old = std::fs::read(&working.parser_path).unwrap();
    let mut grammar = pair();
    let root = grammar.start_symbol().unwrap();
    grammar.fields.insert(FieldId(1), "body".to_owned());
    grammar.rules.get_mut(&root).unwrap()[0]
        .fields
        .push((FieldId(1), 0));
    let err = build_parser(grammar, options(&dir, true)).expect_err("field on two children");
    let diagnostic = format!("{err:#}");
    for expected in ["inline", "pair", "body", "source_file"] {
        assert!(diagnostic.contains(expected), "{diagnostic}");
    }
    assert_eq!(std::fs::read(&working.parser_path).unwrap(), old);
}

#[test]
fn wrong_inline_json_shapes_fail_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    for bad in [json!("child"), json!([{}]), json!([false]), json!([""])] {
        let source = json!({"name":"bad_inline","start_symbol":"source_file","inline":bad,"rules":{
            "source_file":{"type":"SYMBOL","name":"child"},
            "child":{"type":"STRING","value":"x"}
        }});
        let err = build_parser_from_json(source.to_string(), options(&dir, true))
            .expect_err("bad inline declaration");
        assert!(format!("{err:#}").contains("inline"), "{err:#}");
    }
    assert!(!dir.path().join("grammar_bad_inline").exists());
}

#[test]
fn both_static_importers_require_the_same_complete_declaration() {
    use adze_tool::grammar_js::{GrammarJsParserV3, parse_grammar_js_v2};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grammar.js");
    let declaration = |value: &str| {
        format!(
            "module.exports = grammar({{name:'inline_file',inline: {value},rules:{{source_file: $ => $.child,child: $ => 'x'}}}});"
        )
    };
    for bad in [
        "$ => [$.child, 42]",
        "$ => [,$.child]",
        "$ => [] + [$.child]",
        "['child']",
    ] {
        let text = declaration(bad);
        assert!(parse_grammar_js_v2(&text).is_err(), "{bad}");
        assert!(
            GrammarJsParserV3::new(text.clone()).parse().is_err(),
            "{bad}"
        );
        std::fs::write(&path, text).unwrap();
        let err = build_parser_from_grammar_js(&path, options(&dir, false))
            .expect_err("incomplete inline");
        assert!(format!("{err:#}").contains("inline"), "{err:#}");
    }
    assert!(!dir.path().join("grammar_inline_file").exists());
    let valid = declaration("$ => [ /* name */ $.child, ]");
    assert_eq!(parse_grammar_js_v2(&valid).unwrap().inline, ["child"]);
    assert_eq!(
        GrammarJsParserV3::new(valid).parse().unwrap().inline,
        ["child"]
    );
}

fn refused(grammar: Grammar, expected: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let error = build_parser(grammar, options(&dir, true)).expect_err("unsafe inline expansion");
    let message = format!("{error:#}");
    for term in expected {
        assert!(message.contains(term), "{term:?} absent from {message}");
    }
    assert!(!dir.path().join("grammar_inlined").exists());
}

#[test]
fn preserve_both_starts_and_refuse_recursive_and_missing_rules() {
    let mut root = pair();
    root.inline_rules.push(root.start_symbol().unwrap());
    refused(root, &["inline", "source_file", "start"]);
    let mut document = pair();
    document.document_start_symbol = document.find_symbol_by_name("pair");
    refused(document, &["inline", "pair", "start"]);
    let cycle = words()
        .rule("source_file", vec!["one"])
        .rule("one", vec!["two"])
        .rule("two", vec!["one"])
        .rule("two", vec!["a"])
        .inline("one")
        .inline("two")
        .build();
    refused(cycle, &["recursive inline", "one"]);
    let missing = words()
        .rule("source_file", vec!["a"])
        .inline("typo")
        .build();
    refused(missing, &["inline", "typo", "production"]);
}

#[test]
fn retain_distinct_roles_and_positions_instead_of_silently_removing_them() {
    let mut ranked = pair();
    let id = ranked.find_symbol_by_name("pair").unwrap();
    ranked.rules.get_mut(&id).unwrap()[0].precedence = Some(adze_ir::PrecedenceKind::Static(2));
    refused(ranked, &["inline", "pair", "precedence"]);
    let mut conflict = pair();
    conflict.conflicts.push(adze_ir::ConflictDeclaration {
        symbols: vec![id],
        resolution: adze_ir::ConflictResolution::GLR,
    });
    refused(conflict, &["inline", "pair", "conflict"]);
    let mut aliased = pair();
    let owner = aliased.start_symbol().unwrap();
    let key = aliased.rules[&owner][0].production_id;
    aliased.alias_sequences.insert(
        key,
        adze_ir::AliasSequence {
            aliases: vec![Some("stop".into()), None],
        },
    );
    aliased.max_alias_sequence_length = 2;
    refused(aliased, &["inline", "pair", "alias"]);
    let mut sibling = pair();
    sibling.alias_sequences.insert(
        key,
        adze_ir::AliasSequence {
            aliases: vec![None, Some("pair".into())],
        },
    );
    sibling.max_alias_sequence_length = 2;
    refused(sibling, &["inline", "pair", "alias"]);
}

#[test]
fn reject_nested_labels_before_flattening_a_single_child() {
    let mut g = words()
        .rule("source_file", vec!["one", "stop"])
        .rule("one", vec!["a"])
        .inline("one")
        .build();
    let root = g.start_symbol().unwrap();
    let id = g.find_symbol_by_name("one").unwrap();
    for (owner, field, name) in [(root, 1, "body"), (id, 2, "letter")] {
        g.fields.insert(FieldId(field), name.into());
        g.rules.get_mut(&owner).unwrap()[0]
            .fields
            .push((FieldId(field), 0));
    }
    refused(g, &["inline", "one", "body"]);
}

#[test]
fn choice_product_is_checked_before_materialization() {
    let g = words()
        .rule("source_file", vec!["atom"; 17])
        .rule("atom", vec!["a"])
        .rule("atom", vec!["b"])
        .inline("atom")
        .build();
    refused(g, &["inline", "source_file", "65536"]);
}

#[test]
fn an_inline_chain_does_not_consume_the_caller_stack() {
    let mut builder = words().rule("source_file", vec!["link_0", "stop"]);
    for i in 0..2048 {
        let name = format!("link_{i}");
        builder = builder
            .rule(&name, vec![&format!("link_{}", i + 1)])
            .inline(&name);
    }
    let grammar = builder
        .rule("link_2048", vec!["a"])
        .inline("link_2048")
        .build();
    let dir = tempfile::tempdir().unwrap();
    let built = build_parser(grammar, options(&dir, false)).unwrap();
    assert!(!built.node_types_json.contains("link_"));
    assert!(!built.parser_code.contains("struct Link"));
}

#[test]
fn the_outer_inline_property_ignores_comments_and_decoy_text() {
    use adze_tool::grammar_js::{GrammarJsParserV3, parse_grammar_js_v2};
    let input = r#"
    // inline: $ => [$.wrong]
    module.exports = grammar({name:'actual', rules: {
        source_file: $ => seq('inline: $ => [$.decoy]', $.café),
        café: $ => 'x',
    }, 'inline': $ => [$.café,]});
    "#;
    assert_eq!(parse_grammar_js_v2(input).unwrap().inline, ["café"]);
    assert_eq!(
        GrammarJsParserV3::new(input.into()).parse().unwrap().inline,
        ["café"]
    );
}

#[test]
fn removing_a_production_cannot_mask_conflicting_positions() {
    let mut shared = pair();
    let source = shared.start_symbol().unwrap();
    let pair_id = shared.find_symbol_by_name("pair").unwrap();
    let production = shared.rules[&source][0].production_id;
    shared.fields.insert(FieldId(1), "second".into());
    let item = &mut shared.rules.get_mut(&pair_id).unwrap()[0];
    item.production_id = production;
    item.fields.push((FieldId(1), 1));
    refused(shared, &["inline", "production", "fields"]);
    let mut stale = pair();
    stale.alias_sequences.insert(
        production,
        adze_ir::AliasSequence {
            aliases: vec![None],
        },
    );
    refused(stale, &["inline", "alias", "width"]);
    let mut dangling = pair();
    dangling.alias_sequences.insert(
        adze_ir::ProductionId(461),
        adze_ir::AliasSequence {
            aliases: vec![None],
        },
    );
    refused(dangling, &["inline", "alias", "461"]);
}

#[test]
fn compatible_shared_metadata_remains_valid_after_relocation() {
    let mut g = words()
        .rule("source_file", vec!["pair", "stop"])
        .rule("source_file", vec!["b", "stop"])
        .rule("pair", vec!["a", "b"])
        .inline("pair")
        .build();
    let root = g.start_symbol().unwrap();
    let shared = g.rules[&root][0].production_id;
    g.fields.insert(FieldId(1), "tail".into());
    for rule in g.rules.get_mut(&root).unwrap() {
        rule.production_id = shared;
        rule.fields.push((FieldId(1), 1));
    }
    g.alias_sequences.insert(
        shared,
        adze_ir::AliasSequence {
            aliases: vec![None, Some("a".into())],
        },
    );
    g.max_alias_sequence_length = 2;
    g.validate().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let built = build_parser(g, options(&dir, true)).unwrap();
    assert!(built.node_types_json.contains("tail"));
    assert!(!built.node_types_json.contains("\"pair\""));
}

#[test]
fn repeated_expansion_work_is_bounded_even_without_choices() {
    let mut g = words()
        .rule("source_file", vec!["letter"; 1024])
        .rule("letter", vec!["a"; 1024])
        .inline("letter")
        .build();
    g.refresh_production_ids().unwrap();
    refused(g, &["inline", "source_file", "1048576"]);
}

#[test]
fn corpus_reader_also_uses_the_outer_inline_list() {
    let js = r#"// inline: $ => [$.wrong]
module.exports = grammar({
    name:'sample',
    'inline': $ => [$.first],
    rules: {
        source_file: $ => $.first,
        first: $ => 'a'
    }
});"#;
    let parsed = adze_tool::parse_grammar_js(js).unwrap();
    assert_eq!(parsed.inline, ["first"]);
    let err = adze_tool::parse_grammar_js(&js.replace("$.first]", "$.first,42]"))
        .expect_err("not a rule");
    assert!(format!("{err:#}").contains("inline"), "{err:#}");
}

#[test]
fn an_unrelated_word_in_a_legacy_fragment_does_not_require_an_export() {
    let fragment = r#"{
        name: 'inline_example',
        rules: {
            source_file: $ => 'inline'
        }
    }"#;
    for input in [
        fragment.to_owned(),
        format!("// header\n{fragment}"),
        format!("// module.exports\n{fragment}"),
        fragment.replace("'inline'", "'module.exports'"),
        format!("{fragment};"),
        format!("{fragment}; // footer"),
        format!("{fragment}; /* footer */"),
    ] {
        let parsed = adze_tool::parse_grammar_js(&input).unwrap();
        assert_eq!(parsed.name, "inline_example");
        assert!(parsed.inline.is_empty());
    }
    let bare = r#"{name:'inline_example',inline:$=>[$.letter],rules:{source_file:$=>$.letter,letter:$=>'a'}}; // footer"#;
    assert_eq!(
        adze_tool::parse_grammar_js(bare).unwrap().inline,
        ["letter"]
    );
}

#[test]
fn parenthesized_legacy_objects_keep_inline_independent_of_incidental_text() {
    let base = r#"({
        name: 'inline_example',
        rules: {
            source_file: $ => 'x'
        }
    });"#;
    for (text, expected) in [
        (base.to_owned(), "inline_example"),
        (base.replace("inline_example", "example"), "example"),
        (
            base.replace("inline_example", "example")
                .replace("'x'", "'inline'"),
            "example",
        ),
        (
            format!("/* ) */ ( {} ); // inline", base.trim_end_matches(';')),
            "inline_example",
        ),
    ] {
        let parsed = adze_tool::parse_grammar_js(&text).unwrap();
        assert_eq!(parsed.name, expected);
        assert!(parsed.rules.contains_key("source_file"));
        assert!(parsed.inline.is_empty());
    }
}

#[test]
fn parenthesized_legacy_inline_is_checked_before_fallback() {
    let declaration = r#"((/* grammar */ {name:'example',inline:$=>[$.letter],rules:{source_file:$=>$.letter,letter:$=>')'}} )); // footer"#;
    let parsed = adze_tool::parse_grammar_js(declaration).unwrap();
    assert_eq!(parsed.inline, ["letter"]);
    for wrong in ["$.letter, 42", "'letter'", "$.letter,, $.letter"] {
        let input = declaration.replace("$.letter]", &format!("{wrong}]"));
        let err = adze_tool::parse_grammar_js(&input).expect_err("malformed inline list");
        assert!(format!("{err:#}").contains("inline"), "{err:#}");
    }
}

#[test]
fn legacy_wrapper_trivia_does_not_hide_real_declarations() {
    let object = "{name:'example',rules:{\nsource_file: $ => 'x',\nletter: $ => 'a'\n}}";
    for text in [
        format!("module.exports = /* inline */ grammar({object});"),
        format!("module.exports = grammar(({object}),); // inline"),
        format!("const desc = {object}; // inline"),
        format!("const desc = {object};").replace("letter:", "inline:"),
        format!("const desc = {object};").replace("'x'", "',inline:'"),
        format!("const desc = grammar({object});").replace("letter:", "inline:"),
        format!("const desc = grammar({object});").replace("'x'", "',inline:'"),
        format!("module /* header */ .exports = grammar({object});").replace("letter:", "inline:"),
        format!("const marker = /[{{}}]/;\nconst desc = grammar({object});")
            .replace("letter:", "inline:"),
        format!("module.exports = grammar(({object}),);").replace("'example'", "'inline_example'"),
    ] {
        let parsed = adze_tool::parse_grammar_js(&text).unwrap();
        assert!(parsed.rules.contains_key("source_file"));
        assert!(parsed.inline.is_empty());
    }
    for template in [
        format!("module.exports = /* inline */ grammar({object});"),
        format!("module.exports = grammar(({object}),);"),
        format!("const desc = ({object});"),
        format!("const desc = grammar({object});"),
        format!("module /* header */ .exports = grammar({object});"),
        format!("const marker = /[{{}}]/;\nconst desc = grammar({object});"),
        format!("const marker = 2; module.exports = /* header */ grammar({object});"),
    ] {
        let valid = template.replace("rules:", "'inline' /* list */ : $ => [$.letter], rules:");
        assert_eq!(
            adze_tool::parse_grammar_js(&valid).unwrap().inline,
            ["letter"]
        );
        let malformed = valid.replace("$.letter]", "$.letter, 42]");
        let err = adze_tool::parse_grammar_js(&malformed).expect_err("invalid member");
        assert!(format!("{err:#}").contains("inline[1]"), "{err:#}");
    }
    let selected = object.replace("rules:", "inline: $ => [$.letter], rules:");
    let ambiguous = format!("const left={object}; const right={selected};");
    let err = adze_tool::parse_grammar_js(&ambiguous).expect_err("ambiguous object");
    assert!(
        format!("{err:#}").contains("ambiguous legacy inline"),
        "{err:#}"
    );
}

#[test]
fn legacy_inline_cannot_disappear_on_a_missing_object() {
    for declaration in ["$.missing", "42"] {
        for rules in ["", ", rule: {}"] {
            let input = format!(
                "module.exports = grammar({{name:'example',inline:$=>[{declaration}]{rules}}});"
            );
            let error = adze_tool::parse_grammar_js(&input).expect_err("incomplete inline grammar");
            assert!(format!("{error:#}").contains("inline"), "{error:#}");
        }
    }
}

#[test]
fn legacy_inline_cannot_disappear_on_an_indirect_object() {
    let indirect = r#"const desc = {name: 'example',inline: $ => [$.letter],rules:{
        source_file: $ => $.letter,
        letter: $ => 'a'
    }};
    module.exports = grammar(desc);"#;
    let parsed = adze_tool::parse_grammar_js(indirect).unwrap();
    assert_eq!(parsed.inline, ["letter"]);
    for config in [
        "const cfg = {rules:true,inline:true};",
        r#"const cfg = {"name":'editor', inline:true};"#,
        "const cfg = {name:'demo', rules:{}, inline:42};",
    ] {
        let input = format!(
            "{config}\nmodule.exports = grammar({{name:'actual',rules:{{\nroot: $ => 'b'\n}}}});"
        );
        let grammar = adze_tool::parse_grammar_js(&input).unwrap();
        assert_eq!(grammar.name, "actual");
        assert!(grammar.rules.contains_key("root"));
        assert!(grammar.inline.is_empty());
        let linked = format!("{config}\n{indirect}");
        assert_eq!(
            adze_tool::parse_grammar_js(&linked).unwrap().inline,
            ["letter"]
        );
    }
    for extra in [
        "desc, {name:'noise', rules:{}}",
        "make(desc, {name:'noise', rules:{}})",
        "{name:'noise', rules:{}}, desc",
    ] {
        let wrong = indirect
            .replace("$.letter]", "$.missing]")
            .replace("grammar(desc)", &format!("grammar({extra})"));
        let err = adze_tool::parse_grammar_js(&wrong).expect_err("unrelated candidate object");
        assert!(format!("{err:#}").contains("inline"), "{err:#}");
    }
    let direct = indirect.replace(
        "grammar(desc)",
        "grammar(({name:'actual',rules:{root:$=>'b'}}),)",
    );
    let parsed = adze_tool::parse_grammar_js(&direct).unwrap();
    assert_eq!(parsed.name, "actual");
    assert!(parsed.rules.contains_key("root") && !parsed.rules.contains_key("letter"));
    assert!(parsed.inline.is_empty());
    for (declaration, call) in [
        ("module.exports = /* header */ grammar", "desc"),
        ("module /* header */ . exports = grammar", "(desc),"),
        ("module.exports = grammar", "((desc))"),
    ] {
        let value = indirect
            .replace("desc = {", "desc = ({")
            .replace("}};", "}});")
            .replace(
                "module.exports = grammar(desc)",
                &format!("{declaration}({call})"),
            );
        assert_eq!(
            adze_tool::parse_grammar_js(&value).unwrap().inline,
            ["letter"]
        );
        for wrong in ["other", "make(desc)", "desc, other"] {
            let input = indirect.replace(
                "module.exports = grammar(desc)",
                &format!("{declaration}({wrong})"),
            );
            let err = adze_tool::parse_grammar_js(&input).expect_err("wrong binding");
            assert!(
                format!("{err:#}").to_lowercase().contains("inline"),
                "{err:#}"
            );
        }
    }
    for wrong in [
        indirect.replace("$.letter]", "$.missing]"),
        indirect.replace("$.letter]", "42]"),
        indirect.replace("grammar(desc)", "grammar(other)"),
        indirect.replace("grammar(desc)", "grammar(make(desc))"),
    ] {
        let err = adze_tool::parse_grammar_js(&wrong).expect_err("unresolved inline grammar");
        assert!(
            format!("{err:#}").to_lowercase().contains("inline"),
            "{err:#}"
        );
    }
}

#[test]
fn legacy_computed_inline_exports_do_not_select_the_inner_literal() {
    let selected =
        "{name:'example',inline:$=>[$.letter],rules:{source_file:$=>$.letter,letter:$=>'a'}}";
    for arg in [
        format!("make({selected})"),
        format!("other,{selected}"),
        format!("{selected}.other"),
    ] {
        let input = format!("module.exports = grammar({arg});");
        let err = adze_tool::parse_grammar_js(&input).expect_err("computed expression");
        assert!(format!("{err:#}").contains("inline"), "{err:#}");
    }
}

#[test]
fn an_unused_declaration_does_not_erase_an_invalid_reference() {
    use adze_ir::{Symbol, SymbolId};
    let old_dir = tempfile::tempdir().unwrap();
    let ok = build_parser(pair(), options(&old_dir, true)).unwrap();
    let old = std::fs::read(&ok.parser_path).unwrap();
    for (slot, role) in [
        (Symbol::External(SymbolId(50)), "external"),
        (Symbol::NonTerminal(SymbolId(50)), "nonterminal"),
        (Symbol::Terminal(SymbolId(0)), "terminal"),
    ] {
        let mut source = words()
            .rule("source_file", vec!["a"])
            .rule("dead", vec!["b"])
            .inline("dead")
            .build();
        let dead = source.find_symbol_by_name("dead").unwrap();
        source.rules.get_mut(&dead).unwrap()[0].rhs = vec![slot];
        let mut ordinary = source.clone();
        ordinary.inline_rules.clear();
        let native = build_parser(ordinary, options(&old_dir, true)).expect_err("invalid source");
        let err =
            build_parser(source, options(&old_dir, true)).expect_err("removed invalid syntax");
        // FIRST/FOLLOW rejects malformed terminals with a typed error.
        // Ordinary table construction currently stringifies an unknown goto.
        // Substitution must retain a typed cause for all three cases.
        assert!(format!("{native:#}").contains("symbol "), "{native:#}");
        if role != "nonterminal" {
            assert!(
                matches!(
                    native.downcast_ref::<adze_glr_core::GLRError>(),
                    Some(adze_glr_core::GLRError::InvalidSymbolState { .. })
                ),
                "{native:#}"
            );
        }
        assert!(
            matches!(err.downcast_ref::<adze_glr_core::GLRError>(),
            Some(adze_glr_core::GLRError::InvalidSymbolState{operation}) if operation.contains("inlined")&&operation.contains("symbol ")),
            "{err:#}"
        );
        let diagnostic = format!("{err:#}");
        for term in ["inline", "dead", role] {
            assert!(diagnostic.contains(term), "{diagnostic}");
        }
        assert_eq!(std::fs::read(&ok.parser_path).unwrap(), old);
    }
}

#[test]
fn legacy_start_uses_the_first_production_even_after_an_empty_bucket() {
    use adze_ir::SymbolId;
    let mut source = words()
        .rule("source_file", vec!["a"])
        .rule("other", vec!["b"])
        .inline("source_file")
        .build();
    source.start_symbol = None;
    source.rules.shift_insert(0, SymbolId(655), vec![]);
    let mut explicit = source.clone();
    explicit.start_symbol = Some(SymbolId(654));
    let dir = tempfile::tempdir().unwrap();
    let mut ordinary = source.clone();
    ordinary.inline_rules.clear();
    let first = build_parser(ordinary, options(&dir, false)).unwrap();
    assert!(first.node_types_json.contains("\"source_file\""));
    assert!(build_parser(explicit, options(&dir, true)).is_err());
    refused(source, &["inline", "source_file", "start"]);
}

#[test]
fn declared_alias_stride_remains_a_lower_bound() {
    let mut bad = pair();
    bad.max_alias_sequence_length = 65_536;
    refused(bad, &["max_alias_sequence_length", "65536"]);
    let mut padded = pair();
    padded.max_alias_sequence_length = 7;
    let dir = tempfile::tempdir().unwrap();
    let built = build_parser(padded, options(&dir, false)).unwrap();
    let compact: String = built.parser_code.split_whitespace().collect();
    assert!(compact.contains("max_alias_sequence_length:7"));
}

#[test]
fn inline_roles_are_read_from_outer_properties_only() {
    use adze_tool::grammar_js::{GrammarJsParserV3, parse_grammar_js_v2};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grammar.js");
    let source = |outer: &str, literal: &str| {
        format!(
            "module.exports = grammar({{name:'roles',inline:$=>[$.pair],{outer} rules:{{ source_file:$=>seq('{literal}', $.pair), pair:$=>seq('a','b') }} }});"
        )
    };
    for (role, outer) in [
        ("supertype", "supertypes /* reserved */ : $ => [$.pair],"),
        ("conflict", "'conflicts': $ => [[$.pair]],"),
        ("extra", "\"extras\": $ => [$.pair],"),
        ("precedence", "precedences: $ => [[$.pair, $.source_file]],"),
    ] {
        std::fs::write(&path, source(outer, "!")).unwrap();
        let result = build_parser_from_grammar_js(&path, options(&dir, true));
        // Like Tree-sitter, a file import ignores a role that has no effect
        // once the rule is inlined. An extra still needs a token.
        if role != "extra" {
            let built = result.unwrap_or_else(|error| panic!("{role}: {error:#}"));
            assert!(!built.node_types_json.contains("\"pair\""), "{role}");
            continue;
        }
        let err = result.expect_err("removed a reserved symbol");
        let diagnostic = format!("{err:#}");
        assert!(
            diagnostic.contains(role) && diagnostic.contains("pair"),
            "{role}: {diagnostic}"
        );
    }
    for text in [
        "supertypes: $ => [$.pair]",
        "extras: $ => [$.pair]",
        "conflicts: $ => [[$.pair]]",
    ] {
        let input = source("", text);
        for g in [
            parse_grammar_js_v2(&input).unwrap(),
            GrammarJsParserV3::new(input.clone()).parse().unwrap(),
        ] {
            assert!(
                g.supertypes.is_empty() && g.extras.is_empty() && g.conflicts.is_empty(),
                "{text}"
            );
        }
        std::fs::write(&path, input).unwrap();
        let parsed = build_parser_from_grammar_js(&path, options(&dir, true)).unwrap();
        assert!(!parsed.node_types_json.contains("\"pair\""));
    }
}

#[test]
fn expanded_width_is_refused_before_following_a_nullable_suffix() {
    let mut builder = words()
        .rule("source_file", vec!["chain_7", "chain_7"])
        .rule("nullable", vec![])
        .rule("chain_0", vec!["nullable"])
        .inline("chain_0");
    for index in 1..=7 {
        let link = format!("chain_{index}");
        let previous = format!("chain_{}", index - 1);
        builder = builder
            .rule(&link, vec![&previous, &previous])
            .inline(&link);
    }
    let dir = tempfile::tempdir().unwrap();
    let err =
        build_parser(builder.build(), options(&dir, false)).expect_err("256-child production");
    assert!(
        matches!(err.downcast_ref::<adze_tablegen::TableGenError>(),
        Some(adze_tablegen::TableGenError::RhsLengthExceedsAbiLimit{rule,observed:256,limit:255,..}) if rule=="source_file"),
        "{err:#}"
    );
    assert!(format!("{err:#}").contains("inline expansion"), "{err:#}");
    assert!(!dir.path().join("grammar_inlined").exists());
}

#[test]
fn json_roles_cannot_disappear_while_an_inline_rule_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let mut input = json!({"name":"roles","start_symbol":"source_file","inline":["pair"],"rules":{
        "source_file":{"type":"SYMBOL","name":"pair"},
        "pair":{"type":"SEQ","members":[{"type":"STRING","value":"a"},{"type":"STRING","value":"b"}]}
    }});
    for (role, declaration) in [
        ("precedences", json!([[{"type":"SYMBOL","name":"pair"}]])),
        ("conflicts", json!([["pair"]])),
        ("conflicts", json!(["pair"])),
        ("supertypes", json!(["pair"])),
        ("supertypes", json!([{"type":"SYMBOL","name":"pair"}])),
        ("extras", json!([{"type":"SYMBOL","name":"pair"}])),
        ("extras", json!({"type":"SYMBOL","name":"pair"})),
    ] {
        input[role] = declaration;
        let err = build_parser_from_json(input.to_string(), options(&dir, false))
            .expect_err("inline with reserved role");
        let diagnostic = format!("{err:#}");
        assert!(
            diagnostic.contains(role.trim_end_matches('s')),
            "{role}: {diagnostic}"
        );
        input.as_object_mut().unwrap().remove(role);
    }
    assert!(!dir.path().join("grammar_roles").exists());
}

#[test]
fn generated_wrappers_cannot_adopt_dangling_source_aliases() {
    use adze_ir::Symbol;
    let mut g = pair();
    let id = g.find_symbol_by_name("pair").unwrap();
    let root = g.start_symbol().unwrap();
    let adze_ir::Symbol::Terminal(token) = g.rules[&id][0].rhs[0] else {
        panic!("fixture token")
    };
    g.rules.get_mut(&id).unwrap().clear();
    g.wrapper_token_relations.insert(id, token);
    assert_eq!(g.rules[&root][0].rhs[0], Symbol::NonTerminal(id));
    let stale = adze_ir::ProductionId(g.rules[&root][0].production_id.0 + 1);
    g.alias_sequences.insert(
        stale,
        adze_ir::AliasSequence {
            aliases: vec![Some("b".into())],
        },
    );
    g.max_alias_sequence_length = 1;
    refused(g, &["inline", "alias", "production"]);
}

#[test]
fn a_nested_rank_cannot_disappear_before_the_inline_guard() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"module.exports = grammar({name:'ranked',inline:$=>[$.pair],
        rules:{source_file:$=>$.pair,pair:$=>choice(prec.dynamic(3,'a'),'b')}});"#;
    let path = dir.path().join("grammar.js");
    std::fs::write(&path, source).unwrap();
    let json = json!({"name":"ranked","start_symbol":"source_file","inline":["pair"],"rules":{
        "source_file":{"type":"SYMBOL","name":"pair"},
        "pair":{"type":"CHOICE","members":[{"type":"PREC_DYNAMIC","value":3,"content":{"type":"STRING","value":"a"}},{"type":"STRING","value":"b"}]}
    }});
    let err = build_parser_from_json(json.to_string(), options(&dir, false))
        .expect_err("lost precedence");
    let diagnostic = format!("{err:#}");
    for term in ["inline", "pair", "precedence"] {
        assert!(diagnostic.contains(term), "{diagnostic}");
    }
    assert!(!dir.path().join("grammar_ranked").exists());
    // The file import moves the score to the substituted production.
    let built = build_parser_from_grammar_js(&path, options(&dir, true)).unwrap();
    let compact: String = built.parser_code.split_whitespace().collect();
    assert!(compact.contains("dynamic_precedence:3"));
}

#[test]
fn a_declared_rule_in_the_wrong_bucket_cannot_lose_an_alternative() {
    let mut g = words()
        .rule("source_file", vec!["pair", "stop"])
        .rule("pair", vec!["a"])
        .rule("pair", vec!["b"])
        .rule("other", vec!["a"])
        .inline("pair")
        .build();
    let pair = g.find_symbol_by_name("pair").unwrap();
    let other = g.find_symbol_by_name("other").unwrap();
    let arm = g.rules.get_mut(&pair).unwrap().pop().unwrap();
    g.rules.get_mut(&other).unwrap().push(arm);
    refused(g, &["inline", "pair", "other"]);
}

#[test]
fn a_terminal_without_a_native_token_cannot_vanish_with_its_owner() {
    use adze_ir::{Symbol, SymbolId};
    let mut g = words()
        .rule("source_file", vec!["a"])
        .rule("dead", vec!["b"])
        .inline("dead")
        .build();
    let dead = g.find_symbol_by_name("dead").unwrap();
    g.rules.get_mut(&dead).unwrap()[0].rhs = vec![Symbol::Terminal(SymbolId(50))];
    let mut ordinary = g.clone();
    ordinary.inline_rules.clear();
    let dir = tempfile::tempdir().unwrap();
    let err = build_parser(ordinary, options(&dir, false)).expect_err("unregistered terminal");
    for err in [
        err,
        build_parser(g, options(&dir, false)).expect_err("removed invalid terminal"),
    ] {
        assert!(
            matches!(err.downcast_ref::<adze_tablegen::TableGenError>(),
        Some(adze_tablegen::TableGenError::InvalidTable(detail)) if detail.contains("terminal") && detail.contains("symbol 50")),
            "{err:#}"
        );
    }
    assert!(!dir.path().join("grammar_inlined").exists());
}

#[test]
fn inline_consumers_preserve_the_compiler_error_and_referencing_rule() {
    use adze_glr_core::GLRError;
    use adze_ir::{GrammarError, Symbol};
    let dir = tempfile::tempdir().unwrap();
    for scanner in [false, true] {
        for declare in [false, true] {
            let mut g = pair();
            if !declare {
                g.inline_rules.clear();
            }
            let root = g.start_symbol().unwrap();
            let id = g.find_symbol_by_name("pair").unwrap();
            g.rules.get_mut(&root).unwrap()[0].rhs[0] = if scanner {
                Symbol::External(id)
            } else {
                Symbol::Terminal(id)
            };
            let err = build_parser(g, options(&dir, false))
                .expect_err("used syntax rule in an input slot");
            let typed = err.downcast_ref::<GLRError>();
            if scanner {
                assert!(
                    matches!(typed,Some(GLRError::InvalidSymbolState{operation}) if operation.contains(&format!("symbol {}",id.0))),
                    "{err:#}"
                );
            } else {
                assert!(
                    matches!(typed,Some(GLRError::GrammarError(GrammarError::SymbolCategoryMismatch{
                    symbol,referencing_rule,referenced_as:"terminal",defined_as:"rule"
                })) if *symbol==id && *referencing_rule==root),
                    "{err:#}"
                );
            }
            assert!(!dir.path().join("grammar_inlined").exists());
        }
    }
}
