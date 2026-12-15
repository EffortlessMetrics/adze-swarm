//! Execution-time query/schema binding (#1464).
//!
//! Compile-time schema refusal is pinned by `query_validated_refusal.rs`
//! (#1150/#1455): a query is checked against the canonical schema when it is
//! compiled. The execution-time half is what this file pins. Before #1464,
//! `matches_document` took no schema handle, so a query compiled against one
//! schema and run against a document from another could only surface as an
//! empty capture list — the same result as "the pattern did not match".
//!
//! Chosen option: **A**, a schema-carrying document entry. Every query
//! compiled by [`compile_query`] records a [`QuerySchemaIdentity`] (language
//! name plus a digest of the canonical, name-keyed field/child/subtype facts)
//! and the kind name of every symbol its patterns reference.
//! [`QueryMatcher::matches_document_checked`] verifies that binding against the
//! document before matching and returns a structured [`QuerySchemaError`] on
//! any mismatch. The pre-existing [`QueryMatcher::matches_document`] remains
//! the unchecked adapter and is documented as lossy on a mismatch; it is kept
//! here only to record the exact behavior #1464 reports.
//!
//! Rows:
//!
//! - positive control: a query compiled against the arithmetic schema matches
//!   a document parsed from that same schema;
//! - foreign language: the unchecked entry returns empty (the #1464
//!   false-green, verbatim) while the checked entry refuses with
//!   `LanguageMismatch`;
//! - renumbered same-name schema: `UnknownKind`, because the pattern's symbol
//!   ids exist for no kind (a name-only identity would have accepted this);
//! - relabelled kind: `KindMismatch`, because the symbol id denotes another
//!   kind in the document;
//! - same-name foreign child facts: `SchemaMismatch`, because the canonical
//!   facts differ while the names agree;
//! - unbound query: `UnboundQuery`, absent identity fails closed;
//! - genuine no-match under a verified binding: `Ok(empty)`, and the caller can
//!   tell it apart from every refusal above.

#![cfg(all(test, feature = "pure-rust", feature = "ts-compat", feature = "query"))]

use adze::document::AdzeDocument;
use adze::parser_v4::Parser as CoreParser;
use adze::query::matcher_v2::QueryMatcher;
use adze::query::{QuerySchemaError, QuerySchemaIdentity, compile_query};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId};

/// The query under test: the document root with its single operand captured.
const QUERY: &str = "(source_file (expression @side))";
/// Same schema, same source, structurally impossible: the root has one child.
const NO_MATCH_QUERY: &str = "(source_file (expression @side) (expression))";

fn arithmetic_language() -> std::sync::Arc<adze::ts_compat::Language> {
    adze_example::ts_langs::arithmetic()
}

fn parse_arithmetic(source: &str) -> AdzeDocument {
    let language = arithmetic_language();
    let mut parser = CoreParser::new(
        language.grammar.clone(),
        language.table.clone(),
        language.name.clone(),
    );
    parser
        .parse_document(source)
        .expect("arithmetic fixture parses")
}

/// Same node-type names in a fresh id space, named as another language.
///
/// This is the shape a prepared table or a foreign grammar revision produces:
/// the query text still compiles, but its pattern symbols address no kind in
/// the document.
fn foreign_language_schema(language: &adze::ts_compat::Language) -> Grammar {
    let mut grammar = Grammar::new("renumbered".to_string());
    for (offset, name) in language.grammar.rule_names.values().enumerate() {
        let id = SymbolId(100 + offset as u16);
        grammar.rule_names.insert(id, name.clone());
        grammar.rules.entry(id).or_default();
    }
    grammar
}

/// Same language name, same kind names, different symbol ids.
fn renumbered_schema() -> Grammar {
    let mut grammar = Grammar::new("arithmetic".to_string());
    for (id, name) in [(100u16, "source_file"), (101, "expression")] {
        grammar.rule_names.insert(SymbolId(id), name.to_string());
        grammar.rules.entry(SymbolId(id)).or_default();
    }
    grammar
}

/// Same language name, `expression` bound to the id the document uses for
/// `number`: the id exists, but it denotes another kind.
fn relabelled_schema() -> Grammar {
    let mut grammar = Grammar::new("arithmetic".to_string());
    for (id, name) in [(6u16, "source_file"), (4, "expression")] {
        grammar.rule_names.insert(SymbolId(id), name.to_string());
        grammar.rules.entry(SymbolId(id)).or_default();
    }
    grammar
}

/// Same language name and kind ids, foreign child facts: `source_file` admits
/// only the `number` leaf, never `expression`.
fn foreign_child_facts_schema(language: &adze::ts_compat::Language) -> Grammar {
    let mut grammar = Grammar::new("arithmetic".to_string());
    grammar.rule_names = language.grammar.rule_names.clone();
    grammar.tokens = language.grammar.tokens.clone();
    grammar.rules.insert(
        SymbolId(6),
        vec![Rule {
            lhs: SymbolId(6),
            rhs: vec![Symbol::Terminal(SymbolId(4))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        }],
    );
    grammar.rules.entry(SymbolId(5)).or_default();
    grammar
}

#[test]
fn bound_query_matches_the_schema_it_was_compiled_against() {
    let language = arithmetic_language();
    let query = compile_query(QUERY, &language.grammar).expect("canonical schema compiles");
    let source = "1-2";
    let document = parse_arithmetic(source);

    // The recorded binding is the schema the query was compiled against, and
    // both projections agree on it.
    let recorded = query
        .schema_identity
        .as_ref()
        .expect("compile_query records a schema identity");
    assert_eq!(recorded.language(), "arithmetic");
    assert_eq!(
        *recorded,
        QuerySchemaIdentity::of_grammar(&language.grammar)
    );
    assert_eq!(
        QuerySchemaIdentity::of_language(document.language()),
        Some(recorded.clone()),
        "grammar-side and document-side canonical projections agree"
    );

    let matcher = QueryMatcher::new(&query, source, &[]);
    assert_eq!(matcher.verify_document_schema(&document), Ok(()));
    let matches = matcher
        .matches_document_checked(&document)
        .expect("verified binding matches");
    assert_eq!(matches.len(), 1, "root pattern matches once");
    assert_eq!(matches[0].captures.len(), 1);
}

#[test]
fn foreign_language_refuses_instead_of_returning_empty() {
    let language = arithmetic_language();
    let source = "1-2";
    let document = parse_arithmetic(source);

    let foreign = foreign_language_schema(&language);
    let query = compile_query(QUERY, &foreign).expect("names alone still compile");
    let matcher = QueryMatcher::new(&query, source, &[]);

    // The #1464 false-green, verbatim: today's document entry reports the
    // mismatch as an ordinary empty capture list.
    assert_eq!(
        matcher.matches_document(&document),
        Vec::new(),
        "unchecked entry still cannot distinguish a mismatch from no-match"
    );

    // The checked entry refuses explicitly.
    assert_eq!(
        matcher.matches_document_checked(&document),
        Err(QuerySchemaError::LanguageMismatch {
            query: "renumbered".to_string(),
            document: "arithmetic".to_string(),
        })
    );
}

#[test]
fn renumbered_same_name_schema_refuses_unknown_kind() {
    let source = "1-2";
    let document = parse_arithmetic(source);
    let query = compile_query(QUERY, &renumbered_schema()).expect("names alone still compile");

    // The language name alone would accept this pair; the recorded kind
    // binding does not.
    assert_eq!(
        query.schema_identity.as_ref().unwrap().language(),
        "arithmetic"
    );
    assert_eq!(
        QueryMatcher::new(&query, source, &[]).matches_document_checked(&document),
        Err(QuerySchemaError::UnknownKind {
            name: "source_file".to_string(),
        })
    );
}

#[test]
fn relabelled_kind_refuses_kind_mismatch() {
    let source = "1-2";
    let document = parse_arithmetic(source);
    let query = compile_query(QUERY, &relabelled_schema()).expect("names alone still compile");

    assert_eq!(
        QueryMatcher::new(&query, source, &[]).matches_document_checked(&document),
        Err(QuerySchemaError::KindMismatch {
            symbol: SymbolId(4),
            expected: "expression".to_string(),
            actual: "number".to_string(),
        })
    );
}

#[test]
fn same_name_foreign_child_facts_refuse_schema_mismatch() {
    let language = arithmetic_language();
    let source = "1-2";
    let document = parse_arithmetic(source);
    let query =
        compile_query(QUERY, &foreign_child_facts_schema(&language)).expect("permissive compile");

    assert_eq!(
        QueryMatcher::new(&query, source, &[]).matches_document_checked(&document),
        Err(QuerySchemaError::SchemaMismatch {
            language: "arithmetic".to_string(),
        })
    );
}

#[test]
fn unbound_query_refuses_instead_of_matching() {
    let language = arithmetic_language();
    let source = "1-2";
    let document = parse_arithmetic(source);
    let mut query = compile_query(QUERY, &language.grammar).expect("canonical schema compiles");
    // A query parsed without binding, or built by hand, has no identity to
    // verify; absence must fail closed rather than be treated as "no schema,
    // so anything goes".
    query.schema_identity = None;
    query.kind_names.clear();

    assert_eq!(
        QueryMatcher::new(&query, source, &[]).matches_document_checked(&document),
        Err(QuerySchemaError::UnboundQuery)
    );
}

#[test]
fn genuine_no_match_returns_empty_under_a_verified_binding() {
    let language = arithmetic_language();
    let source = "1-2";
    let document = parse_arithmetic(source);
    let query =
        compile_query(NO_MATCH_QUERY, &language.grammar).expect("canonical schema compiles");
    let matcher = QueryMatcher::new(&query, source, &[]);

    assert_eq!(matcher.verify_document_schema(&document), Ok(()));
    assert_eq!(
        matcher.matches_document_checked(&document),
        Ok(Vec::new()),
        "a verified query that genuinely does not match stays an empty Ok"
    );
}

#[test]
fn refusal_and_genuine_no_match_are_distinguishable_by_the_caller() {
    let language = arithmetic_language();
    let source = "1-2";
    let document = parse_arithmetic(source);

    let mismatched = compile_query(QUERY, &foreign_language_schema(&language)).unwrap();
    let matched_nothing = compile_query(NO_MATCH_QUERY, &language.grammar).unwrap();

    let refused = QueryMatcher::new(&mismatched, source, &[]).matches_document_checked(&document);
    let empty =
        QueryMatcher::new(&matched_nothing, source, &[]).matches_document_checked(&document);

    match (refused, empty) {
        (Err(QuerySchemaError::LanguageMismatch { .. }), Ok(matches)) => assert!(
            matches.is_empty(),
            "a verified, genuinely non-matching query returns an empty capture list"
        ),
        other => {
            panic!("a refusal and a genuine no-match must stay distinguishable, got {other:?}")
        }
    }
}

#[test]
fn test_checked_range_requires_shared_bytes_with_the_selected_node() {
    let language = arithmetic_language();
    let document = parse_arithmetic("12-34");
    let query = adze::query::compile_query_validated("(number) @value", &language.grammar)
        .expect("the number kind is declared");
    let matcher = QueryMatcher::new(&query, document.source_text(), &[]);
    let all = matcher.matches_document_checked(&document).unwrap();
    let spans: Vec<_> = all
        .iter()
        .map(|matched| {
            let [capture] = matched.captures.as_slice() else {
                panic!("expected one number capture");
            };
            document.tree().node(capture.node_id).unwrap().byte_range()
        })
        .collect();
    assert_eq!(spans, [0..2, 3..5]);

    let selected = all[0].captures[0].node_id;
    let run = |root, range, root_only| {
        matcher
            .matches_document_with_options_checked(&document, root, Some(&range), root_only)
            .unwrap()
    };
    assert_eq!(run(None, 1..2, false), all[..1]);
    assert_eq!(run(None, 3..4, false), all[1..]);
    assert_eq!(run(Some(selected), 1..2, true), all[..1]);
    assert!(run(None, 2..3, false).is_empty(), "only the minus sign");
    assert!(run(Some(selected), 2..3, true).is_empty());
    assert!(run(None, 1..1, false).is_empty());
    assert!(run(None, 5..6, false).is_empty());
}
