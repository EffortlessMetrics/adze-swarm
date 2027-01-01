//! Document queries against generated parsers. The names-only grammar and
//! ABI-only document are controls for missing canonical schema facts.

#![cfg(all(test, feature = "pure-rust", feature = "query"))]

use adze::document::NodeId;
use adze::query::matcher_v2::{DocumentQueryMatch, QueryMatcher};
use adze::query::{DocumentQueryError, QueryError, QuerySchemaError, compile_query_for_document};
use adze_ir::Grammar;

// Reproduce the old workaround: copy the names and IDs but no schema facts.
// Even matching the language name must not make this a trusted query.
fn query_grammar_for(document: &adze::document::AdzeDocument) -> Grammar {
    let mut grammar = Grammar::new(document.language().name().to_owned());
    for symbol in document.language().symbols() {
        grammar
            .rule_names
            .insert(symbol.symbol_id(), symbol.name().to_string());
        grammar.rules.entry(symbol.symbol_id()).or_default();
    }
    grammar
}

fn captured_texts<'a>(
    document: &'a adze::document::AdzeDocument,
    source: &'a str,
    m: &DocumentQueryMatch,
) -> Vec<&'a str> {
    m.captures
        .iter()
        .map(|capture| {
            let node = document
                .tree()
                .node(capture.node_id)
                .expect("captured id resolves");
            &source[node.byte_range()]
        })
        .collect()
}

#[test]
fn test_matches_document_on_parser_produced_document() {
    // Real lexer and tables: the arithmetic grammar parses "1+2" into
    // (Expr_Add left:(Expr) operator:(+) right:(Expr)); both sides share
    // one capture name. Query identifiers resolve through the document's
    // own language facts.
    let source = "1+2";
    let document =
        adze_example::fielded_precedence_typed_cst_contract::grammar::parse_document(source)
            .expect("real parse succeeds");
    let query = compile_query_for_document("(Expr_Add (Expr @side) (Expr @side))", &document)
        .expect("query over real language facts");

    let matches = query.matches_document(&document).expect("same schema");

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].captures.len(), 2);
    assert!(matches[0].captures.iter().all(|c| c.index == 0));
    assert_eq!(
        captured_texts(&document, source, &matches[0]),
        vec!["1", "2"]
    );
}

#[test]
fn test_field_captures_and_leaf_order_with_interleaved_extras() {
    use adze::document::ParseOutcome;
    use adze_example::fielded_precedence_typed_cst_contract::grammar as fielded;

    let source = " \n17 + 17\n ";
    let document = fielded::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    let query = compile_query_for_document(
        "(Expr_Add left: (Expr @side) right: (Expr @side))",
        &document,
    )
    .unwrap();
    let matches = query.matches_document(&document).expect("same schema");
    assert_eq!(matches.len(), 1);
    let captures = &matches[0].captures;
    assert_eq!(captures.len(), 2);

    let mut leaves = Vec::new();
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.child_count() == 0 {
            leaves.push((node.byte_range(), node.is_extra()));
        }
        for index in (0..node.child_count()).rev() {
            pending.push(node.child(index).unwrap());
        }
    }
    assert_eq!(
        leaves,
        [
            (0..1, true),
            (1..2, true),
            (2..4, false),
            (4..5, true),
            (5..6, false),
            (6..7, true),
            (7..9, false),
            (9..10, true),
            (10..11, true),
        ]
    );
    for (field, capture) in ["left", "right"].into_iter().zip(captures) {
        let side = document.tree().node(capture.node_id).unwrap();
        assert_eq!(side.field_name(), Some(field));
        assert_eq!(capture.index, 0);
    }

    #[cfg(feature = "ts-compat")]
    {
        use adze::ts_compat::{Language, Point, Tree};
        let language = Language::from_ts_language("fielded", fielded::language());
        let tree = Tree::from_document(std::sync::Arc::new(language), &document);
        let root = tree.root_node();
        assert_eq!(root.byte_range(), 0..source.len());
        for ((field, span, column), capture) in [("left", 2..4, 0), ("right", 7..9, 5)]
            .into_iter()
            .zip(captures)
        {
            let side = document.tree().node(capture.node_id).unwrap();
            let token = root
                .descendant_for_byte_range(span.start, span.end)
                .unwrap();
            assert_eq!(token.grammar_name(), r"/\d+/");
            assert_eq!(token.byte_range(), span);
            assert_eq!(token.child_count(), 0);
            assert!(!token.is_extra());
            let projected_side = std::iter::successors(token.parent(), |node| node.parent())
                .find(|n| n.field_name() == Some(field))
                .unwrap();
            assert_eq!(projected_side.byte_range(), side.byte_range());
            let start = Point { row: 1, column };
            let end = Point {
                row: 1,
                column: column + 2,
            };
            let by_point = root.descendant_for_point_range(start, end).unwrap();
            assert_eq!(by_point.byte_range(), span);
            assert_eq!(by_point.grammar_name(), token.grammar_name());
        }

        for (span, is_extra) in leaves {
            if !is_extra {
                continue;
            }
            let extra = root
                .descendant_for_byte_range(span.start, span.end)
                .unwrap();
            assert!(extra.is_extra());
            assert_eq!(extra.byte_range(), span);
            assert_eq!(extra.child_count(), 0);
            assert_eq!(extra.field_name(), None);
        }
    }
}

fn document_and_expr_query(source: &str) -> (adze::document::AdzeDocument, adze::query::Query) {
    let document =
        adze_example::fielded_precedence_typed_cst_contract::grammar::parse_document(source)
            .expect("real parse succeeds");
    let query = compile_query_for_document("(Expr @side)", &document)
        .expect("query over real language facts");
    (document, query)
}

fn match_facts<'a>(
    document: &'a adze::document::AdzeDocument,
    source: &'a str,
    matches: &[DocumentQueryMatch],
) -> Vec<Vec<&'a str>> {
    matches
        .iter()
        .map(|m| captured_texts(document, source, m))
        .collect()
}

fn node_id_for_range(
    document: &adze::document::AdzeDocument,
    range: std::ops::Range<usize>,
) -> NodeId {
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.byte_range() == range {
            return node.node_id();
        }
        for index in (0..node.child_count()).rev() {
            pending.push(node.child(index).expect("child index in range"));
        }
    }
    panic!("node with range {range:?} exists");
}

fn summary(matches: &[DocumentQueryMatch]) -> Vec<(usize, Vec<(u32, NodeId)>)> {
    matches
        .iter()
        .map(|m| {
            (
                m.pattern_index,
                m.captures.iter().map(|c| (c.index, c.node_id)).collect(),
            )
        })
        .collect()
}

#[test]
fn test_matches_document_with_options_default_matches_document() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    assert_eq!(
        matcher.matches_document_with_options_checked(&document, None, Some(&(2..3)), false),
        Ok(matcher.matches_document_with_options(&document, None, Some(&(2..3)), false))
    );
    assert_eq!(
        summary(&matcher.matches_document_with_options(&document, None, None, false)),
        summary(&matcher.matches_document(&document))
    );
    assert_eq!(
        match_facts(&document, source, &matcher.matches_document(&document)),
        vec![vec!["1+2"], vec!["1"], vec!["2"]]
    );
}

#[test]
fn test_matches_document_with_options_selected_root_scopes_matches() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    let left = node_id_for_range(&document, 0..1);
    let right = node_id_for_range(&document, 2..3);
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, Some(left), None, false)
        ),
        vec![vec!["1"]]
    );
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, Some(right), None, false)
        ),
        vec![vec!["2"]]
    );
}

#[test]
fn test_document_query_walks_a_long_repetition_in_source_order() {
    // Each additional entry can nest another generated repeat helper.
    let entry = r#""k":1"#;
    let count = 4096;
    let source = format!("{{{}}}", vec![entry; count].join(","));
    let document = adze_example::json_like::grammar::parse_document(&source).unwrap();
    assert_eq!(document.outcome(), adze::document::ParseOutcome::Complete);
    let query =
        adze::query::compile_query("(Entry @entry)", &query_grammar_for(&document)).unwrap();
    let matcher = QueryMatcher::new(&query, &source, &[]);
    let hits = matcher.matches_document(&document);
    assert_eq!(hits.len(), count);
    for (i, hit) in hits.iter().enumerate() {
        let [capture] = hit.captures.as_slice() else {
            panic!("each entry has exactly one capture")
        };
        let node = document.tree().node(capture.node_id).unwrap();
        let start = 1 + i * (entry.len() + 1);
        assert_eq!(node.byte_range(), start..start + entry.len());
        assert_eq!(&source[node.byte_range()], entry);
    }
}

#[test]
fn test_matches_document_with_options_byte_range_overlap_and_disjoint() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, None, Some(&(0..1)), false)
        ),
        vec![vec!["1+2"], vec!["1"]]
    );
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, None, Some(&(2..3)), false)
        ),
        vec![vec!["1+2"], vec!["2"]]
    );
    assert!(
        matcher
            .matches_document_with_options(&document, None, Some(&(10..20)), false)
            .is_empty(),
        "byte range disjoint from the whole document returns no matches"
    );
    let left = node_id_for_range(&document, 0..1);
    assert!(
        matcher
            .matches_document_with_options(&document, Some(left), Some(&(2..3)), false)
            .is_empty(),
        "byte range disjoint from the selected root returns no matches"
    );
}

#[test]
fn test_matches_document_with_options_root_only_stops_descent() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    assert!(
        matcher
            .matches_document_with_options(&document, None, None, true)
            .is_empty(),
        "root_only must not descend from the non-matching document root"
    );
    let left = node_id_for_range(&document, 0..1);
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, Some(left), None, true)
        ),
        vec![vec!["1"]]
    );
}

#[test]
fn test_matches_document_with_options_invalid_root_returns_empty() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    let invalid = NodeId::new(document.tree().node_count());
    assert!(
        matcher
            .matches_document_with_options(&document, Some(invalid), None, false)
            .is_empty()
    );
    assert!(
        matcher
            .matches_document_with_options(&document, Some(NodeId::new(usize::MAX)), None, false)
            .is_empty()
    );
}

#[test]
fn test_document_query_reuses_schema_but_reads_each_documents_own_source() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;
    let first = grammar::parse_document("1+20").unwrap();
    let query =
        compile_query_for_document(r#"(Expr_Add right: (Expr @rhs)) (#eq? @rhs "20")"#, &first)
            .unwrap();
    assert_eq!(query.capture_names(), ["rhs"]);
    let found = query.matches_document(&first).unwrap();
    assert_eq!(match_facts(&first, "1+20", &found), [vec!["20"]]);
    let node = first.tree().node(found[0].captures[0].node_id).unwrap();
    assert_eq!(node.byte_range(), 2..4);

    let second = grammar::parse_document("1+21").unwrap();
    assert_eq!(query.matches_document(&second), Ok(vec![]));
    let other =
        adze_example::object_like_contract::grammar::parse_document("{ answer: 42 }").unwrap();
    assert!(matches!(
        query.matches_document(&other),
        Err(QuerySchemaError::LanguageMismatch { .. })
    ));
}

#[test]
fn test_document_query_validates_nested_fields_children_quantifiers_and_kinds() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;
    let doc = grammar::parse_document("1+2").unwrap();
    let error = |pattern| compile_query_for_document(pattern, &doc).unwrap_err();
    // Published queries write `?` on a child that is always there.
    assert!(compile_query_for_document("(Expr_Add left: (Expr)?)", &doc).is_ok());
    assert_eq!(
        error("(Expr_Add (Expr)*)").to_string(),
        "Quantifier * on Expr requires a repeated child or field in Expr_Add"
    );
    assert!(matches!(error("(Expr_Add bogus: (Expr))"),
        DocumentQueryError::Query(QueryError::InvalidField(field)) if field == "bogus"));
    assert!(matches!(error("(Expr_Add left: (Expr_Add))"),
        DocumentQueryError::Query(QueryError::InvalidChild { owner, child })
        if owner == "Expr_Add" && child == "Expr_Add"));
    assert!(matches!(
        error("(Expr_Add (Expr_Add))"),
        DocumentQueryError::Query(QueryError::InvalidChild { .. })
    ));
    assert!(matches!(
        error("(Expr_Add left: (Expr)+)"),
        DocumentQueryError::Query(QueryError::InvalidQuantifier {
            quantifier: "+",
            ..
        })
    ));
    assert!(matches!(error("(Expr_Add left: (Expr bogus: (Expr)))"),
        DocumentQueryError::Query(QueryError::InvalidField(field)) if field == "bogus"));
    assert!(matches!(error("(UnknownKind)"),
        DocumentQueryError::Query(QueryError::UndefinedNodeType(kind)) if kind == "UnknownKind"));
}

#[test]
fn document_query_refuses_modifiers_that_cannot_be_represented() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;
    let doc = grammar::parse_document("1+20").unwrap();
    for (source, reason) in [
        ("(Expr_Add (Expr)++ @a)", "quantifier"),
        ("(Expr_Add (Expr)+* @a)", "quantifier"),
        ("(Expr_Add (Expr+)*)", "quantifier"),
    ] {
        let error = compile_query_for_document(source, &doc).unwrap_err();
        assert!(
            matches!(error, DocumentQueryError::Query(QueryError::SyntaxError { ref message, .. })
                if message.contains(reason)),
            "{source}: {error}"
        );
    }
}

#[test]
fn document_query_literal_requires_a_terminal_even_when_text_matches() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;
    let source = "1+20";
    let doc = grammar::parse_document(source).unwrap();
    let expression = doc.tree().root().child(0).unwrap();
    assert!(!expression.is_terminal());
    assert_eq!(expression.byte_range(), 0..4);

    let root = compile_query_for_document(r#"(source_file "1+20") @root"#, &doc).unwrap();
    assert!(root.matches_document(&doc).unwrap().is_empty());
    let sum = compile_query_for_document(r#"(Expr_Add "+") @sum"#, &doc).unwrap();
    let matches = sum.matches_document(&doc).unwrap();
    assert_eq!(match_facts(&doc, source, &matches), [vec!["1+20"]]);
}

#[test]
fn checked_document_query_refuses_a_names_only_reconstruction() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;
    let doc = grammar::parse_document("1+20").unwrap();
    let pattern = "(Expr_Add right: (Expr) @rhs)";
    let names_only = query_grammar_for(&doc);
    let legacy = adze::query::compile_query(pattern, &names_only).unwrap();
    let unchecked = QueryMatcher::new(&legacy, doc.source_text(), &[]).matches_document(&doc);
    assert_eq!(match_facts(&doc, "1+20", &unchecked), [vec!["20"]]);
    assert!(matches!(
        legacy.matches_document(&doc),
        Err(QuerySchemaError::SchemaMismatch { .. })
    ));

    let checked = compile_query_for_document(pattern, &doc).unwrap();
    assert_eq!(checked.matches_document(&doc).unwrap(), unchecked);
}

#[test]
fn test_document_query_refuses_abi_only_language_without_schema() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;
    let abi_only = adze::__private::parse_document("1+2", grammar::language, "abi only").unwrap();
    assert!(
        matches!(compile_query_for_document("(Expr @value)", &abi_only),
        Err(DocumentQueryError::Schema(QuerySchemaError::SchemaUnavailable { language }))
        if language == "abi only")
    );
}

/// The texts captured by each match of `pattern` on `source`.
fn matched_texts(source: &str, pattern: &str) -> Vec<Vec<String>> {
    let (document, _) = document_and_expr_query(source);
    let query = compile_query_for_document(pattern, &document).unwrap();
    let matches = query.matches_document(&document).unwrap();
    matches
        .iter()
        .map(|found| {
            let texts = captured_texts(&document, source, found);
            texts.into_iter().map(str::to_owned).collect()
        })
        .collect()
}

#[test]
fn every_child_that_fits_gives_a_match() {
    assert_eq!(
        matched_texts("1+2", "(Expr_Add (Expr) @side)"),
        [["1"], ["2"]]
    );
    // A predicate tests each match, so it can select the later child.
    assert_eq!(
        matched_texts("1+2", "(Expr_Add (Expr) @side) (#eq? @side \"2\")"),
        [["2"]]
    );
    // A child without a capture does not add matches.
    assert_eq!(matched_texts("1+2", "(Expr_Add (Expr)) @sum"), [["1+2"]]);
}

/// The tree shows the node around a generated list, and the parser labels that
/// node. Beside an error the field must not select the whole list.
#[test]
fn a_list_field_never_selects_the_list_node() {
    use adze::document::ParseOutcome;
    use adze_example::trailing_separators::grammar;
    for (source, outcome, expected) in [
        ("[a, b] c", ParseOutcome::Complete, vec!["a", "b"]),
        ("[a, b] ) c", ParseOutcome::Recovered, vec![]),
    ] {
        let document = grammar::parse_document(source).unwrap();
        assert_eq!(document.outcome(), outcome);
        for pattern in [
            "(Lists names: (_) @n)",
            "(Lists names: (Name) @n)",
            "names: (_) @n",
            "names: (Name) @n",
        ] {
            let query = compile_query_for_document(pattern, &document).unwrap();
            let matches = query.matches_document(&document).unwrap();
            let found: Vec<_> = (matches.iter())
                .flat_map(|found| captured_texts(&document, source, found))
                .collect();
            assert_eq!(found, expected, "{pattern} on {source}");
        }
    }
}

#[test]
fn a_query_keeps_the_predicates_that_it_does_not_evaluate() {
    use adze::query::ast::Predicate;
    let source = "((Expr) @a (#lua-match? @a \"^1\") (#strip! @a \"x\") (#set! p q))";
    let (document, _) = document_and_expr_query("1");
    let query = compile_query_for_document(source, &document).unwrap();
    let custom: Vec<_> = (query.patterns[0].predicates.iter())
        .filter_map(|predicate| match predicate {
            Predicate::Custom { name, args } => Some((name.as_str(), args.len())),
            _ => None,
        })
        .collect();
    assert_eq!(custom, [("lua-match?", 2), ("strip!", 2)]);
    assert!(compile_query_for_document("((Expr) @a (#any-eq? @a \"1\"))", &document).is_err());
}

#[test]
fn a_group_holds_one_pattern_and_its_predicates() {
    let grouped = "((Expr_Add (Expr) @side) @sum (#eq? @side \"2\"))";
    assert_eq!(matched_texts("1+2", grouped), [["2", "1+2"]]);
    // A capture after the group names the pattern in it.
    assert_eq!(matched_texts("1+2", "((Expr_Add)) @sum"), [["1+2"]]);
    // Two groups are two patterns.
    let both = "((Expr_Add) @sum (#eq? @sum \"3\")) ( (Expr_Add) @sum ; note\n )";
    assert_eq!(matched_texts("1+2", both), [["1+2"]]);

    let (document, _) = document_and_expr_query("1+2");
    for (pattern, at) in [
        ("((Expr) @a (Expr) @b)+", 21),
        ("((Expr) @a", 10),
        ("((#eq? @a \"1\"))", 1),
        ("(Expr) @a [", 11),
        ("[] @a", 2),
        ("[(Expr) (Expr_Add]", 17),
        ("[(Expr)+] @a", 1),
        ("[(Expr) . (Expr_Add)]", 8),
        ("(Expr_Add [(Expr)]++)", 19),
        ("Expr @a", 0),
        ("(Expr_Add (.))", 13),
    ] {
        match compile_query_for_document(pattern, &document) {
            Err(DocumentQueryError::Query(QueryError::SyntaxError { position, .. })) => {
                assert_eq!(position, at, "{pattern}");
            }
            other => panic!("{pattern}: {other:?}"),
        }
    }
}

#[test]
fn an_anchor_at_the_end_of_a_repeated_group_has_no_effect() {
    let document = adze_example::json_like::grammar::parse_document(r#"{"a":1,"b":2}"#).unwrap();
    let count = |pattern: &str| {
        let query = compile_query_for_document(pattern, &document).unwrap();
        let matches = query.matches_document(&document).unwrap();
        matches.iter().map(|m| m.captures.len()).collect::<Vec<_>>()
    };
    assert_eq!(
        count("(Object ((Entry) .)* @e)"),
        count("(Object (Entry)* @e)")
    );
    assert_eq!(count("(Object ((Entry) .) @e)"), [1, 1]);
    // At the top of a query an anchor needs a pattern on both sides.
    assert!(compile_query_for_document("((Entry) .)+ @e", &document).is_err());
}

#[test]
fn alternatives_and_wildcards_work_in_a_grammar_written_in_rust() {
    for (pattern, expected) in [
        ("(Expr_Add left: (_) @l right: _ @r)", vec!["1 2"]),
        ("[(Expr_Add) (Expr_Mul)] @x", vec!["1+2"]),
        ("(Expr_Add [(Expr) \"+\"] @x)", vec!["1", "+", "2"]),
        ("(Expr_Add \"+\" @op (Expr) @r)", vec!["+ 2"]),
        (
            "(Expr_Add (Expr) @side (#not-eq? @side \"1\")) @sum",
            vec!["2 1+2"],
        ),
    ] {
        let found: Vec<_> = matched_texts("1+2", pattern)
            .iter()
            .map(|texts| texts.join(" "))
            .collect();
        assert_eq!(found, expected, "{pattern}");
    }
}

#[test]
fn every_pair_of_a_long_row_is_refused_but_neighbours_are_not() {
    let count = 2_100;
    let source = format!("{{{}}}", vec![r#""k":1"#; count].join(","));
    let document = adze_example::json_like::grammar::parse_document(&source).unwrap();
    let run = |pattern| {
        let query = compile_query_for_document(pattern, &document).unwrap();
        query.matches_document(&document)
    };
    let pairs = run("(Object entries: (Entry) @a entries: (Entry) @b)").unwrap_err();
    assert_eq!(pairs, QuerySchemaError::TooManyMatches { limit: 4_194_304 });
    let neighbours = run("(Object entries: (Entry) @a . entries: (Entry) @b)").unwrap();
    assert_eq!(neighbours.len(), count - 1);
}

#[test]
fn neighbours_without_captures_do_not_multiply_the_list() {
    // One entry for each pair of neighbours and later entry would pass the
    // limit, while only the last capture tells matches apart.
    let count = 3_000;
    let source = format!("{{{}}}", vec![r#""k":1"#; count].join(","));
    let document = adze_example::json_like::grammar::parse_document(&source).unwrap();
    let query = compile_query_for_document(
        "(Object entries: (Entry) . entries: (Entry) entries: (Entry) @hit)",
        &document,
    )
    .unwrap();
    let matches = query.matches_document(&document).unwrap();
    assert_eq!(matches.len(), count - 2);
}

#[test]
fn a_repeated_capture_restarts_after_each_pair_of_neighbours() {
    // The commas end each run, so every pair is followed by its own first run.
    let source = r#"{"a":1,"b":2,"c":3,"d":4}"#;
    let document = adze_example::json_like::grammar::parse_document(source).unwrap();
    let hits = |pattern: &str| {
        let query = compile_query_for_document(pattern, &document).unwrap();
        let hit = query.capture_index("hit").unwrap();
        let matches = query.matches_document(&document).unwrap();
        let captures = matches.iter().flat_map(|found| &found.captures);
        captures
            .filter(|capture| capture.index == hit)
            .map(|capture| document.tree().node(capture.node_id).unwrap().byte_range())
            .collect::<Vec<_>>()
    };
    for pattern in [
        "(Object entries: (Entry) . entries: (Entry) entries: (Entry) @hit)",
        "(Object entries: (Entry) . entries: (Entry) entries: (Entry)+ @hit)",
        "(Object entries: (Entry) . entries: (Entry) @witness entries: (Entry)+ @hit)",
    ] {
        assert_eq!(hits(pattern), [13..18, 19..24], "{pattern}");
    }
    let last = r#"((Object entries: (Entry) . entries: (Entry) entries: (Entry)+ @hit)
        (#eq? @hit "\"d\":4"))"#;
    assert_eq!(hits(last), std::slice::from_ref(&(19..24)));
}

#[test]
fn neighbours_before_a_repeated_capture_do_not_multiply_the_list() {
    let count = 3_000;
    let source = format!("{{{}}}", vec![r#""k":1"#; count].join(","));
    let document = adze_example::json_like::grammar::parse_document(&source).unwrap();
    let query = compile_query_for_document(
        "(Object entries: (Entry) . entries: (Entry) entries: (Entry)+ @hit)",
        &document,
    )
    .unwrap();
    assert_eq!(query.matches_document(&document).unwrap().len(), count - 2);
}

/// The parser adds a node without text where something is missing. That node is
/// flagged as an error too, but `(ERROR)` names only text that was not read.
#[cfg(feature = "glr")]
#[test]
fn an_error_pattern_leaves_out_missing_nodes() {
    let document = adze_example::ambiguous_expr::grammar::parse_document("1 + @").unwrap();
    let mut missing = 0;
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        missing += usize::from(node.is_missing());
        pending.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
    assert_eq!(missing, 1);

    let query = compile_query_for_document("(ERROR) @e", &document).unwrap();
    let matches = query.matches_document(&document).unwrap();
    let found: Vec<_> = (matches.iter().flat_map(|found| &found.captures))
        .map(|capture| document.tree().node(capture.node_id).unwrap().byte_range())
        .map(|range| (range.start, range.end))
        .collect();
    assert_eq!(found, [(4, 5)]);
}
