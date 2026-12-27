//! Imported-shape selected-tree coverage beyond the smoke test (#878).
//!
//! The smoke test proves aliases/fields/extras/missing exist on an imported
//! arithmetic shape. This file proves the *selected-tree* behaviours on that
//! same shape together: cursor traversal with field identity, field lookup by
//! name and id, alias-visible vs grammar identity, extra/anonymous handling,
//! and error/missing projection on truncated input.
//!
//! The recovered root is the declared start rule. Partial stack nodes and
//! the missing token at truncated EOF are its children in source order.

#![cfg(all(test, feature = "ts-compat", feature = "pure-rust"))]

use adze::{
    adze_glr_core::SymbolMetadata,
    adze_ir::{FieldId, ProductionId, RuleId, SymbolId},
    ts_compat::{Language, Node, Parser},
};
use std::sync::Arc;

fn symbol_named(lang: &Language, name: &str) -> SymbolId {
    let index = lang
        .table
        .symbol_metadata
        .iter()
        .position(|metadata| metadata.name == name)
        .unwrap_or_else(|| panic!("arithmetic fixture should expose {name:?}"));
    lang.table.symbol_metadata[index].symbol_id
}

fn push_symbol(
    lang: &mut Language,
    name: &str,
    is_visible: bool,
    is_named: bool,
    is_terminal: bool,
    is_extra: bool,
) -> SymbolId {
    let symbol = SymbolId(lang.table.symbol_metadata.len() as u16);
    lang.table.symbol_metadata.push(SymbolMetadata {
        name: name.to_string(),
        is_visible,
        is_named,
        is_supertype: false,
        is_terminal,
        is_extra,
        is_fragile: false,
        symbol_id: symbol,
    });
    lang.table.symbol_count = lang
        .table
        .symbol_count
        .max(lang.table.symbol_metadata.len());
    lang.table
        .index_to_symbol
        .resize(lang.table.symbol_metadata.len(), SymbolId(0));
    lang.table.index_to_symbol[symbol.0 as usize] = symbol;
    symbol
}

/// Imported shape: arithmetic plus left/operator/right fields, outer/inner
/// aliases, and the `-` operator marked as an extra token shape.
fn imported_shape_language() -> (Language, SymbolId, SymbolId, SymbolId) {
    let mut lang = (*adze_example::ts_langs::arithmetic()).clone();
    let source_file = symbol_named(&lang, "source_file");
    let expression = symbol_named(&lang, "expression");
    let operator = symbol_named(&lang, "-");

    for (index, name) in ["left", "operator", "right"].into_iter().enumerate() {
        let field_id = FieldId(index as u16);
        lang.grammar.fields.insert(field_id, name.to_string());
        lang.table.field_names.push(name.to_string());
        lang.table
            .field_map
            .insert((RuleId(2), index as u16), index as u16);
    }
    let subtraction_rule = lang
        .grammar
        .rules
        .get_mut(&expression)
        .and_then(|rules| {
            rules
                .iter_mut()
                .find(|rule| rule.production_id == ProductionId(2))
        })
        .expect("arithmetic fixture should expose subtraction expression rule");
    subtraction_rule.fields = vec![(FieldId(0), 0), (FieldId(1), 1), (FieldId(2), 2)];

    let outer_alias = push_symbol(&mut lang, "binary_expression", true, true, false, false);
    let inner_alias = push_symbol(&mut lang, "literal_expression", true, true, false, false);
    lang.table.symbol_metadata[operator.0 as usize].is_extra = true;

    let source_file_rule = lang
        .table
        .rules
        .iter()
        .position(|rule| rule.lhs == source_file && rule.rhs_len == 1)
        .expect("arithmetic fixture should reduce source_file from expression");
    lang.table
        .alias_sequences
        .resize_with(2.max(source_file_rule) + 1, Vec::new);
    lang.table.alias_sequences[source_file_rule] = vec![Some(outer_alias)];
    lang.table.alias_sequences[2] = vec![Some(inner_alias), None, Some(inner_alias)];

    (lang, expression, outer_alias, inner_alias)
}

fn parse_imported(source: &str) -> (Arc<Language>, adze::ts_compat::Tree) {
    let (lang, ..) = imported_shape_language();
    let lang = Arc::new(lang);
    let mut parser = Parser::new();
    parser
        .set_language(Arc::clone(&lang))
        .expect("language should install");
    let tree = parser.parse(source, None).expect("fixture should parse");
    (lang, tree)
}

#[test]
fn imported_selected_tree_cursor_fields_and_alias_identity_agree() {
    let (lang, expression_symbol, outer_alias, inner_alias) = imported_shape_language();
    let lang = Arc::new(lang);
    let mut parser = Parser::new();
    parser
        .set_language(Arc::clone(&lang))
        .expect("language should install");
    let source = "1-2";
    let tree = parser.parse(source, None).expect("fixture should parse");
    let root = tree.root_node();

    // Alias-visible identity and S-expression on the imported shape.
    assert_eq!(
        root.to_sexp(),
        "(source_file (binary_expression left: (literal_expression (number)) right: (literal_expression (number))))"
    );
    let expression = root.child(0).expect("root should expose expression");
    assert_eq!(expression.kind(), "binary_expression");
    assert_eq!(expression.kind_id(), outer_alias.0);
    assert_eq!(expression.grammar_name(), "expression");
    assert_eq!(expression.grammar_id(), expression_symbol.0);

    // Field lookup by name and by id must agree.
    for (name, id, text) in [("left", 1u16, "1"), ("operator", 2, "-"), ("right", 3, "2")] {
        let by_name = expression
            .child_by_field_name(name)
            .unwrap_or_else(|| panic!("field {name} should resolve by name"));
        let by_id = expression
            .child_by_field_id(id)
            .unwrap_or_else(|| panic!("field {name} should resolve by id {id}"));
        assert_eq!(by_name.kind_id(), by_id.kind_id());
        assert_eq!(by_name.text(source.as_bytes()), text);
        assert_eq!(by_name.field_name(), Some(name));
    }
    assert!(expression.child_by_field_name("missing").is_none());
    assert!(expression.child_by_field_id(0).is_none());
    assert_eq!(lang.field_count(), 3);
    assert_eq!(lang.field_name_for_id(2), Some("operator"));
    assert_eq!(lang.field_id_for_name("right").map(|id| id.get()), Some(3));

    // Cursor traversal carries the same field/alias facts as node lookup.
    let mut cursor = root.walk();
    assert_eq!(cursor.node().kind(), "source_file");
    assert_eq!(cursor.depth(), 0);
    assert!(cursor.field_name().is_none());
    assert!(cursor.goto_first_child());
    assert_eq!(cursor.node().kind(), "binary_expression");
    assert_eq!(cursor.node().kind_id(), outer_alias.0);
    assert_eq!(cursor.node().grammar_id(), expression_symbol.0);
    assert_eq!(cursor.depth(), 1);

    assert!(cursor.goto_first_child());
    assert_eq!(cursor.node().kind(), "literal_expression");
    assert_eq!(cursor.node().kind_id(), inner_alias.0);
    assert_eq!(cursor.node().grammar_name(), "expression");
    assert_eq!(cursor.field_name(), Some("left"));
    assert_eq!(cursor.field_id().map(|id| id.get()), Some(1));
    assert_eq!(cursor.depth(), 2);

    assert!(cursor.goto_next_sibling());
    assert_eq!(cursor.node().kind(), "-");
    assert_eq!(cursor.field_name(), Some("operator"));
    assert_eq!(cursor.field_id().map(|id| id.get()), Some(2));
    assert!(!cursor.node().is_named(), "operator is anonymous");
    assert!(cursor.node().is_extra(), "operator is the extra shape");

    assert!(cursor.goto_next_sibling());
    assert_eq!(cursor.node().kind(), "literal_expression");
    assert_eq!(cursor.field_name(), Some("right"));
    assert!(!cursor.goto_next_sibling());
    assert!(cursor.goto_parent());
    assert_eq!(cursor.node().kind(), "binary_expression");
    assert!(cursor.goto_parent());
    assert_eq!(cursor.node().kind(), "source_file");
    assert!(!cursor.goto_parent());

    // Named-child indexing skips the anonymous extra operator.
    assert_eq!(expression.child_count(), 3);
    assert_eq!(expression.named_child_count(), 2);
    assert_eq!(
        expression
            .named_child(0)
            .map(|node| node.kind().to_string()),
        Some("literal_expression".to_string())
    );
    assert_eq!(
        expression
            .named_child(1)
            .map(|node| node.text(source.as_bytes())),
        Some("2".to_string())
    );
    assert!(expression.named_child(2).is_none());
    let operator = expression.child(1).expect("operator child");
    assert_eq!(
        operator
            .next_named_sibling()
            .map(|node| node.text(source.as_bytes())),
        Some("2".to_string())
    );
    assert_eq!(
        operator
            .prev_named_sibling()
            .map(|node| node.text(source.as_bytes())),
        Some("1".to_string())
    );
}

#[test]
fn imported_selected_tree_error_missing_facts_on_truncated_input() {
    let (_lang, tree) = parse_imported("1-");
    let root = tree.root_node();

    assert_eq!(root.kind(), "source_file");
    assert!(tree.has_errors());
    assert!(tree.error_count() > 0);
    assert!(root.has_error());
    assert!(!root.is_missing());

    let mut missing: Vec<Node<'_>> = Vec::new();
    fn collect<'tree>(node: Node<'tree>, missing: &mut Vec<Node<'tree>>) {
        if node.is_missing() {
            missing.push(node);
        }
        for index in 0..node.child_count() {
            collect(node.child(index).expect("child index valid"), missing);
        }
    }
    collect(root, &mut missing);
    assert_eq!(missing.len(), 1, "one synthetic missing node at EOF");
    let missing_node = missing[0];
    assert!(missing_node.is_error());
    assert!(missing_node.is_missing());
    assert!(missing_node.has_error());
    assert_eq!(missing_node.byte_range(), 2..2);
    assert_eq!(missing_node.start_byte(), missing_node.end_byte());

    // The missing node is reachable through the cursor and descendant lookup.
    assert_eq!(
        root.descendant_for_byte_range(2, 2)
            .map(|node| node.kind().to_string()),
        Some(missing_node.kind().to_string())
    );
    let mut cursor = root.walk();
    let mut visited_missing = false;
    let mut guard = 0;
    loop {
        guard += 1;
        assert!(guard < 16, "cursor walk on recovered tree must terminate");
        if cursor.node().is_missing() {
            visited_missing = true;
            assert_eq!(cursor.node().byte_range(), 2..2);
        }
        if cursor.goto_first_child() {
            continue;
        }
        let mut climbed = false;
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                climbed = true;
                break;
            }
        }
        if climbed {
            break;
        }
    }
    assert!(visited_missing, "cursor should visit the missing node");

    // Error/missing S-expression output is deterministic.
    assert!(
        root.to_sexp().contains("(MISSING)"),
        "sexp: {}",
        root.to_sexp()
    );
    assert_eq!(root.to_sexp(), root.to_sexp());
}

#[test]
#[cfg(feature = "query")]
fn a_token_alias_hides_the_nonterminal_from_queries() {
    use adze::{
        adze_glr_core::{FirstFollowSets, build_lr1_automaton},
        adze_ir::{TokenPattern, builder::GrammarBuilder},
        parser_v4::Parser as NativeParser,
        query::compile_query_for_document,
    };
    let mut grammar = GrammarBuilder::new("aliased_wrapper")
        .token("letter", "a")
        .rule("expr", vec!["atom"])
        .rule("atom", vec!["letter"])
        .start("expr")
        .build();
    let (&letter, token) = grammar.tokens.iter_mut().next().unwrap();
    token.pattern = TokenPattern::String("a".into());
    // A quoted token is named after its text, as in imported grammars.
    token.name = "a".into();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &ff).unwrap();
    table.alias_sequences = vec![vec![Some(letter)], vec![Some(letter)]];
    let mut parser = NativeParser::new(grammar, table, "aliased_wrapper".into());
    let doc = parser.parse_document("a").unwrap();
    let wrapper = doc.tree().root().child(0).unwrap();
    assert_eq!(wrapper.grammar_name(), Some("atom"));
    assert_eq!(wrapper.kind_id(), letter);
    assert!(!wrapper.is_named());
    assert!(wrapper.is_terminal());
    // Queries see the shown token, as in Tree-sitter, and not the rule.
    let token = compile_query_for_document(r#"(expr "a" @x)"#, &doc).unwrap();
    let found = token.matches_document(&doc).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].captures[0].node_id, wrapper.node_id());
    for pattern in ["(expr (atom @x))", r#"(atom "a")"#] {
        let hidden = compile_query_for_document(pattern, &doc).unwrap();
        assert!(hidden.matches_document(&doc).unwrap().is_empty());
    }
}

#[test]
fn test_unresolved_alias_keeps_id_and_uses_native_grammar_presentation() {
    use adze::{
        adze_glr_core::{FirstFollowSets, build_lr1_automaton},
        adze_ir::{TokenPattern, builder::GrammarBuilder},
        parser_v4::Parser as NativeParser,
        ts_compat::Tree,
    };

    let mut grammar = GrammarBuilder::new("alias_fallback")
        .token("letter", "a")
        .rule("expr", vec!["letter"])
        .start("expr")
        .build();
    let (&letter, token) = grammar.tokens.iter_mut().next().unwrap();
    token.pattern = TokenPattern::String("a".into());
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &ff).unwrap();
    #[cfg(feature = "query")]
    {
        use adze::query::{compile_query, compile_query_for_document, matcher_v2::QueryMatcher};
        let mut known = table.clone();
        known.alias_sequences = vec![vec![grammar.start_symbol]];
        let mut parser = NativeParser::new(grammar.clone(), known, "alias_fallback".into());
        let doc = parser.parse_document("a").unwrap();
        let child = doc.tree().root().child(0).unwrap();
        assert_eq!(child.grammar_id(), letter);
        assert!(child.is_named());
        assert_eq!(child.kind_name(), Some("expr"));
        // Queries see the named alias, not the token "letter" under it.
        assert!(compile_query_for_document("(letter @x)", &doc).is_err());
        let op = compile_query("(expr (letter @x))", &grammar).unwrap();
        assert!(
            QueryMatcher::new(&op, "a", &[])
                .matches_document(&doc)
                .is_empty()
        );
        let lit = compile_query_for_document(r#"(expr "a")"#, &doc).unwrap();
        assert!(lit.matches_document(&doc).unwrap().is_empty());
        let shown = compile_query_for_document("(expr (expr) @x)", &doc).unwrap();
        assert_eq!(shown.matches_document(&doc).unwrap().len(), 1);
    }
    let alias = SymbolId(65_000);
    table.alias_sequences = vec![vec![Some(alias)]];
    // Keep the literal in the grammar while testing the projected extra flag.
    let meta = table
        .symbol_metadata
        .iter_mut()
        .find(|m| m.symbol_id == letter)
        .unwrap();
    meta.is_extra = true;
    let mut parser = NativeParser::new(grammar.clone(), table.clone(), "alias_fallback".into());
    let document = parser.parse_document("a").unwrap();
    let native = document.tree().root().child(0).unwrap();
    assert_eq!(native.kind_id(), alias);
    assert_eq!(native.kind_name(), Some("letter"));
    assert!(!native.is_named());
    assert!(native.is_extra());
    #[cfg(feature = "query")]
    {
        use adze::query::compile_query_for_document;

        let root_query = compile_query_for_document("(expr @root)", &document).unwrap();
        assert_eq!(root_query.matches_document(&document).unwrap().len(), 1);
        // The literal remains a terminal but the grammar marks it as an extra.
        let literal = compile_query_for_document(r#"(expr "a")"#, &document).unwrap();
        assert!(literal.matches_document(&document).unwrap().is_empty());
    }

    let tree = Tree::from_document(
        Arc::new(Language::new("alias_fallback", grammar, table)),
        &document,
    );
    let root = tree.root_node();
    let child = root.child(0).unwrap();
    assert_eq!(child.kind_id(), alias.0);
    assert_eq!(child.grammar_id(), letter.0);
    assert_eq!(child.kind(), "letter");
    assert_eq!(child.grammar_name(), "letter");
    assert_eq!(child.is_named(), native.is_named());
    assert_eq!(child.is_extra(), native.is_extra());
    assert_eq!(root.named_child_count(), 0);
    assert_eq!(root.to_sexp(), "(expr)");
}
