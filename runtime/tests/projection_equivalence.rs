//! Projection equivalence canaries for the GLR toolkit productization lane.
//!
//! These tests keep the API-foundation rule concrete: `AdzeDocument` is the
//! parse truth, and typed AST, typed CST, JSON, diagnostics, and Tree-sitter
//! compatibility should agree with document facts instead of constructing
//! separate parse-shaped products.
//!
//! The fixture manifest in `projection_equivalence/facts.rs` covers the generated
//! arithmetic, object, optional, ambiguity, newline, recovery, comment, scanner and
//! conversion cases.
//! A manual arithmetic table supplies the production alias. The generated
//! examples do not provide one. Tree-sitter sees only the selected tree.
//! `facts::MATRIX` records this suite's test names, external proof and
//! unsupported projections by fixture family. `matrix_names_every_test_and_every_gap`
//! checks both this file and the trivia module even on reduced builds.
//! Enable `query` to compare captures, including repeated fields across extras.
//! Independent upstream parsing lives in `upstream_query_independent_matrix`.

#![cfg(all(
    test,
    feature = "pure-rust",
    feature = "ts-compat",
    feature = "serialization"
))]

use adze::{
    adze_ir::RuleId,
    document::{ADZE_DOCUMENT_JSON_SCHEMA, AdzeNode, SyntaxNode},
    parser_v4::Parser as CoreParser,
    ts_compat::{Language, Node as TsNode, Tree},
};
use serde_json::{Value, json};
use std::sync::Arc;

#[path = "support/shown_children.rs"]
mod shown_children;
use shown_children::shown_children;

#[path = "projection_equivalence/facts.rs"]
mod facts;

#[cfg(feature = "query")]
#[path = "projection_equivalence/trivia.rs"]
mod trivia;

#[test]
fn generated_document_ast_cst_and_json_projections_agree() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

    let source = "1+2*3";
    let parsed = grammar::parse(source).expect("typed AST parse should succeed");
    let document = grammar::parse_document(source)
        .expect("parse_document should return the canonical AdzeDocument");

    let document_ast: Expr = document
        .ast()
        .expect("document-backed typed AST projection should succeed");
    assert_eq!(
        document_ast, parsed,
        "parse() and parse_document().ast() should select the same typed AST"
    );

    let syntax_root = grammar::syntax::source_file(&document)
        .expect("generated typed CST root should cast from the document root");
    let root = document.tree().root();
    assert_eq!(syntax_root.node_id(), root.node_id());
    assert_eq!(syntax_root.text(), Some(source));
    assert_eq!(syntax_root.kind_name(), root.kind_name());

    let add_node =
        find_node(root, "Expr_Add", source).expect("generic CST should contain the add node");
    let add = grammar::syntax::ExprAdd::cast(&document, add_node.node_id())
        .expect("typed CST add wrapper should cast from the same document node");
    assert_same_node(add, add_node);

    let left = add.left().expect("typed CST should expose left field");
    let operator = add
        .operator()
        .expect("typed CST should expose operator field");
    let right = add.right().expect("typed CST should expose right field");
    let generic_left = add_node
        .edge_by_field_name("left")
        .and_then(|edge| edge.child())
        .expect("generic document should expose left field edge");
    let generic_operator = add_node
        .edge_by_field_name("operator")
        .and_then(|edge| edge.child())
        .expect("generic document should expose operator field edge");
    let generic_right = add_node
        .edge_by_field_name("right")
        .and_then(|edge| edge.child())
        .expect("generic document should expose right field edge");
    assert_same_node(left, generic_left);
    assert_same_node(operator, generic_operator);
    assert_same_node(right, generic_right);
    assert_eq!(left.text(), Some("1"));
    assert_eq!(operator.text(), Some("+"));
    assert_eq!(right.text(), Some("2*3"));

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert_eq!(
        json["diagnostics"].as_array().map(Vec::len),
        Some(document.diagnostics().len())
    );
    facts::PRECEDENCE.check(source, &document, &json, grammar::language());
    let mul_node = generic_right.child(0).unwrap();
    let mul = grammar::syntax::ExprMul::cast(&document, mul_node.node_id()).unwrap();
    assert_same_node(mul.left().unwrap(), mul_node.child(0).unwrap());
    assert_same_node(mul.operator().unwrap(), mul_node.child(1).unwrap());
    assert_same_node(mul.right().unwrap(), mul_node.child(2).unwrap());
    let product = Expr::Mul {
        left: Box::new(Expr::Number(2)),
        operator: (),
        right: Box::new(Expr::Number(3)),
    };
    let operand = document.ast_from_node::<Expr>(right.node_id()).unwrap();
    assert_eq!(operand.value(), &product);
    assert_eq!(
        operand.provenance(),
        &adze::document::Provenance::Node(right.node_id())
    );
    assert_eq!(
        parsed,
        Expr::Add {
            left: Box::new(Expr::Number(1)),
            operator: (),
            right: Box::new(product),
        }
    );
}

#[test]
fn tree_sitter_projection_matches_document_selected_tree() {
    let lang = fielded_arithmetic_language();
    let mut parser = CoreParser::new(lang.grammar.clone(), lang.table.clone(), lang.name.clone());

    let source = "1-2";
    let document = parser
        .parse_document(source)
        .expect("core parser should return an AdzeDocument");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_eq!(ts_tree.error_count(), document.metadata().error_count);
    assert_ts_node_matches_document(
        document.tree().root(),
        ts_tree.root_node(),
        source.as_bytes(),
    );
    assert_eq!(
        ts_tree.root_node().to_sexp(),
        "(source_file (expression left: (expression (number)) right: (expression (number))))",
        "Tree-sitter S-expression should be a selected-tree projection over document edges"
    );
}

#[test]
fn alias_changes_operator_identity_without_moving_its_field() {
    use adze::adze_ir::SymbolId;

    // Give the subtraction production's anonymous '-' a named visible alias.
    let mut language = fielded_arithmetic_language();
    let table = &mut Arc::make_mut(&mut language).table;
    let alias = SymbolId(u16::try_from(table.symbol_metadata.len()).unwrap());
    let mut minus = table.symbol_metadata[3].clone();
    minus.name = "minus".into();
    minus.is_named = true;
    minus.symbol_id = alias;
    table.symbol_metadata.push(minus);
    table.symbol_count = table.symbol_metadata.len();
    table.index_to_symbol.push(alias);
    table.alias_sequences.resize(3, vec![]);
    table.alias_sequences[2] = vec![None, Some(alias), None];

    let mut parser = CoreParser::new(
        language.grammar.clone(),
        language.table.clone(),
        language.name.clone(),
    );
    let document = parser.parse_document("1-2").unwrap();
    let root = document.tree().root();
    let operator = root.child(0).unwrap().child(1).unwrap();
    let identity = operator.identity();
    assert_eq!(operator.field_name(), Some("operator"));
    assert_eq!(operator.field_id().unwrap().get(), 2);
    assert_eq!(operator.byte_range(), 1..2);
    assert_eq!(identity.visible_name(), Some("minus"));
    assert_eq!(identity.grammar_name(), Some("-"));
    assert_eq!(identity.grammar_id(), SymbolId(3));
    assert_eq!(identity.alias_symbol_id(), Some(alias));
    assert_eq!(identity.visible_id(), alias);
    assert!(identity.has_alias() && identity.visible_is_named() && !identity.grammar_is_named());
    let ts = Tree::from_document(language, &document);
    assert_json_node_matches_document(root, &document.to_json_value()["tree"]["root"]);
    assert_ts_node_matches_document(root, ts.root_node(), b"1-2");
    assert_eq!(
        ts.root_node().to_sexp(),
        "(source_file (expression left: (expression (number)) operator: (minus) right: (expression (number))))"
    );
}

#[test]
fn diagnostic_document_and_json_projection_agree_for_recovered_input() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 +";
    let document = grammar::parse_document(source)
        .expect("parse_document should preserve partial facts for bad input");
    let parse_errors = grammar::parse(source).expect_err("strict typed parse should reject input");
    let json = document.to_json_value();

    assert_eq!(parse_errors.len(), 1);
    assert_eq!(parse_errors[0].byte_span(), 3..3);
    assert_eq!(parse_errors[0].expected, ["number"]);
    facts::UNFINISHED.check(source, &document, &json, grammar::language());
}

#[test]
fn recognized_token_error_is_on_the_second_plus() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 ++2";
    let errors = grammar::parse(source).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].byte_span(), 3..4);
    assert_eq!(errors[0].expected, ["number"]);
    let document = grammar::parse_document(source).unwrap();
    assert!(document.ast::<grammar::Expr>().is_err());
    let json = document.to_json_value();
    facts::RECOGNIZED.check(source, &document, &json, grammar::language());
}

#[test]
fn multibyte_comment_and_line_break_are_separate_extras() {
    use adze_example::native_extra_provenance_1191::grammar;

    let source = "#λ\n42";
    let document = grammar::parse_document(source).unwrap();
    let expected = grammar::Number { value: 42 };
    assert_eq!(grammar::parse(source).unwrap(), expected);
    assert_eq!(document.ast::<grammar::Number>().unwrap(), expected);
    facts::COMMENT.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
}

#[test]
fn object_fields_share_the_declared_key_and_value() {
    use adze_example::object_like_contract::grammar;

    let source = "{k:4}";
    let document = grammar::parse_document(source).unwrap();
    facts::OBJECT.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    let object = document.tree().root().child(0).unwrap();
    let syntax = grammar::syntax::Object::cast(&document, object.node_id()).unwrap();
    assert_same_node(syntax.key().unwrap(), object.child(1).unwrap());
    assert_same_node(syntax.value().unwrap(), object.child(3).unwrap());
    for ast in [
        grammar::parse(source).unwrap(),
        document.ast::<grammar::Object>().unwrap(),
    ] {
        assert_eq!((ast.key.as_str(), ast.value), ("k", 4));
    }
}

#[test]
fn optional_fields_distinguish_outer_and_nested_numbers() {
    use adze_example::optionals::grammar;

    let source = "1_2.";
    let document = grammar::parse_document(source).unwrap();
    facts::OPTIONAL.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    let owner = document.tree().root().child(0).unwrap();
    let syntax = grammar::syntax::Language::cast(&document, owner.node_id()).unwrap();
    assert_same_node(syntax.v().unwrap(), owner.child(0).unwrap());
    let nested = owner.child(2).unwrap();
    assert_same_node(syntax.t().unwrap(), nested);
    assert_same_node(syntax.t().unwrap().v().unwrap(), nested.child(0).unwrap());
    for ast in [
        grammar::parse(source).unwrap(),
        document.ast::<grammar::Language>().unwrap(),
    ] {
        assert_eq!(ast.v, Some(1));
        assert_eq!(ast.t.value.unwrap().v, 2);
        assert_eq!(ast.t.span, (2, 3));
        assert_eq!(ast._d, Some(()));
    }
    let absent = grammar::parse_document("_").unwrap();
    for ast in [
        grammar::parse("_").unwrap(),
        absent.ast::<grammar::Language>().unwrap(),
    ] {
        assert!(ast.v.is_none() && ast.t.value.is_none() && ast._d.is_none());
        assert_eq!(ast.t.span, (1, 1));
    }
    let owner = absent.tree().root().child(0).unwrap();
    let syntax = grammar::syntax::Language::cast(&absent, owner.node_id()).unwrap();
    assert!(syntax.v().is_none() && syntax.t().is_none() && syntax.d().is_none());
    assert_eq!(syntax.s().unwrap().text(), Some("_"));
}

#[test]
fn delimited_field_repeats_across_a_line_break() {
    use adze_example::csv_list::grammar;

    let source = "a,\nb";
    let document = grammar::parse_document(source).unwrap();
    facts::DELIMITED.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    let list = document.tree().root().child(0).unwrap();
    let syntax = grammar::syntax::CsvList::cast(&document, list.node_id()).unwrap();
    let items = syntax.items();
    assert_eq!(items.len(), 2);
    for (item, child) in items.into_iter().zip([0, 3]) {
        assert_same_node(item, list.child(child).unwrap());
    }
    for ast in [
        grammar::parse(source).unwrap(),
        document.ast::<grammar::CsvList>().unwrap(),
    ] {
        assert_eq!(ast.items.span, (0, 4));
        let items: Vec<_> = ast
            .items
            .value
            .iter()
            .map(|item| (item.value.as_str(), item.span))
            .collect();
        assert_eq!(items, [("a", (0, 1)), ("b", (3, 4))]);
    }
}

#[test]
fn scanner_tokens_keep_their_fields_and_empty_ranges() {
    use adze_example::scanned_outline::grammar;

    let source = "ab\n  c\n";
    let document = grammar::parse_document(source).unwrap();
    facts::SCANNED.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    let section = document.tree().root().child(0).unwrap();
    let syntax = grammar::syntax::Section::cast(&document, section.node_id()).unwrap();
    assert_same_node(syntax.line().unwrap(), section.child(1).unwrap());
    assert_same_node(syntax.open().unwrap(), section.child(2).unwrap());
    assert_same_node(syntax.close().unwrap(), section.child(7).unwrap());
    let expected = grammar::Section {
        title: "ab".into(),
        line: grammar::Newline,
        open: grammar::Indent,
        item: "c".into(),
        end: grammar::Newline,
        close: grammar::Dedent,
    };
    assert_eq!(grammar::parse(source).unwrap(), expected);
    assert_eq!(document.ast::<grammar::Section>().unwrap(), expected);

    #[cfg(feature = "query")]
    {
        let pattern = "(Section open: (Indent) @open close: (Dedent) @close)";
        let query = adze::query::compile_query_for_document(pattern, &document).unwrap();
        let matches = query.matches_document(&document).unwrap();
        assert_eq!(matches.len(), 1);
        let captured: Vec<_> = matches[0].captures.iter().map(|c| c.node_id).collect();
        assert_eq!(
            captured,
            [2, 7].map(|index| section.child(index).unwrap().node_id())
        );
    }
}

#[test]
fn repeated_and_post_failure_parses_project_identically() {
    use adze_example::csv_list::grammar;

    let source = "a,\nb";
    let first = grammar::parse_document(source).unwrap().to_json_string();
    assert_eq!(
        grammar::parse_document(source).unwrap().to_json_string(),
        first,
        "a second parse of the same source"
    );
    // A failed parse in between must leave nothing behind.
    let failed = grammar::parse_document("a,,").unwrap();
    assert_ne!(failed.outcome(), adze::document::ParseOutcome::Complete);
    assert!(grammar::parse("a,,").is_err());
    let after = grammar::parse_document(source).unwrap();
    assert_eq!(after.to_json_string(), first, "a parse after a failure");
    facts::DELIMITED.check(source, &after, &after.to_json_value(), grammar::language());
}

#[cfg(feature = "query")]
#[test]
fn query_captures_name_the_same_document_nodes() {
    use adze::query::compile_query_for_document;
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    let source = "1+2*3";
    let document = grammar::parse_document(source).unwrap();
    facts::PRECEDENCE.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    let ts = Tree::from_document(
        Arc::new(Language::from_ts_language(
            "fielded_precedence",
            grammar::language(),
        )),
        &document,
    );
    let projected = document.to_json_value();
    let json_nodes = json_preorder(&projected["tree"]["root"]);
    let ts_nodes = ts_preorder(ts.root_node());
    assert_eq!(json_nodes.len(), document.tree().node_count());
    assert_eq!(ts_nodes.len(), document.tree().node_count());

    // Expected capture, written from the fixture's preorder table and not
    // read back from the match: capture name, document node id, kind, byte
    // range and incoming field. `source_file`, `Expr` and `Expr_Add` share
    // 0..5 and have no field, so only the id and kind tell them apart.
    type Capture = (
        &'static str,
        usize,
        &'static str,
        std::ops::Range<usize>,
        Option<&'static str>,
    );
    let rows: [(&str, &[Capture]); 8] = [
        (
            "(Expr_Add left: (Expr) @left right: (Expr) @right)",
            &[
                ("left", 3, "Expr", 0..1, Some("left")),
                ("right", 6, "Expr", 2..5, Some("right")),
            ],
        ),
        (
            "(Expr_Mul left: (Expr) @left right: (Expr) @right)",
            &[
                ("left", 8, "Expr", 2..3, Some("left")),
                ("right", 11, "Expr", 4..5, Some("right")),
            ],
        ),
        ("(Expr_Add) @sum", &[("sum", 2, "Expr_Add", 0..5, None)]),
        (
            "(source_file) @root",
            &[("root", 0, "source_file", 0..5, None)],
        ),
        // A quoted literal is supported as a child of a named pattern.
        (
            r#"(Expr_Mul "*") @product"#,
            &[("product", 7, "Expr_Mul", 2..5, None)],
        ),
        (
            r#""+" @operator"#,
            &[("operator", 5, r#""+""#, 1..2, Some("operator"))],
        ),
        (
            "(Expr_Mul left: (_) @named operator: _ @any)",
            &[
                ("named", 8, "Expr", 2..3, Some("left")),
                ("any", 10, r#""*""#, 3..4, Some("operator")),
            ],
        ),
        (
            "[(Expr_Mul) \"-\"] @alternative",
            &[("alternative", 7, "Expr_Mul", 2..5, None)],
        ),
    ];
    for (pattern, expected) in rows {
        let query = compile_query_for_document(pattern, &document).unwrap();
        let names = query.capture_names();
        let matches = query.matches_document(&document).unwrap();
        assert_eq!(matches.len(), 1, "{pattern}");
        assert_eq!(matches[0].captures.len(), expected.len(), "{pattern}");
        for (capture, (name, id, kind, range, field)) in matches[0].captures.iter().zip(expected) {
            let at = format!("{pattern} @{name}");
            assert_eq!(names.get(capture.index as usize), Some(name), "{at}");
            assert_eq!(capture.node_id.as_usize(), *id, "{at}");
            // The fixture table independently names this id's kind and range.
            let (fact_kind, fact_range, _, _, fact_field) = &facts::PRECEDENCE.1[*id];
            assert_eq!((fact_kind, fact_range), (kind, range), "{at}");
            assert_eq!(fact_field.map(|(_, name)| name), *field, "{at}");

            let node = document.tree().node(capture.node_id).unwrap();
            assert_eq!(node.kind_name(), Some(*kind), "{at}");
            assert_eq!(node.byte_range(), *range, "{at}");
            assert_eq!(node.field_name(), *field, "{at}");

            let (json_node, json_field) = json_nodes[*id];
            assert_eq!(json_node["id"].as_u64(), Some(*id as u64), "{at}");
            assert_eq!(json_node["kind"].as_str(), Some(*kind), "{at}");
            assert_eq!(
                json_node["range"]["start_byte"].as_u64(),
                Some(range.start as u64),
                "{at}"
            );
            assert_eq!(
                json_node["range"]["end_byte"].as_u64(),
                Some(range.end as u64),
                "{at}"
            );
            assert_eq!(json_field, *field, "{at}");

            let compat = ts_nodes[*id];
            assert_eq!(compat.kind(), *kind, "{at}");
            assert_eq!(compat.byte_range(), *range, "{at}");
            assert_eq!(compat.field_name(), *field, "{at}");
        }
    }

    // This document has no error.
    let errors = compile_query_for_document("(ERROR) @error", &document).unwrap();
    assert!(errors.matches_document(&document).unwrap().is_empty());

    // The gap recorded in `facts::MATRIX`: this form does not compile, so no
    // capture exists to compare.
    assert!(
        compile_query_for_document("(MISSING) @missing", &document).is_err(),
        "(MISSING) now compiles; give it a capture row"
    );
}

/// JSON nodes in preorder, each with the field name on its incoming edge.
#[cfg(feature = "query")]
fn json_preorder(root: &Value) -> Vec<(&Value, Option<&str>)> {
    let mut nodes = Vec::new();
    let mut pending = vec![(root, None)];
    while let Some((node, field)) = pending.pop() {
        nodes.push((node, field));
        let edges = node["children"].as_array().unwrap();
        pending.extend(
            edges
                .iter()
                .rev()
                .map(|edge| (&edge["node"], edge["field_name"].as_str())),
        );
    }
    nodes
}

/// ts-compat nodes in preorder.
#[cfg(feature = "query")]
fn ts_preorder(root: TsNode<'_>) -> Vec<TsNode<'_>> {
    let mut nodes = Vec::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        nodes.push(node);
        pending.extend(
            (0..node.child_count())
                .rev()
                .map(|i| node.child(i).unwrap()),
        );
    }
    nodes
}

#[test]
fn matrix_names_every_test_and_every_gap() {
    use facts::{Cell, MATRIX};
    use std::collections::BTreeSet;

    // Scan the source even in feature profiles that omit the query or GLR
    // tests, qualifying each local name as it appears in libtest output.
    let mut declared = BTreeSet::new();
    for (prefix, source) in [
        ("", include_str!("projection_equivalence.rs")),
        ("trivia::", include_str!("projection_equivalence/trivia.rs")),
    ] {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            if let Some(signature) = line.strip_prefix("fn ")
                && lines[index.saturating_sub(2)..index].contains(&"#[test]")
            {
                let (name, _) = signature.split_once('(').unwrap();
                assert!(declared.insert(format!("{prefix}{name}")));
            }
        }
    }
    assert!(declared.len() >= 28, "declared tests: {declared:?}");

    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut named = BTreeSet::from(["matrix_names_every_test_and_every_gap".to_owned()]);
    for (family, cells) in MATRIX {
        assert!(!cells.is_empty(), "{family} has no cell");
        for cell in *cells {
            match cell {
                Cell::Test(name) => {
                    assert!(declared.contains(*name), "{family}: no test {name}");
                    named.insert((*name).to_owned());
                }
                Cell::Elsewhere(file, adds) => {
                    assert!(tests.join(file).is_file(), "{family}: no file {file}");
                    assert!(!adds.is_empty(), "{family}: {file} needs a purpose");
                }
                Cell::Unsupported(projection, reason) => {
                    assert!(
                        !projection.is_empty() && !reason.is_empty(),
                        "{family}: an unsupported cell needs a projection and a reason"
                    );
                }
            }
        }
    }
    assert_eq!(declared, named, "tests missing from facts::MATRIX");

    // The #870 families, listed here and not derived from `MATRIX`, so that
    // deleting a row fails. `true` marks a family with a known gap: it must
    // keep its unsupported cell. A test that closes the gap is recorded by
    // changing this list in the same change, not by an existing test.
    let required = [
        ("deterministic arithmetic with precedence", false),
        ("optional, repeated and delimited fields", false),
        ("object-like named fields", false),
        ("visible aliases versus grammar identity", true),
        ("extras, comments and whitespace", false),
        ("UTF-8 and multiline ranges", false),
        ("unexpected end of input and missing syntax", false),
        ("invalid and misplaced tokens", false),
        ("shift/reduce and reduce/reduce ambiguity", true),
        ("repeated runs and reuse after a failure", false),
        ("one conversion per typed projection", false),
        ("query captures beyond named kinds and fields", true),
        ("external scanner", false),
    ];
    let listed: Vec<&str> = MATRIX.iter().map(|(family, _)| *family).collect();
    let expected: Vec<&str> = required.iter().map(|(family, _)| *family).collect();
    assert_eq!(listed, expected, "families in facts::MATRIX");
    for ((family, cells), (_, has_gap)) in MATRIX.iter().zip(required) {
        let gap = cells
            .iter()
            .any(|cell| matches!(cell, Cell::Unsupported(..)));
        let test = cells.iter().any(|cell| matches!(cell, Cell::Test(_)));
        assert_eq!(gap, has_gap, "{family}: unsupported cell");
        assert!(gap || test, "{family}: needs a test in this file");
    }
}

fn fielded_arithmetic_language() -> Arc<Language> {
    let mut lang = (*adze_example::ts_langs::arithmetic()).clone();
    lang.table.field_names = vec![
        "left".to_string(),
        "operator".to_string(),
        "right".to_string(),
    ];
    lang.table.field_map.insert((RuleId(2), 0), 0);
    lang.table.field_map.insert((RuleId(2), 1), 1);
    lang.table.field_map.insert((RuleId(2), 2), 2);
    Arc::new(lang)
}

fn assert_same_node<'doc>(wrapper: impl SyntaxNode<'doc>, node: AdzeNode<'doc>) {
    assert_eq!(wrapper.node_id(), node.node_id());
    assert_eq!(wrapper.kind_name(), node.kind_name());
    assert_eq!(wrapper.byte_range(), Some(node.byte_range()));
    assert_eq!(wrapper.point_range(), Some(node.point_range()));
    assert_eq!(wrapper.text(), node.utf8_text().ok());
}

fn assert_json_node_matches_document(node: AdzeNode<'_>, json: &Value) {
    assert_eq!(json["id"].as_u64(), Some(node.node_id().as_usize() as u64));
    assert_eq!(json["kind"].as_str(), node.kind_name());
    assert_eq!(json["kind_id"].as_u64(), Some(node.kind_id().0 as u64));
    assert_eq!(json["grammar_kind"].as_str(), node.grammar_name());
    assert_eq!(
        json["grammar_id"].as_u64(),
        Some(node.grammar_id().0 as u64)
    );
    assert_eq!(
        json["range"]["start_byte"].as_u64(),
        Some(node.byte_range().start as u64)
    );
    assert_eq!(
        json["range"]["end_byte"].as_u64(),
        Some(node.byte_range().end as u64)
    );
    assert_eq!(
        json["range"]["start_point"]["row"].as_u64(),
        Some(node.point_range().start.row as u64)
    );
    assert_eq!(
        json["range"]["start_point"]["column"].as_u64(),
        Some(node.point_range().start.column as u64)
    );
    assert_eq!(
        json["range"]["end_point"]["row"].as_u64(),
        Some(node.point_range().end.row as u64)
    );
    assert_eq!(
        json["range"]["end_point"]["column"].as_u64(),
        Some(node.point_range().end.column as u64)
    );
    let identity = node.identity();
    let leaf_text = (node.child_count() == 0).then(|| node.utf8_text().unwrap());
    let id = node.node_id();
    for (key, expected) in [
        (
            "alias_symbol_id",
            json!(identity.alias_symbol_id().map(|id| id.0)),
        ),
        ("has_alias", json!(identity.has_alias())),
        ("visible_is_named", json!(identity.visible_is_named())),
        ("grammar_is_named", json!(identity.grammar_is_named())),
        ("text", json!(leaf_text)),
    ] {
        assert_eq!(json.get(key), Some(&expected), "JSON {key} on {id:?}");
    }
    let flags = node.flags();
    assert_eq!(json["flags"]["visible"], flags.is_visible());
    assert_eq!(
        json["flags"]["terminal"],
        flags.is_terminal(),
        "JSON terminal on {id:?}"
    );
    assert_eq!(json["flags"]["supertype"], flags.is_supertype());
    assert_eq!(json["flags"]["named"].as_bool(), Some(node.is_named()));
    assert_eq!(json["flags"]["extra"].as_bool(), Some(node.is_extra()));
    assert_eq!(json["flags"]["error"].as_bool(), Some(node.is_error()));
    assert_eq!(json["flags"]["missing"].as_bool(), Some(node.is_missing()));
    assert_eq!(json["flags"]["has_error"].as_bool(), Some(node.has_error()));

    let json_children = json["children"]
        .as_array()
        .expect("document JSON nodes should serialize child edges");
    assert_eq!(json_children.len(), node.child_count());
    for (child_index, json_edge) in json_children.iter().enumerate() {
        let edge = node
            .child_edge(child_index)
            .expect("native document edge should resolve");
        assert_eq!(json_edge["child_index"].as_u64(), Some(child_index as u64));
        assert_eq!(json_edge.get("field_name"), Some(&json!(edge.field_name())));
        assert_eq!(
            json_edge.get("field_id"),
            Some(&json!(edge.field_id().map(|id| id.get())))
        );
        assert_json_node_matches_document(
            edge.child().expect("native edge child should resolve"),
            &json_edge["node"],
        );
    }
}

fn assert_ts_node_matches_document(
    document_node: AdzeNode<'_>,
    ts_node: TsNode<'_>,
    source: &[u8],
) {
    assert_eq!(ts_node.kind(), document_node.kind_name().unwrap_or(""));
    assert_eq!(
        ts_node.grammar_name(),
        document_node.grammar_name().unwrap_or("")
    );
    assert_eq!(ts_node.kind_id(), document_node.kind_id().0);
    assert_eq!(ts_node.grammar_id(), document_node.grammar_id().0);
    assert_eq!(
        ts_node.start_byte()..ts_node.end_byte(),
        document_node.byte_range(),
        "ts-compat endpoints for {:?} at {:?}",
        document_node.kind_name(),
        document_node.node_id()
    );
    assert_eq!(
        ts_node.byte_range(),
        document_node.byte_range(),
        "ts-compat byte range for {:?} at {:?}",
        document_node.kind_name(),
        document_node.node_id()
    );
    assert_eq!(
        ts_node
            .utf8_text(source)
            .expect("projection text should be UTF-8"),
        document_node
            .utf8_text()
            .expect("document text should be UTF-8")
    );
    assert_eq!(
        ts_node.start_position().row,
        document_node.point_range().start.row
    );
    assert_eq!(
        ts_node.start_position().column,
        document_node.point_range().start.column
    );
    assert_eq!(
        ts_node.end_position().row,
        document_node.point_range().end.row
    );
    assert_eq!(
        ts_node.end_position().column,
        document_node.point_range().end.column
    );
    assert_eq!(ts_node.is_named(), document_node.is_named());
    assert_eq!(ts_node.is_extra(), document_node.is_extra());
    assert_eq!(ts_node.is_error(), document_node.is_error());
    assert_eq!(ts_node.is_missing(), document_node.is_missing());
    assert_eq!(ts_node.has_error(), document_node.has_error());
    let shown = shown_children(&document_node);
    assert_eq!(ts_node.child_count(), shown.len());
    assert_eq!(
        ts_node.named_child_count(),
        shown.iter().filter(|(child, _)| child.is_named()).count()
    );

    for (child_index, (document_child, edge)) in shown.into_iter().enumerate() {
        assert_eq!(ts_node.field_name_for_child(child_index), edge.field_name());
        assert_eq!(
            ts_node
                .field_id_for_child(child_index)
                .map(|field_id| field_id.get()),
            edge.field_id().map(|field_id| field_id.get())
        );
        let ts_child = ts_node
            .child(child_index)
            .expect("Tree-sitter projection child should resolve");
        assert_eq!(ts_child.field_name(), edge.field_name());
        assert_ts_node_matches_document(document_child, ts_child, source);
    }
}

fn find_node<'doc>(node: AdzeNode<'doc>, kind: &str, text: &str) -> Option<AdzeNode<'doc>> {
    if node.kind_name() == Some(kind) && node.utf8_text().ok() == Some(text) {
        return Some(node);
    }

    for child_index in 0..node.child_count() {
        let child = node.child(child_index)?;
        if let Some(found) = find_node(child, kind, text) {
            return Some(found);
        }
    }

    None
}

// ─── GLR conflict-fixture projection equivalence (#892 / #870) ───────────────

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_parse_document_ast_and_json_agree() {
    use adze_example::ambiguous_expr::grammar::{self, Expr};

    let source = "1 + 2 + 3";
    let selected = grammar::parse(source).expect("GLR parse should select a typed AST");
    let document = grammar::parse_document(source)
        .expect("GLR parse_document should return the canonical document");
    let document_ast: Expr = document
        .ast()
        .expect("document-backed AST should agree with parse()");
    assert_eq!(document_ast, selected);

    assert!(
        !document.ambiguities().is_empty(),
        "ambiguous_expr should expose ambiguity summaries for {source:?}"
    );

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    facts::EXPRESSION.check(source, &document, &json, grammar::language());
    let add = |a, b| Expr::Binary(Box::new(a), "+".into(), Box::new(b));
    assert_eq!(
        selected,
        add(Expr::Number(1), add(Expr::Number(2), Expr::Number(3)))
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_reduce_reduce_document_ambiguity_matches_json() {
    use adze_example::reduce_reduce::grammar;

    let source = "x";
    let document = grammar::parse_document(source).expect("reduce_reduce parse_document");
    assert!(
        !document.ambiguities().is_empty(),
        "reduce_reduce should expose reduce/reduce ambiguity summaries"
    );

    let json = document.to_json_value();
    let selected = grammar::parse(source).unwrap();
    assert!(matches!(selected, grammar::Choice::FromA(_)));
    assert_eq!(document.ast::<grammar::Choice>().unwrap(), selected);
    facts::REDUCE_REDUCE.check(source, &document, &json, grammar::language());
    let again = grammar::parse_document(source).unwrap();
    assert_eq!(again.ambiguities(), document.ambiguities());
    assert_eq!(again.ast::<grammar::Choice>().unwrap(), selected);
}

#[cfg(feature = "glr")]
#[test]
fn glr_score_selects_the_declaration_in_every_projection() {
    use adze_example::dynamic_precedence::grammar::{self, Name, Statement};

    let source = "a*b;";
    let document = grammar::parse_document(source).unwrap();
    facts::SCORED.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    let name = |text: &str| Name { text: text.into() };
    let expected = Statement::Declare(name("a"), (), name("b"), ());
    assert_eq!(grammar::parse(source).unwrap(), expected);
    assert_eq!(document.ast::<Statement>().unwrap(), expected);
}

#[cfg(feature = "glr")]
#[test]
fn glr_precedence_control_parse_document_ast_agree_without_ambiguity() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

    let source = "1+2*3";
    let selected = grammar::parse(source).expect("precedence-resolved parse should succeed");
    let document = grammar::parse_document(source).expect("parse_document should succeed");
    let document_ast: Expr = document
        .ast()
        .expect("document AST projection should succeed");
    assert_eq!(document_ast, selected);
    assert!(
        document.ambiguities().is_empty(),
        "precedence-resolved control should not claim ambiguity summaries"
    );

    let json = document.to_json_value();
    assert!(
        json["ambiguities"].as_array().is_some_and(Vec::is_empty),
        "precedence control JSON should not serialize ambiguity summaries"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_recovered_input_diagnostic_json_agrees() {
    use adze_example::ambiguous_expr::grammar;

    let source = "1 + @";
    let document =
        grammar::parse_document(source).expect("invalid token should retain a diagnostic document");
    let json = document.to_json_value();

    facts::INVALID.check(source, &document, &json, grammar::language());
    assert_eq!(grammar::parse(source).unwrap_err()[0].byte_span(), 4..5);
    assert!(document.ast::<grammar::Expr>().is_err());
}

#[cfg(feature = "glr")]
fn assert_glr_ts_compat_selected_tree_matches_document(
    document: &adze::document::AdzeDocument,
    ts_tree: &Tree,
    source: &str,
) {
    assert_eq!(ts_tree.error_count(), document.metadata().error_count);
    assert_ts_node_matches_document(
        document.tree().root(),
        ts_tree.root_node(),
        source.as_bytes(),
    );
    assert!(
        !ts_tree.root_node().to_sexp().contains("MISSING"),
        "clean GLR input {source:?}"
    );
}

// ─── GLR supported-matrix extension (#892 / #857) ────────────────────────────
//
// Completes projection-equivalence coverage for the two supported streaming-route
// grammars in `glr_supported_streaming_route` not covered by the core canaries.

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_parse_document_ast_and_json_agree() {
    use adze_example::dangling_else::grammar::{self, Expr, Statement};

    let source = "if a then if b then other else other";
    let selected = grammar::parse(source).expect("dangling-else GLR parse should succeed");
    let document = grammar::parse_document(source)
        .expect("dangling-else parse_document should return the canonical document");
    let document_ast: Statement = document
        .ast()
        .expect("document-backed AST should agree with parse()");
    assert_eq!(document_ast, selected);
    let variable = |name: &str| Box::new(Expr::Var(name.into()));
    let other = || Box::new(Statement::Other(()));
    let inner = Statement::IfThenElse((), variable("b"), (), other(), (), other());
    assert_eq!(
        selected,
        Statement::IfThen((), variable("a"), (), Box::new(inner))
    );
    assert!(
        document.diagnostics().is_empty(),
        "dangling-else clean input should not emit diagnostics"
    );
    assert!(
        !document.ambiguities().is_empty(),
        "dangling-else should expose shift/reduce ambiguity summaries for {source:?}"
    );

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    facts::NEAREST_ELSE.check(source, &document, &json, grammar::language());

    // Clean-after-failure: a truncated input produces an error document,
    // and parsing the clean source afterwards reproduces the same facts.
    let failed = grammar::parse_document("if a then if b then other else")
        .expect("truncated dangling-else should return a recovered document");
    assert!(failed.tree().has_errors());
    assert!(!failed.diagnostics().is_empty());
    let reparsed =
        grammar::parse_document(source).expect("clean re-parse after failure should succeed");
    let reparsed_ast: Statement = reparsed
        .ast()
        .expect("re-parsed document AST should agree with parse()");
    assert_eq!(reparsed_ast, selected);
    assert_eq!(reparsed.ambiguities(), document.ambiguities());
    assert_eq!(reparsed.to_json_value(), json);
}

// The separate glr_ambiguity_parity_probe verifies the nearest-else
// alternative structurally. Here the full selected tree and the canonical
// index of that alternative must agree across the public projections.
#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_tree_sitter_projection_matches_document_recursively() {
    use adze_example::dangling_else::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "dangling_else",
        grammar::language(),
    ));
    let source = "if a then if b then other else other";
    let document = grammar::parse_document(source)
        .expect("dangling-else parse_document should return the canonical document");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
    // to_sexp renders named nodes only (the established ts-compat
    // convention); anonymous keywords and leaves are proved node-by-node
    // by the recursive match above, not by this string.
    assert_eq!(
        ts_tree.root_node().to_sexp(),
        "(source_file (Statement (Expr (/[a-z]+/)) (Statement (Expr (/[a-z]+/)) (Statement) (Statement))))",
        "ts-compat should project the nearest-else selected tree recursively"
    );
    facts::NEAREST_ELSE.assert_result(&document, &document.to_json_value());
}

#[cfg(feature = "glr")]
fn dangling_else_projection_digest() -> String {
    use adze_example::dangling_else::grammar::{self, Statement};

    let source = "if a then if b then other else other";
    let document = grammar::parse_document(source).expect("dangling-else document");
    let ast: Statement = document.ast().expect("dangling-else AST");
    let lang = Arc::new(Language::from_ts_language(
        "dangling_else",
        grammar::language(),
    ));
    let ts_tree = Tree::from_document(lang, &document);
    format!(
        "ast={ast:?}|json={}|sexp={}",
        serde_json::to_string(&document.to_json_value()).expect("document JSON"),
        ts_tree.root_node().to_sexp()
    )
}

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_projection_digest_child() {
    let digest = dangling_else_projection_digest();
    println!("DANGLING_ELSE_DIGEST={digest}");
    assert!(
        digest.contains("IfThenElse"),
        "digest should record the nearest-else AST: {digest}"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_separate_processes_agree_on_projection() {
    // --exact below already excludes this parent. An inherited environment
    // variable must never let the comparison pass without running either child.
    let expected = dangling_else_projection_digest();
    let exe = std::env::current_exe().expect("test binary path should be available");
    for run in 0..2 {
        let output = std::process::Command::new(&exe)
            .args([
                "glr_dangling_else_projection_digest_child",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .output()
            .expect("separate-process child should launch");
        assert!(
            output.status.success(),
            "separate-process child {run} should pass: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).expect("child stdout should be UTF-8");
        // The harness may prefix the child's println with its own test line,
        // so locate the marker as a substring and take the rest of that line.
        let digest_start = stdout
            .find("DANGLING_ELSE_DIGEST=")
            .unwrap_or_else(|| panic!("child {run} should print a digest, got: {stdout}"))
            + "DANGLING_ELSE_DIGEST=".len();
        let digest = stdout[digest_start..]
            .lines()
            .next()
            .expect("digest line should be present")
            .trim();
        assert_eq!(
            digest, expected,
            "separate process {run} should produce the identical dangling-else projection"
        );
    }
}

#[cfg(feature = "glr")]
#[test]
fn glr_streaming_lex_modes_parse_document_ast_and_json_agree() {
    use adze_example::streaming_lex_modes::grammar::{self, Document, Expr};

    let source = "1+2\n";
    let selected = grammar::parse(source).expect("streaming_lex_modes GLR parse should succeed");
    let document = grammar::parse_document(source)
        .expect("streaming_lex_modes parse_document should return the canonical document");
    let document_ast: Document = document
        .ast()
        .expect("document-backed AST should agree with parse()");
    assert_eq!(document_ast, selected);
    let number = |n| Box::new(Expr::Number(n));
    let sum = Expr::Binary(number(1), "+".into(), number(2));
    assert_eq!(selected, Document::Line(Box::new(sum), ()));
    assert!(
        document.diagnostics().is_empty(),
        "streaming_lex_modes clean input should not emit diagnostics"
    );
    assert!(
        document.tree().root().byte_range().end >= source.len(),
        "meaningful newline byte should survive streaming lexing in document span"
    );

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    facts::STREAMING_NEWLINE.check(source, &document, &json, grammar::language());
}

// The generated converter counter is process-global. Both tests using that
// grammar must own it from reset through the last assertion.
#[cfg(feature = "glr")]
static CONVERTER: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(feature = "glr")]
#[test]
fn complete_streaming_syntax_converts_once_per_projection() {
    use adze_example::native_failure_facts_1030::{
        NATIVE_FAILURE_FACTS_1030_CALLS as calls, grammar,
    };
    use std::sync::atomic::Ordering::SeqCst;

    let _guard = CONVERTER.lock().unwrap();
    calls.store(0, SeqCst);
    let source = "2147483648"; // i32::MAX + 1 is valid syntax.
    let document = grammar::parse_document(source).unwrap();
    facts::OVERFLOW.check(
        source,
        &document,
        &document.to_json_value(),
        grammar::language(),
    );
    assert_eq!(calls.load(SeqCst), 0);
    let parsed = grammar::parse(source).unwrap_err();
    assert_eq!(calls.swap(0, SeqCst), 1);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].byte_span(), 0..10);
    assert!(matches!(
        parsed[0].reason,
        adze::errors::ParseErrorReason::ConversionFailed(_)
    ));
    let extracted = document.ast::<grammar::Expr>().unwrap_err();
    assert_eq!(calls.swap(0, SeqCst), 1);
    let expr = document.tree().root().child(0).unwrap();
    let targeted = document
        .ast_from_node::<grammar::Expr>(expr.node_id())
        .unwrap_err();
    assert_eq!(calls.load(SeqCst), 1);
    for errors in [extracted, targeted] {
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..10);
        assert!(matches!(
            errors[0].reason,
            adze::errors::ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(errors[0].to_string(), parsed[0].to_string());
    }
}

/// #898/#870: real generated streaming-GLR EOF recovery must agree across
/// native outcome/diagnostics, JSON, ts-compat, and the typed-AST guard.
/// Independently expected facts for `Expr -> Expr "+" Expr | Number` on
/// `"7 +"`: `parse()` fails at EOF expecting `number`; the document is
/// Recovered (not Complete/Failed), carries one diagnostic at 3..3, and
/// extraction rejects before any counted converter runs.
#[cfg(feature = "glr")]
#[test]
fn glr_streaming_recovered_eof_projections_agree() {
    use adze_example::native_failure_facts_1030::NATIVE_FAILURE_FACTS_1030_CALLS;
    use adze_example::native_failure_facts_1030::grammar::{self, Expr};
    use std::sync::atomic::Ordering;

    let _guard = CONVERTER.lock().unwrap();
    NATIVE_FAILURE_FACTS_1030_CALLS.store(0, Ordering::SeqCst);

    let source = "7 +";
    let parse_errors = grammar::parse(source).expect_err("truncated streaming input must fail");
    assert_eq!(parse_errors.len(), 1);
    assert_eq!(parse_errors[0].byte_span(), 3..3);
    assert_eq!(parse_errors[0].expected, vec!["number".to_string()]);

    let document = grammar::parse_document(source).expect("document keeps recovery facts");
    let json = document.to_json_value();
    facts::STREAMING_EOF.check(source, &document, &json, grammar::language());
    for errors in [
        document.ast::<Expr>().unwrap_err(),
        document
            .ast_from_node::<Expr>(document.tree().root().node_id())
            .unwrap_err(),
    ] {
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), parse_errors[0].byte_span());
        assert_eq!(errors[0].expected, parse_errors[0].expected);
    }
    assert_eq!(
        NATIVE_FAILURE_FACTS_1030_CALLS.load(Ordering::SeqCst),
        0,
        "recovered extraction must reject before any converter runs"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_tree_sitter_projection_matches_document() {
    use adze_example::ambiguous_expr::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "ambiguous_expr",
        grammar::language(),
    ));
    let source = "1 + 2 + 3";
    let document = grammar::parse_document(source)
        .expect("GLR parse_document should return the canonical document");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
    assert!(
        !document.ambiguities().is_empty(),
        "ambiguous_expr should retain ambiguity summaries alongside ts-compat projection"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_parser_parse_aligns_with_parse_document() {
    use adze::ts_compat::Parser as TsParser;
    use adze_example::ambiguous_expr::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "ambiguous_expr",
        grammar::language(),
    ));
    let source = "1 + 2 * 3";
    let document = grammar::parse_document(source).expect("parse_document should succeed");

    let mut ts_parser = TsParser::new();
    ts_parser
        .set_language(Arc::clone(&lang))
        .expect("set_language should succeed");
    let ts_tree = ts_parser
        .parse(source, None)
        .expect("Parser::parse should succeed on generated GLR language");

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
}

#[cfg(feature = "glr")]
#[test]
fn glr_reduce_reduce_tree_sitter_projection_matches_document() {
    use adze_example::reduce_reduce::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "reduce_reduce",
        grammar::language(),
    ));
    let source = "x";
    let document = grammar::parse_document(source)
        .expect("reduce_reduce parse_document should return the canonical document");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
    assert!(
        !document.ambiguities().is_empty(),
        "reduce_reduce should retain ambiguity summaries alongside ts-compat projection"
    );
}
