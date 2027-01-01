//! Native AdzeDocument JSON projection canaries.

#![cfg(all(test, feature = "pure-rust", feature = "serialization"))]

use adze::document::ADZE_DOCUMENT_JSON_SCHEMA;
use serde_json::Value;

#[test]
fn adze_document_json_schema_identifier_is_pinned() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    let document = grammar::parse_document("1+2")
        .expect("generated parse_document helper should return an AdzeDocument");
    let json = document.to_json_value();

    assert_eq!(
        ADZE_DOCUMENT_JSON_SCHEMA, "adze.document.v1",
        "schema-family changes must be deliberate because CLI/WASM consumers key off this identifier"
    );
    assert_eq!(
        json["schema"].as_str(),
        Some("adze.document.v1"),
        "document JSON should emit the pinned schema family"
    );
}

#[test]
fn parse_document_json_has_schema_and_tree_facts() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    let source = "1+2";
    let document = grammar::parse_document(source)
        .expect("generated parse_document helper should return an AdzeDocument");
    let json = document.to_json_value();

    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert_eq!(
        json["language"]["name"].as_str(),
        Some("fielded_precedence_typed_cst_contract")
    );
    assert_eq!(
        json["source"]["byte_len"].as_u64(),
        Some(source.len() as u64)
    );
    assert_eq!(json["metadata"]["error_count"].as_u64(), Some(0));
    assert!(json["diagnostics"].as_array().is_some_and(Vec::is_empty));
    assert!(json["ambiguities"].as_array().is_some_and(Vec::is_empty));

    let root = &json["tree"]["root"];
    let document_root = document.tree().root();
    assert_eq!(root["id"].as_u64(), Some(0));
    assert_eq!(root["kind"].as_str(), Some("source_file"));
    assert_eq!(root["grammar_kind"].as_str(), Some("source_file"));
    assert_eq!(root["has_alias"].as_bool(), Some(false));
    assert_eq!(root["flags"]["has_error"].as_bool(), Some(false));

    let add_node = find_document_node(document_root, "Expr_Add", 0, source.len())
        .expect("generic CST should contain the fielded add expression");
    let add = find_json_node(root, "Expr_Add", 0, source.len())
        .expect("document JSON should contain the fielded add expression");
    let children = add["children"]
        .as_array()
        .expect("fielded expression should serialize child edges");
    let fields = children
        .iter()
        .filter_map(|edge| edge["field_name"].as_str())
        .collect::<Vec<_>>();

    assert_eq!(fields, vec!["left", "operator", "right"]);
    assert!(
        children
            .iter()
            .all(|edge| edge["field_id"].as_u64().is_some()),
        "fielded edges should serialize public field IDs: {children:?}"
    );
    assert!(
        children
            .iter()
            .all(|edge| edge["node"]["id"].as_u64().is_some()),
        "fielded edges should serialize nested child nodes: {children:?}"
    );
    let native_edges = add_node.child_edges().collect::<Vec<_>>();
    assert_eq!(
        children.len(),
        native_edges.len(),
        "document JSON should serialize one edge per native child edge"
    );
    for (json_edge, native_edge) in children.iter().zip(native_edges) {
        let native_child = native_edge
            .child()
            .expect("native edge should resolve to a child node");
        assert_eq!(
            json_edge["child_index"].as_u64(),
            Some(native_edge.child_index() as u64)
        );
        assert_eq!(json_edge["field_name"].as_str(), native_edge.field_name());
        assert_eq!(
            json_edge["field_id"].as_u64(),
            native_edge.field_id().map(|field_id| field_id.get() as u64)
        );
        assert_eq!(
            json_edge["node"]["id"].as_u64(),
            Some(native_child.node_id().as_usize() as u64)
        );
        assert_eq!(json_edge["node"]["kind"].as_str(), native_child.kind_name());
    }

    insta::assert_snapshot!(
        "adze_document_json_fielded_precedence",
        serde_json::to_string_pretty(&json).expect("document JSON should render as pretty JSON")
    );
}

#[test]
fn parse_document_json_serializes_diagnostics_and_error_flags() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 +";
    let document = grammar::parse_document(source)
        .expect("generated parse_document helper should return partial parse facts");
    let json = document.to_json_value();

    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert!(
        json["metadata"]["error_count"].as_u64().unwrap_or(0) > 0,
        "diagnostic document JSON should preserve parser error count: {json:?}"
    );
    assert_eq!(
        json["tree"]["root"]["flags"]["has_error"].as_bool(),
        Some(true)
    );

    let diagnostics = json["diagnostics"]
        .as_array()
        .expect("diagnostic document should serialize diagnostics");
    let diagnostic = diagnostics
        .first()
        .expect("truncated expression should produce a serialized diagnostic");

    assert_eq!(diagnostic["start_byte"].as_u64(), Some(3));
    assert_eq!(diagnostic["end_byte"].as_u64(), Some(3));
    assert_eq!(diagnostic["point_range"]["start"]["row"].as_u64(), Some(0));
    assert_eq!(
        diagnostic["point_range"]["start"]["column"].as_u64(),
        Some(3)
    );
    assert!(
        diagnostic["expected"]
            .as_array()
            .expect("diagnostic should serialize expected tokens")
            .iter()
            .any(|value| value.as_str() == Some("number")),
        "diagnostic JSON should preserve generated expected-token names: {diagnostic:?}"
    );
    assert!(
        diagnostic["related_nodes"]
            .as_array()
            .expect("diagnostic should serialize related document nodes")
            .iter()
            .any(|value| value.as_u64().is_some()),
        "diagnostic JSON should preserve related node IDs: {diagnostic:?}"
    );
    assert!(
        diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains("expected one of:")),
        "diagnostic JSON should preserve the diagnostic summary: {diagnostic:?}"
    );

    insta::assert_snapshot!(
        "adze_document_json_diagnostic",
        serde_json::to_string_pretty(&json)
            .expect("diagnostic document JSON should render as pretty JSON")
    );
}

#[test]
fn parse_document_json_diagnostic_fields_match_native_diagnostic() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 + \u{03bb}";
    let document = grammar::parse_document(source)
        .expect("generated parse_document helper should return multibyte partial parse facts");
    let json = document.to_json_value();
    let native = document
        .diagnostics()
        .first()
        .expect("multibyte bad token should produce a native diagnostic");
    let diagnostic = json["diagnostics"]
        .as_array()
        .and_then(|diagnostics| diagnostics.first())
        .expect("multibyte bad token should serialize a diagnostic");

    let expected = diagnostic["expected"]
        .as_array()
        .expect("diagnostic JSON should serialize expected tokens")
        .iter()
        .map(|value| {
            value
                .as_str()
                .expect("expected token JSON values should be strings")
                .to_string()
        })
        .collect::<Vec<_>>();
    let related_nodes = diagnostic["related_nodes"]
        .as_array()
        .expect("diagnostic JSON should serialize related node IDs")
        .iter()
        .map(|value| {
            value
                .as_u64()
                .expect("related node JSON values should be numeric") as usize
        })
        .collect::<Vec<_>>();

    assert_eq!(
        diagnostic["start_byte"].as_u64(),
        Some(native.start_byte as u64)
    );
    assert_eq!(
        diagnostic["end_byte"].as_u64(),
        Some(native.end_byte as u64)
    );
    assert_eq!(diagnostic["found"].as_str(), native.found.as_deref());
    assert_eq!(expected, native.expected);
    assert_eq!(
        related_nodes,
        native
            .related_nodes
            .iter()
            .map(|node_id| node_id.as_usize())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        diagnostic["message"].as_str(),
        Some(native.message.as_str())
    );
    assert_eq!(
        diagnostic["point_range"]["start"]["row"].as_u64(),
        Some(native.point_range.start.row as u64)
    );
    assert_eq!(
        diagnostic["point_range"]["start"]["column"].as_u64(),
        Some(native.point_range.start.column as u64)
    );
    assert_eq!(
        diagnostic["point_range"]["end"]["row"].as_u64(),
        Some(native.point_range.end.row as u64)
    );
    assert_eq!(
        diagnostic["point_range"]["end"]["column"].as_u64(),
        Some(native.point_range.end.column as u64)
    );
}

#[test]
fn parse_document_json_serializes_multibyte_diagnostic_span() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 + \u{03bb}";
    let document = grammar::parse_document(source)
        .expect("generated parse_document helper should return multibyte partial parse facts");
    let json = document.to_json_value();

    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert_eq!(
        json["source"]["byte_len"].as_u64(),
        Some(source.len() as u64)
    );
    assert_eq!(
        json["tree"]["root"]["flags"]["has_error"].as_bool(),
        Some(true)
    );

    let diagnostic = json["diagnostics"]
        .as_array()
        .and_then(|diagnostics| diagnostics.first())
        .expect("multibyte bad token should serialize a diagnostic");
    assert_eq!(diagnostic["start_byte"].as_u64(), Some(4));
    assert_eq!(diagnostic["end_byte"].as_u64(), Some(6));
    assert_eq!(diagnostic["point_range"]["start"]["row"].as_u64(), Some(0));
    assert_eq!(
        diagnostic["point_range"]["start"]["column"].as_u64(),
        Some(4)
    );
    assert_eq!(diagnostic["point_range"]["end"]["row"].as_u64(), Some(0));
    assert_eq!(diagnostic["point_range"]["end"]["column"].as_u64(), Some(6));
    assert!(
        diagnostic["expected"]
            .as_array()
            .expect("diagnostic should serialize expected tokens")
            .iter()
            .any(|value| value.as_str() == Some("number")),
        "multibyte diagnostic JSON should preserve expected-token names: {diagnostic:?}"
    );

    let snapshot_json = serde_json::json!({
        "schema": json["schema"].clone(),
        "source": json["source"].clone(),
        "language": json["language"].clone(),
        "root_has_error": json["tree"]["root"]["flags"]["has_error"].clone(),
        "first_diagnostic": {
            "start_byte": diagnostic["start_byte"].clone(),
            "end_byte": diagnostic["end_byte"].clone(),
            "point_range": diagnostic["point_range"].clone(),
            "expected": diagnostic["expected"].clone(),
            "related_nodes": diagnostic["related_nodes"].clone(),
        },
    });

    insta::assert_snapshot!(
        "adze_document_json_multibyte_diagnostic",
        serde_json::to_string_pretty(&snapshot_json)
            .expect("multibyte diagnostic JSON summary should render as pretty JSON")
    );
}

#[test]
fn parse_document_json_serializes_multiline_diagnostic_point_range() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 +\n@";
    let document = grammar::parse_document(source)
        .expect("generated parse_document helper should return multiline partial parse facts");
    let json = document.to_json_value();

    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert_eq!(
        json["source"]["byte_len"].as_u64(),
        Some(source.len() as u64)
    );
    assert_eq!(
        json["tree"]["root"]["flags"]["has_error"].as_bool(),
        Some(true)
    );

    let diagnostic = json["diagnostics"]
        .as_array()
        .and_then(|diagnostics| diagnostics.first())
        .expect("multiline bad token should serialize a diagnostic");
    assert_eq!(diagnostic["start_byte"].as_u64(), Some(4));
    assert_eq!(diagnostic["end_byte"].as_u64(), Some(5));
    assert_eq!(diagnostic["point_range"]["start"]["row"].as_u64(), Some(1));
    assert_eq!(
        diagnostic["point_range"]["start"]["column"].as_u64(),
        Some(0)
    );
    assert_eq!(diagnostic["point_range"]["end"]["row"].as_u64(), Some(1));
    assert_eq!(diagnostic["point_range"]["end"]["column"].as_u64(), Some(1));
    assert!(
        diagnostic["expected"]
            .as_array()
            .expect("diagnostic should serialize expected tokens")
            .iter()
            .any(|value| value.as_str() == Some("number")),
        "multiline diagnostic JSON should preserve expected-token names: {diagnostic:?}"
    );

    let snapshot_json = serde_json::json!({
        "schema": json["schema"].clone(),
        "source": json["source"].clone(),
        "language": json["language"].clone(),
        "root_has_error": json["tree"]["root"]["flags"]["has_error"].clone(),
        "first_diagnostic": {
            "start_byte": diagnostic["start_byte"].clone(),
            "end_byte": diagnostic["end_byte"].clone(),
            "point_range": diagnostic["point_range"].clone(),
            "expected": diagnostic["expected"].clone(),
            "related_nodes": diagnostic["related_nodes"].clone(),
        },
    });

    insta::assert_snapshot!(
        "adze_document_json_multiline_diagnostic",
        serde_json::to_string_pretty(&snapshot_json)
            .expect("multiline diagnostic JSON summary should render as pretty JSON")
    );
}

#[test]
#[cfg(feature = "glr")]
fn parse_document_json_serializes_glr_ambiguity_summary() {
    use adze_example::ambiguous_expr::grammar;

    let source = "1 + 2 + 3";
    let document = grammar::parse_document(source)
        .expect("generated parse_document helper should return an ambiguous AdzeDocument");
    let json = document.to_json_value();

    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert!(json["diagnostics"].as_array().is_some_and(Vec::is_empty));
    assert_eq!(
        json["tree"]["root"]["flags"]["has_error"].as_bool(),
        Some(false)
    );

    let ambiguities = json["ambiguities"]
        .as_array()
        .expect("document JSON should serialize ambiguity summaries");
    assert_eq!(
        ambiguities.len(),
        1,
        "ambiguous expression should serialize exactly one summary: {ambiguities:?}"
    );

    let ambiguity = &ambiguities[0];
    assert_eq!(ambiguity["span"]["start_byte"].as_u64(), Some(0));
    assert_eq!(
        ambiguity["span"]["end_byte"].as_u64(),
        Some(source.len() as u64)
    );
    assert_eq!(
        ambiguity["selection_reason"].as_str(),
        Some("StableStructuralTieBreak")
    );

    let selected = ambiguity["selected"]
        .as_u64()
        .expect("ambiguity JSON should identify the selected alternative");
    let alternatives = ambiguity["alternatives"]
        .as_array()
        .expect("ambiguity JSON should serialize retained alternatives");
    assert_eq!(
        alternatives.len(),
        2,
        "ambiguity JSON should retain exactly the two distinct parses of 1 + 2 + 3 with exact duplicates removed: {alternatives:?}"
    );
    assert_eq!(
        alternatives[0]["index"].as_u64(),
        Some(0),
        "canonical alternatives should be re-indexed from zero: {alternatives:?}"
    );
    assert_eq!(
        alternatives[1]["index"].as_u64(),
        Some(1),
        "canonical alternatives should be re-indexed from zero: {alternatives:?}"
    );

    let selected_alternative = alternatives
        .iter()
        .find(|alternative| alternative["index"].as_u64() == Some(selected))
        .expect("selected ambiguity alternative should be present in JSON");
    assert_eq!(selected_alternative["span"]["start_byte"].as_u64(), Some(0));
    assert_eq!(
        selected_alternative["span"]["end_byte"].as_u64(),
        Some(source.len() as u64)
    );
    assert!(selected_alternative["root_symbol"].as_u64().is_some());
    assert_eq!(selected_alternative["in_error"].as_bool(), Some(false));
    assert!(
        selected_alternative["node_count"]
            .as_u64()
            .is_some_and(|count| count > 0),
        "selected alternative should preserve a structural node count: {selected_alternative:?}"
    );

    let mut snapshot_json = json;
    snapshot_json["ambiguities"][0]["selected"] = Value::String("<selected>".to_string());

    insta::assert_snapshot!(
        "adze_document_json_ambiguity",
        serde_json::to_string_pretty(&snapshot_json)
            .expect("ambiguous document JSON should render as pretty JSON")
    );
}

#[test]
#[cfg(feature = "glr")]
fn test_document_json_ambiguity_repeated_parses_remain_deterministic() {
    use adze_example::ambiguous_expr::grammar;

    let first = grammar::parse_document("1 + 2 + 3")
        .expect("generated parse_document helper should return an ambiguous AdzeDocument");
    let first_rendered = serde_json::to_string(&first.to_json_value())
        .expect("ambiguous document JSON should render");

    for _ in 0..24 {
        let document = grammar::parse_document("1 + 2 + 3")
            .expect("generated parse_document helper should return an ambiguous AdzeDocument");
        let rendered = serde_json::to_string(&document.to_json_value())
            .expect("ambiguous document JSON should render");
        assert_eq!(
            rendered, first_rendered,
            "repeated parses in one process should serialize byte-identical document JSON"
        );
    }

    let ambiguities = first.ambiguities();
    assert_eq!(
        ambiguities.len(),
        1,
        "ambiguous expression should retain exactly one native ambiguity summary"
    );
    assert_eq!(
        ambiguities[0].alternatives.len(),
        2,
        "native ambiguity summary should retain exactly the two distinct parses"
    );
    let selected = ambiguities[0]
        .selected
        .expect("native ambiguity summary should identify the selected alternative");
    assert!(
        ambiguities[0]
            .alternatives
            .iter()
            .any(|alternative| alternative.index == selected),
        "selected index should point at a canonical alternative: {ambiguities:?}"
    );
}

#[test]
fn test_document_status_clean_parse_is_complete() {
    use adze::document::ParseOutcome;
    use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

    let document = grammar::parse_document("1+2").expect("clean document should parse");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.outcome().as_str(), "complete");
    assert!(document.diagnostics().is_empty());

    let ast: Expr = document
        .ast()
        .expect("complete documents should extract a typed AST");
    assert_eq!(
        ast,
        grammar::parse("1+2").expect("typed parse should succeed")
    );

    let json = document.to_json_value();
    assert_eq!(json["metadata"]["outcome"].as_str(), Some("complete"));
}

#[test]
fn test_document_status_recovered_parse_is_recovered_and_ast_returns_diagnostics() {
    use adze::document::ParseOutcome;
    use adze_example::object_like_contract::grammar::{self, Object};

    // Trailing comma: the object tree is retained with a missing value, so
    // the document is recovered rather than failed.
    let document =
        grammar::parse_document("{ answer: 42, }").expect("recovered document should parse");
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    assert!(!document.diagnostics().is_empty());
    assert!(document.tree().has_errors());

    let errors = document
        .ast::<Object>()
        .expect_err("recovered documents must not extract as if clean");
    assert!(
        !errors.is_empty(),
        "recovered ast() should return the structured diagnostics"
    );

    let json = document.to_json_value();
    assert_eq!(json["metadata"]["outcome"].as_str(), Some("recovered"));
}

#[test]
fn test_document_status_unfinished_input_is_recovered_and_ast_returns_diagnostics() {
    use adze::document::ParseOutcome;
    use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

    // "1 +" keeps the first operand. Empty input has nothing to keep.
    for (source, outcome) in [("1 +", ParseOutcome::Recovered), ("", ParseOutcome::Failed)] {
        let document = grammar::parse_document(source).expect("invalid input has a document");
        assert_eq!(document.outcome(), outcome, "{source:?}");
        assert!(!document.diagnostics().is_empty());

        let errors = document
            .ast::<Expr>()
            .expect_err("invalid documents must not extract as if clean");
        assert!(!errors.is_empty());
    }
}

#[test]
#[cfg(feature = "glr")]
fn test_document_status_failed_parse_is_failed_without_trustworthy_tree() {
    use adze::document::ParseOutcome;
    use adze_example::ambiguous_expr::grammar;

    let document =
        grammar::parse_document("@@@").expect("severe GLR failure should still produce a document");
    assert_eq!(
        document.outcome(),
        ParseOutcome::Failed,
        "a synthetic error root must not masquerade as recovery: {:?}",
        document.diagnostics()
    );
    assert!(!document.diagnostics().is_empty());

    let json = document.to_json_value();
    assert_eq!(json["metadata"]["outcome"].as_str(), Some("failed"));
}

#[test]
#[cfg(feature = "glr")]
fn test_document_status_clean_glr_parse_is_complete() {
    use adze::document::ParseOutcome;
    use adze_example::ambiguous_expr::grammar;

    let document = grammar::parse_document("1 + 2 + 3").expect("clean GLR document");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
}

#[test]
fn parse_document_json_identity_named_flags_match_native_identity() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    let document = grammar::parse_document("1+2")
        .expect("generated parse_document helper should return an AdzeDocument");
    let json = document.to_json_value();

    // Walk native and JSON trees in lockstep: every node's JSON identity
    // must carry the same visible/grammar named facts as NodeIdentity.
    let mut native_stack = vec![document.tree().root()];
    let mut json_stack = vec![&json["tree"]["root"]];
    let mut saw_anonymous = false;
    while let (Some(native), Some(json_node)) = (native_stack.pop(), json_stack.pop()) {
        let identity = native.identity();
        assert_eq!(
            json_node["visible_is_named"].as_bool(),
            Some(identity.visible_is_named()),
            "JSON visible_is_named should match native identity for {:?}",
            identity.visible_name()
        );
        assert_eq!(
            json_node["grammar_is_named"].as_bool(),
            Some(identity.grammar_is_named()),
            "JSON grammar_is_named should match native identity for {:?}",
            identity.grammar_name()
        );
        saw_anonymous |= !identity.visible_is_named();
        let json_children = json_node["children"]
            .as_array()
            .expect("document JSON nodes should serialize child edges");
        assert_eq!(json_children.len(), native.child_count());
        for (index, edge) in json_children.iter().enumerate() {
            native_stack.push(
                native
                    .child(index)
                    .expect("native child should resolve for JSON edge"),
            );
            json_stack.push(&edge["node"]);
        }
    }
    assert!(
        saw_anonymous,
        "fixture should include an anonymous node so the false case is exercised"
    );
}

#[test]
#[cfg(feature = "ts-compat")]
fn parse_document_json_emits_alias_visible_kind_distinct_from_grammar_kind() {
    use adze::parser_v4::Parser as CoreParser;

    let lang = arithmetic_with_expression_child_alias("binary_expression");
    let expression_symbol = symbol_named(&lang, "expression");
    let alias_symbol = symbol_named(&lang, "binary_expression");
    let mut parser = CoreParser::new(lang.grammar.clone(), lang.table.clone(), lang.name.clone());

    let document = parser
        .parse_document("1-2")
        .expect("document parse should succeed");
    let json = document.to_json_value();

    let root = &json["tree"]["root"];
    assert_eq!(root["kind"].as_str(), Some("source_file"));
    assert_eq!(root["has_alias"].as_bool(), Some(false));

    let edges = root["children"]
        .as_array()
        .expect("root should serialize child edges");
    assert_eq!(edges.len(), 1, "root should have one child edge: {root}");
    let aliased = &edges[0]["node"];
    assert_eq!(
        aliased["kind"].as_str(),
        Some("binary_expression"),
        "JSON kind must be the alias-visible name, not the grammar name"
    );
    assert_eq!(
        aliased["kind_id"].as_u64(),
        Some(u64::from(alias_symbol.0)),
        "JSON kind_id must be the alias symbol id"
    );
    assert_eq!(
        aliased["grammar_kind"].as_str(),
        Some("expression"),
        "JSON grammar_kind must retain the raw grammar name"
    );
    assert_eq!(
        aliased["grammar_id"].as_u64(),
        Some(u64::from(expression_symbol.0)),
        "JSON grammar_id must retain the raw grammar symbol id"
    );
    assert_eq!(
        aliased["alias_symbol_id"].as_u64(),
        Some(u64::from(alias_symbol.0))
    );
    assert_eq!(aliased["has_alias"].as_bool(), Some(true));

    // The JSON identity must agree with the native document identity.
    let native = document
        .tree()
        .root()
        .child(0)
        .expect("native root should expose the aliased child");
    let identity = native.identity();
    assert_eq!(identity.visible_name(), Some("binary_expression"));
    assert_eq!(identity.grammar_name(), Some("expression"));
    assert_eq!(
        aliased["kind"].as_str(),
        identity.visible_name(),
        "JSON kind must match native visible identity"
    );
    assert_eq!(
        aliased["grammar_kind"].as_str(),
        identity.grammar_name(),
        "JSON grammar_kind must match native grammar identity"
    );
}

#[cfg(feature = "ts-compat")]
fn symbol_named(lang: &adze::ts_compat::Language, name: &str) -> adze::adze_ir::SymbolId {
    let index = lang
        .table
        .symbol_metadata
        .iter()
        .position(|metadata| metadata.name == name)
        .unwrap_or_else(|| panic!("arithmetic fixture should expose '{name}' symbol metadata"));
    lang.table.symbol_metadata[index].symbol_id
}

#[cfg(feature = "ts-compat")]
fn arithmetic_with_expression_child_alias(
    alias_name: &str,
) -> std::sync::Arc<adze::ts_compat::Language> {
    use adze::{adze_glr_core::SymbolMetadata, adze_ir::SymbolId};

    let mut lang = (*adze_example::ts_langs::arithmetic()).clone();
    let source_file = symbol_named(&lang, "source_file");
    let alias_symbol = SymbolId(lang.table.symbol_metadata.len() as u16);

    lang.table.symbol_metadata.push(SymbolMetadata {
        name: alias_name.to_string(),
        is_visible: true,
        is_named: true,
        is_supertype: false,
        is_terminal: false,
        is_extra: false,
        is_fragile: false,
        symbol_id: alias_symbol,
    });
    lang.table.symbol_count = lang
        .table
        .symbol_count
        .max(lang.table.symbol_metadata.len());
    let symbols = lang.table.symbol_metadata.len();
    lang.table.index_to_symbol.resize(symbols, SymbolId(0));
    lang.table.index_to_symbol[alias_symbol.0 as usize] = alias_symbol;

    let source_file_rule = lang
        .table
        .rules
        .iter()
        .position(|rule| rule.lhs == source_file && rule.rhs_len == 1)
        .expect("arithmetic fixture should reduce source_file from expression");
    lang.table
        .alias_sequences
        .resize_with(source_file_rule + 1, Vec::new);
    lang.table.alias_sequences[source_file_rule] = vec![Some(alias_symbol)];

    std::sync::Arc::new(lang)
}

#[test]
fn to_json_string_matches_value_rendering_on_shallow_documents() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar as fielded;
    use adze_example::typed_ast_contract::grammar as typed;

    // Byte-equality oracle: the iterative renderer must match the
    // established `serde_json::to_string(&to_json_value())` bytes exactly.
    let fielded_doc = fielded::parse_document("1+2").expect("fielded shallow document");
    assert_eq!(
        fielded_doc.to_json_string(),
        serde_json::to_string(&fielded_doc.to_json_value()).expect("shallow value rendering"),
        "iterative rendering must preserve shallow byte output"
    );
    let diagnostic_doc =
        typed::parse_document("1 + \u{03bb}").expect("diagnostic shallow document");
    assert_eq!(
        diagnostic_doc.to_json_string(),
        serde_json::to_string(&diagnostic_doc.to_json_value()).expect("shallow value rendering"),
        "iterative rendering must preserve diagnostics and shallow byte output"
    );
    let typed_doc = typed::parse_document("1+2+3").expect("typed shallow document");
    assert_eq!(
        typed_doc.to_json_string(),
        serde_json::to_string(&typed_doc.to_json_value()).expect("shallow value rendering"),
        "iterative rendering must preserve nested shallow byte output"
    );
}

#[test]
#[cfg(feature = "glr")]
fn to_json_string_matches_value_rendering_on_ambiguous_document() {
    use adze_example::ambiguous_expr::grammar;

    let document = grammar::parse_document("1 + 2 + 3").expect("ambiguous shallow document");
    assert_eq!(
        document.to_json_string(),
        serde_json::to_string(&document.to_json_value()).expect("shallow value rendering"),
        "iterative rendering must preserve ambiguity summaries and shallow byte output"
    );
}

#[test]
fn to_json_string_renders_3000_term_document_without_recursion() {
    use adze_example::typed_ast_contract::grammar;

    // 3000 left-associated terms nest thousands of levels deep. Building,
    // rendering, or dropping a `serde_json::Value` for this document
    // overflows the stack (witnessed as STATUS_STACK_OVERFLOW on the old
    // `to_string(&to_json_value())` path); `to_json_string` must not.
    let source = vec!["1"; 3000].join("+");
    let document = grammar::parse_document(&source).expect("deep document should parse");

    let mut node_count = 0usize;
    let mut stack = vec![document.tree().root()];
    while let Some(node) = stack.pop() {
        node_count += 1;
        for edge in node.child_edges() {
            if let Some(child) = edge.child() {
                stack.push(child);
            }
        }
    }
    assert!(
        node_count > 3000,
        "deep witness should contain many nodes: {node_count}"
    );

    let rendered = document.to_json_string();
    assert!(
        rendered.starts_with("{\"schema\":\"adze.document.v1\",\"source\":{\"byte_len\":"),
        "deep rendering should start with the document envelope: {:.80}",
        rendered
    );
    assert_eq!(
        rendered.matches("\"children\":[").count(),
        node_count,
        "every node should render exactly one children array"
    );
    assert_eq!(
        rendered.matches("\"text\":\"1\"").count(),
        3000,
        "every one of the 3000 terms should render as a leaf"
    );
    assert!(
        rendered.ends_with("}}"),
        "deep rendering should close the document envelope"
    );
    assert!(
        rendered.len() > source.len() * 10,
        "deep rendering should be complete"
    );
}

fn find_json_node<'a>(
    node: &'a Value,
    kind: &str,
    start_byte: usize,
    end_byte: usize,
) -> Option<&'a Value> {
    if node["kind"].as_str() == Some(kind)
        && node["range"]["start_byte"].as_u64() == Some(start_byte as u64)
        && node["range"]["end_byte"].as_u64() == Some(end_byte as u64)
    {
        return Some(node);
    }

    for edge in node["children"].as_array()? {
        if let Some(found) = find_json_node(&edge["node"], kind, start_byte, end_byte) {
            return Some(found);
        }
    }

    None
}

fn find_document_node<'doc>(
    node: adze::document::AdzeNode<'doc>,
    kind: &str,
    start_byte: usize,
    end_byte: usize,
) -> Option<adze::document::AdzeNode<'doc>> {
    if node.kind_name() == Some(kind) && node.byte_range() == (start_byte..end_byte) {
        return Some(node);
    }

    for child_index in 0..node.child_count() {
        let child = node.child(child_index)?;
        if let Some(found) = find_document_node(child, kind, start_byte, end_byte) {
            return Some(found);
        }
    }

    None
}

#[test]
fn validate_children_skips_error_nodes_in_recovered_documents() {
    use adze::document::ChildValidationError;
    use adze_example::arithmetic::grammar as arithmetic;
    use adze_example::typed_ast_contract::grammar as typed;

    // Error nodes are recovery artifacts with a synthetic kind, not RHS
    // children: recovered documents whose real children are granted must
    // validate, and failed documents must name the genuinely missing
    // required child instead of the synthetic error kind.
    for src in ["1 +", "1 2", "- 1"] {
        let doc = arithmetic::parse_document(src).unwrap();
        assert_eq!(
            doc.validate_children(),
            Ok(()),
            "recovered arithmetic {src:?} should not blame error nodes"
        );
    }
    for src in ["1++2", "1 + (2"] {
        let doc = typed::parse_document(src).unwrap();
        assert_eq!(
            doc.validate_children(),
            Ok(()),
            "recovered typed {src:?} should not blame error nodes"
        );
    }
    let failed = arithmetic::parse_document("1 -").unwrap();
    assert!(
        matches!(
            failed.validate_children(),
            Err(ChildValidationError::MissingRequiredChild { .. })
        ),
        "failed document should report the missing child, got {:?}",
        failed.validate_children()
    );
    assert!(
        !matches!(
            failed.validate_children(),
            Err(ChildValidationError::ChildNotGranted { .. })
        ),
        "synthetic error kind must never be reported as an ungranted child"
    );
}

#[test]
fn to_json_string_matches_value_rendering_on_unicode_documents() {
    use adze_example::typed_ast_contract::grammar as typed;

    for src in ["1+\u{1f600}", "1 + \u{3bb}", "  1", "1 + 2 "] {
        let doc = typed::parse_document(src).unwrap();
        assert_eq!(
            doc.to_json_string(),
            serde_json::to_string(&doc.to_json_value()).unwrap(),
            "iterative rendering must match value rendering for {src:?}"
        );
    }
}
