// One discriminating field is inside the sequence and the outer alias
// and field follow it. Both origins must move with the selected syntax.
pub fn generate(options: &adze_tool::BuildOptions) {
    use adze_ir::{AliasSequence, FieldId, builder::GrammarBuilder};
    use adze_tool::pure_rust_builder::{build_parser, build_parser_from_json};
    for (name, compressed, conflict, hidden) in [
        ("inline_dense", false, false, false),
        ("inline_compressed", true, false, false),
        ("inline_streaming", true, true, false),
        ("inline_hidden_dense", false, false, true),
        ("inline_hidden_compressed", true, false, true),
        ("inline_hidden_streaming", false, true, true),
        ("inline_hidden_paired", true, true, true),
    ] {
        let mut builder = GrammarBuilder::new(name)
            .token("left", "(")
            .token("right", ")")
            .token("bang", "!")
            .token("digits", "/[0-9]+/")
            .token("letters", "/[a-z]+/")
            .rule("source_file", vec!["group", "bang"])
            .rule("group", vec!["left", "atom", "right"]);
        builder = if hidden {
            builder
                .rule("atom", vec!["_wrapped"])
                .rule("_wrapped", vec!["_value"])
                .rule("_value", vec!["number"])
                .rule("_value", vec!["word"])
                .supertype("_value")
        } else {
            builder
                .rule("atom", vec!["number"])
                .rule("atom", vec!["word"])
        };
        builder = builder
            .rule("number", vec!["digits"])
            .rule("word", vec!["letters"])
            .inline("group")
            .inline("atom")
            .start("source_file");
        if conflict {
            builder = builder.rule("number", vec!["digits"]);
        }
        let mut g = builder.build();
        g.fields.insert(FieldId(1), "part".into());
        g.fields.insert(FieldId(2), "tail".into());
        for (owner, field, aliases) in [
            ("source_file", 2, vec![None, Some("left".into())]),
            ("group", 1, vec![Some("right".into()), None, None]),
        ] {
            let id = g.find_symbol_by_name(owner).unwrap();
            let rule = &mut g.rules.get_mut(&id).unwrap()[0];
            rule.fields.push((FieldId(field), 1));
            g.alias_sequences
                .insert(rule.production_id, AliasSequence { aliases });
        }
        g.max_alias_sequence_length = 3;
        let mut opts = options.clone();
        opts.compress_tables = compressed;
        let built = build_parser(g, opts).unwrap();
        assert_eq!(built.build_stats.conflict_cells, usize::from(conflict));
        let schema: serde_json::Value = serde_json::from_str(&built.node_types_json).unwrap();
        let rows = schema.as_array().unwrap();
        assert!(
            !rows
                .iter()
                .any(|r| r["type"] == "group" || r["type"] == "atom")
        );
        let root = rows.iter().find(|r| r["type"] == "source_file").unwrap();
        let targets = if hidden {
            assert!(!rows.iter().any(|r| r["type"] == "_wrapped"));
            let value = rows.iter().find(|r| r["type"] == "_value").unwrap();
            assert_eq!(
                value["subtypes"],
                serde_json::json!([
                    {"type":"number","named":true},{"type":"word","named":true}
                ])
            );
            serde_json::json!([{"type":"_value","named":true}])
        } else {
            serde_json::json!([{"type":"number","named":true},{"type":"word","named":true}])
        };
        assert_eq!(
            root["fields"]["part"],
            serde_json::json!({"required":true,"multiple":false,"types":targets}),
            "{schema}"
        );
        assert_eq!(root["fields"]["tail"]["required"], true);
    }
    let source = serde_json::json!({
        "name":"inline_json","start_symbol":"source_file","inline":["bridge","prefix"],
        "rules":{
            "source_file":{"type":"SEQ","members":[
                {"type":"SYMBOL","name":"prefix"},{"type":"SYMBOL","name":"bridge"},
                {"type":"STRING","value":"!"}]},
            "prefix":{"type":"SEQ","members":[{"type":"STRING","value":"("},{"type":"STRING","value":")"}]},
            "bridge":{"type":"CHOICE","members":[{"type":"SYMBOL","name":"number"},{"type":"SYMBOL","name":"word"}]},
            "number":{"type":"PATTERN","value":"[0-9]+"},
            "word":{"type":"PATTERN","value":"[a-z]+"}
        }
    });
    let compiled = build_parser_from_json(source.to_string(), options.clone()).unwrap();
    let schema: serde_json::Value = serde_json::from_str(&compiled.node_types_json).unwrap();
    assert!(
        !schema
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["type"] == "bridge" || r["type"] == "prefix")
    );
}
