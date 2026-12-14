//! Gate B4 validated-refusal boundary (#861).
//!
//! Schema-bound query-compilation acceptance (from #861): "Query compilation
//! validates the canonical language schema; execution binds the selected
//! document's source, tree and schema. Absent or mismatched schema fails
//! explicitly rather than reconstructing a competing schema."
//!
//! What this file proves, per row, on current main:
//!
//! - Positive control ("the match"): a query validated against the canonical
//!   schema still compiles AND matches the selected document. The validated
//!   path is not a blanket refusal.
//! - Absent-schema refusal: a grammar reconstructed from bare node-type names
//!   (no rules, no child/field facts — the same reconstruction pattern used by
//!   `query_grammar_for`/`pilot_query_grammar`) still passes the permissive
//!   [`compile_query`] (the failing-before: silent permissive success), but
//!   [`compile_query_validated`] refuses it with a named error.
//! - Mismatched-schema refusal (same names, foreign child facts):
//!   [`compile_query_validated`] refuses with a named error instead of
//!   compiling a query that could only ever silently match nothing.
//! - Mismatched-schema refusal (foreign node type): a query naming another
//!   language's node type fails explicitly with a named error rather than
//!   returning an empty match set.
//!
//! Each refusal row asserts BOTH sides: the permissive compile outcome that
//! would match (proving the query text is meaningful and the refusal is about
//! the schema, not the query shape) and the explicit validated refusal (a
//! named [`QueryError`], never a silent empty result).
//!
//! Scope: this file only ADDS tests. It does not modify the matcher, schemas,
//! grammar definitions, compatibility adapters, or
//! `upstream_query_independent_pilot.rs` (which stays untouched per its own
//! header while its extension-plan step 2 is covered here for the refusal
//! half). No new language packs are added; the arithmetic compatibility
//! language (`adze_example::ts_langs::arithmetic`) already carries real IR
//! rules, so its grammar IS the canonical schema under test.

#![cfg(all(test, feature = "pure-rust", feature = "ts-compat", feature = "query"))]

use adze::parser_v4::Parser as CoreParser;
use adze::query::matcher_v2::QueryMatcher;
use adze::query::{QueryError, compile_query, compile_query_validated};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId};

/// The query under test: the document root with its single operand captured.
const QUERY: &str = "(source_file (expression @side))";
/// A query naming a node type from another language (the JSON pilot's kind).
const FOREIGN_QUERY: &str = "(Entry @entry)";

fn arithmetic_language() -> std::sync::Arc<adze::ts_compat::Language> {
    adze_example::ts_langs::arithmetic()
}

fn parse_arithmetic(source: &str) -> adze::document::AdzeDocument {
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

/// Absent-schema reconstruction: every node-type name is known, but no rule
/// carries child/field facts. Mirrors the `query_grammar_for` /
/// `pilot_query_grammar` pattern that #861 requires to fail explicitly.
fn absent_schema_grammar(language: &adze::ts_compat::Language) -> Grammar {
    let mut grammar = Grammar::new("absent-schema".to_string());
    grammar.rule_names = language.grammar.rule_names.clone();
    for id in language.grammar.rule_names.keys() {
        grammar.rules.entry(*id).or_default();
    }
    grammar
}

/// Mismatched schema: identical node-type names, but foreign child facts —
/// `source_file` admits only the `number` leaf, never `expression`.
fn mismatched_schema_grammar(language: &adze::ts_compat::Language) -> Grammar {
    let mut grammar = Grammar::new("mismatched-schema".to_string());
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
    // `expression` still resolves by name; it just owns no children here.
    grammar.rules.entry(SymbolId(5)).or_default();
    grammar
}

#[test]
fn validated_query_matches_document_on_canonical_schema() {
    // Positive control: the validated path still matches ("the match").
    let language = arithmetic_language();
    let query = compile_query_validated(QUERY, &language.grammar)
        .expect("canonical schema admits the query");
    assert_eq!(query.capture_names(), vec!["side"]);

    let source = "1-2";
    let document = parse_arithmetic(source);
    assert_eq!(
        document.validate_children(),
        Ok(()),
        "selected tree satisfies the consumed child facts"
    );
    let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);
    assert_eq!(matches.len(), 1, "root pattern matches once");
    assert_eq!(matches[0].captures.len(), 1);
    let node = document
        .tree()
        .node(matches[0].captures[0].node_id)
        .expect("captured id resolves");
    assert_eq!(&source[node.byte_range()], source);
}

#[test]
fn absent_schema_refuses_validated_compile() {
    let language = arithmetic_language();
    let absent = absent_schema_grammar(&language);

    // Failing-before: the permissive compile succeeds on the name-only
    // reconstruction, so without validation this query would silently run.
    let permissive = compile_query(QUERY, &absent).expect("permissive compile accepts names alone");
    assert_eq!(permissive.patterns.len(), 1);

    // Passing-after: validation refuses explicitly — a named error, never a
    // silent empty result.
    match compile_query_validated(QUERY, &absent) {
        Err(QueryError::InvalidChild { owner, child }) => {
            assert_eq!(owner, "source_file");
            assert_eq!(child, "expression");
        }
        other => panic!("absent schema must refuse with InvalidChild, got {other:?}"),
    }
}

#[test]
fn mismatched_child_facts_refuse_validated_compile() {
    let language = arithmetic_language();
    let mismatched = mismatched_schema_grammar(&language);

    // Failing-before: the same query text compiles permissively against the
    // foreign child facts and would only ever silently match nothing.
    assert_eq!(
        compile_query(QUERY, &mismatched)
            .expect("permissive compile accepts foreign child facts")
            .patterns
            .len(),
        1
    );

    // Passing-after: validation against the mismatched schema refuses with a
    // named error.
    match compile_query_validated(QUERY, &mismatched) {
        Err(QueryError::InvalidChild { owner, child }) => {
            assert_eq!(owner, "source_file");
            assert_eq!(child, "expression");
        }
        other => panic!("mismatched schema must refuse with InvalidChild, got {other:?}"),
    }

    // Same text, canonical schema: still accepted (control from the positive
    // row, re-asserted to show the schema — not the query — decides).
    assert!(
        compile_query_validated(QUERY, &language.grammar).is_ok(),
        "canonical schema still admits the query text"
    );
}

#[test]
fn foreign_node_type_refuses_explicitly() {
    let language = arithmetic_language();

    // The query is meaningful where its own schema exists: names alone are
    // enough for the permissive compile ("the match" side).
    let mut own_names = Grammar::new("entry-names".to_string());
    own_names
        .rule_names
        .insert(SymbolId(50), "Entry".to_string());
    own_names.rules.entry(SymbolId(50)).or_default();
    assert_eq!(
        compile_query(FOREIGN_QUERY, &own_names)
            .expect("foreign query compiles where its schema exists")
            .patterns
            .len(),
        1
    );

    // Against the arithmetic schema the node type is unknown: both entries
    // refuse with the same named error instead of matching nothing.
    match compile_query(FOREIGN_QUERY, &language.grammar) {
        Err(QueryError::UndefinedNodeType(name)) => assert_eq!(name, "Entry"),
        other => panic!("foreign node type must fail permissive compile, got {other:?}"),
    }
    match compile_query_validated(FOREIGN_QUERY, &language.grammar) {
        Err(QueryError::UndefinedNodeType(name)) => assert_eq!(name, "Entry"),
        other => panic!("foreign node type must fail validated compile, got {other:?}"),
    }
}
