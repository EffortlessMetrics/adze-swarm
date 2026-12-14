// Query compiler - compiles query strings into Query objects
use super::ast::Query;
use super::parser::QueryParser;
use super::schema_identity::{bind_query, kind_name};
use adze_ir::Grammar;

/// Compile a query string into a Query object.
///
/// The returned query records the schema it was compiled against (see
/// [`Query::schema_identity`]) and the kind name of every symbol its patterns
/// reference, so a document-backed checked match can refuse a query/document
/// schema mismatch instead of returning an empty capture list.
pub fn compile_query(source: &str, grammar: &Grammar) -> Result<Query, super::QueryError> {
    let parser = QueryParser::new(source, grammar);
    let mut query = parser.parse()?;
    bind_query(&mut query, grammar);
    Ok(query)
}

/// Compile a query and validate it against the canonical schema.
///
/// This is the node-types consumer for queries: field names must be
/// granted to the owner, child/field target kinds must be admitted by the
/// owner's `fields`/`children` (directly or through `subtypes`), and a
/// `+`/`*`/`?` quantifier is accepted only where the corresponding field
/// or child is a repeat/optional carrier (`multiple` / not `required`).
/// The permissive [`compile_query`] remains for legacy grammars whose
/// patterns predate canonical child facts.
pub fn compile_query_validated(
    source: &str,
    grammar: &Grammar,
) -> Result<Query, super::QueryError> {
    let query = compile_query(source, grammar)?;
    for pattern in &query.patterns {
        validate_node(&pattern.root, grammar, &query)?;
    }
    Ok(query)
}

fn leaf_ids(targets: &[adze_ir::Symbol]) -> Vec<adze_ir::SymbolId> {
    targets
        .iter()
        .filter_map(|target| match target {
            adze_ir::Symbol::Terminal(id)
            | adze_ir::Symbol::NonTerminal(id)
            | adze_ir::Symbol::External(id) => Some(*id),
            _ => None,
        })
        .collect()
}

fn admitted(candidate: adze_ir::SymbolId, targets: &[adze_ir::SymbolId], query: &Query) -> bool {
    targets.iter().any(|target| {
        candidate == *target
            || query
                .subtype_targets
                .get(target)
                .is_some_and(|subs| subs.contains(&candidate))
            || query
                .subtype_targets
                .get(&candidate)
                .is_some_and(|subs| subs.contains(target))
    })
}

fn check_quantifier(
    owner: adze_ir::SymbolId,
    child: &super::ast::PatternNode,
    multiple: bool,
    required: bool,
    grammar: &Grammar,
) -> Result<(), super::QueryError> {
    use super::ast::Quantifier;
    let (quantifier, ok) = match child.quantifier {
        Quantifier::One => return Ok(()),
        Quantifier::Optional => ("?", !required),
        Quantifier::Plus => ("+", multiple),
        Quantifier::Star => ("*", multiple),
    };
    if ok {
        Ok(())
    } else {
        Err(super::QueryError::InvalidQuantifier {
            owner: kind_name(grammar, owner),
            child: kind_name(grammar, child.symbol),
            quantifier,
        })
    }
}

fn validate_node(
    node: &super::ast::PatternNode,
    grammar: &Grammar,
    query: &Query,
) -> Result<(), super::QueryError> {
    use super::ast::PatternChild;
    let fields = adze_tablegen::field_schema::field_semantics_for_grammar(grammar);
    let children = adze_tablegen::field_schema::child_semantics_for_grammar(grammar);
    for (field_name, child) in &node.fields {
        let facts = fields
            .get(&node.symbol)
            .and_then(|owner_fields| owner_fields.get(field_name))
            .ok_or_else(|| super::QueryError::InvalidField(field_name.clone()))?;
        if !admitted(child.symbol, &leaf_ids(&facts.targets), query) {
            return Err(super::QueryError::InvalidChild {
                owner: kind_name(grammar, node.symbol),
                child: kind_name(grammar, child.symbol),
            });
        }
        check_quantifier(node.symbol, child, facts.multiple, facts.required, grammar)?;
        validate_node(child, grammar, query)?;
    }
    for child in &node.children {
        if let PatternChild::Node(child) = child {
            // An unfielded child pattern matches a tree child regardless
            // of whether that child also carries a field, so admission
            // comes from the unfielded carriers or any field carrier.
            let mut carriers: Vec<(bool, bool)> = Vec::new();
            if let Some(facts) = children.get(&node.symbol)
                && admitted(child.symbol, &leaf_ids(&facts.targets), query)
            {
                carriers.push((facts.multiple, facts.required));
            }
            if let Some(owner_fields) = fields.get(&node.symbol) {
                for facts in owner_fields.values() {
                    if admitted(child.symbol, &leaf_ids(&facts.targets), query) {
                        carriers.push((facts.multiple, facts.required));
                    }
                }
            }
            if carriers.is_empty() {
                return Err(super::QueryError::InvalidChild {
                    owner: kind_name(grammar, node.symbol),
                    child: kind_name(grammar, child.symbol),
                });
            }
            let multiple = carriers.iter().any(|carrier| carrier.0);
            let required = carriers.iter().all(|carrier| carrier.1);
            check_quantifier(node.symbol, child, multiple, required, grammar)?;
            validate_node(child, grammar, query)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::QueryError;
    use crate::query::ast::PatternChild;
    use adze_ir::{Grammar, SymbolId, Token, TokenPattern};

    fn create_test_grammar() -> Grammar {
        use adze_ir::{Rule, Symbol};

        let mut grammar = Grammar::new("test".to_string());

        // Add some test tokens
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "identifier".to_string(),
                pattern: TokenPattern::Regex("[a-zA-Z]+".to_string()),
                fragile: false,
            },
        );

        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex("[0-9]+".to_string()),
                fragile: false,
            },
        );

        // Add actual rules
        grammar.rules.entry(SymbolId(10)).or_default().push(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::NonTerminal(SymbolId(1))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: adze_ir::ProductionId(0),
        });

        grammar.rules.entry(SymbolId(11)).or_default().push(Rule {
            lhs: SymbolId(11),
            rhs: vec![Symbol::NonTerminal(SymbolId(10))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: adze_ir::ProductionId(1),
        });

        // Add rule names
        grammar
            .rule_names
            .insert(SymbolId(1), "identifier".to_string());
        grammar.rule_names.insert(SymbolId(2), "number".to_string());
        grammar
            .rule_names
            .insert(SymbolId(10), "expression".to_string());
        grammar
            .rule_names
            .insert(SymbolId(11), "statement".to_string());

        // Add field names to grammar and statement rule
        use adze_ir::FieldId;
        grammar.fields.insert(FieldId(1), "value".to_string());
        if let Some(rules) = grammar.rules.get_mut(&SymbolId(11))
            && let Some(rule) = rules.get_mut(0)
        {
            rule.fields.push((FieldId(1), 0));
        }

        grammar
    }

    #[test]
    fn test_simple_query() {
        let grammar = create_test_grammar();
        let query_str = r#"(expression)"#;

        let query = compile_query(query_str, &grammar).unwrap();
        assert_eq!(query.patterns.len(), 1);
        assert_eq!(query.capture_count(), 0);
    }

    #[test]
    fn test_query_with_capture() {
        let grammar = create_test_grammar();
        let query_str = r#"(expression @expr)"#;

        let query = compile_query(query_str, &grammar).unwrap();
        assert_eq!(query.patterns.len(), 1);
        assert_eq!(query.capture_count(), 1);
        assert_eq!(query.capture_index("expr"), Some(0));
    }

    #[test]
    fn test_query_with_tree_sitter_postfix_capture() {
        let grammar = create_test_grammar();
        let query_str = r#"(expression) @expr"#;

        let query = compile_query(query_str, &grammar).unwrap();
        assert_eq!(query.patterns.len(), 1);
        assert_eq!(query.capture_count(), 1);
        assert_eq!(query.capture_index("expr"), Some(0));
    }

    #[test]
    fn test_query_with_field() {
        let grammar = create_test_grammar();
        let query_str = r#"(statement value: (expression))"#;

        match compile_query(query_str, &grammar) {
            Ok(query) => assert_eq!(query.patterns.len(), 1),
            Err(QueryError::SyntaxError { position, message }) => {
                // println!("Query string: '{}'", query_str);
                // println!(
                //     "Error at position {}: '{}'",
                //     position,
                //     &query_str[..position]
                // );
                // println!("Rest of query: '{}'", &query_str[position..]);
                panic!(
                    "Query compilation failed at position {}: {}",
                    position, message
                );
            }
            Err(e) => panic!("Query compilation failed: {:?}", e),
        }
    }

    #[test]
    fn test_query_field_is_sequenced_between_unfielded_children() {
        let grammar = create_test_grammar();
        let query = compile_query(
            "(statement (identifier) value: (expression) (number))",
            &grammar,
        )
        .unwrap();
        let root = &query.patterns[0].root;
        assert_eq!(root.children.len(), 3);
        assert!(matches!(root.children[0], PatternChild::Node(_)));
        assert!(matches!(
            &root.children[1],
            PatternChild::Field { name, .. } if name == "value"
        ));
        assert!(matches!(root.children[2], PatternChild::Node(_)));
        let field_names: Vec<&str> = root.fields.keys().map(String::as_str).collect();
        assert_eq!(field_names, ["value"]);
    }

    #[test]
    fn test_query_with_predicate() {
        let grammar = create_test_grammar();
        let query_str = r#"
            (expression @expr)
            (#eq? @expr "test")
        "#;

        match compile_query(query_str, &grammar) {
            Ok(query) => {
                assert_eq!(query.patterns.len(), 1);
                assert_eq!(query.patterns[0].predicates.len(), 1);
            }
            Err(QueryError::SyntaxError { position, message }) => {
                // println!("Query string: '{}'", query_str);
                // println!(
                // "Error at position {}: '{}'",
                // position,
                // &query_str[..position.min(query_str.len())]
                // );
                // println!(
                // "Rest of query: '{}'",
                // &query_str[position.min(query_str.len())..]
                // );
                // println!(
                // "Character at position: {:?}",
                // query_str.chars().nth(position)
                // );
                panic!(
                    "Query compilation failed at position {}: {}",
                    position, message
                );
            }
            Err(e) => panic!("Query compilation failed: {:?}", e),
        }
    }

    #[test]
    fn test_query_with_quantifiers() {
        let grammar = create_test_grammar();
        let query_str = r#"(expression (identifier)+ (number)?)"#;

        match compile_query(query_str, &grammar) {
            Ok(query) => assert_eq!(query.patterns.len(), 1),
            Err(QueryError::SyntaxError { position, message }) => {
                // println!("Query string: '{}'", query_str);
                // println!(
                //     "Error at position {}: '{}'",
                //     position,
                //     &query_str[..position]
                // );
                // println!("Rest of query: '{}'", &query_str[position..]);
                // println!(
                // "Character at position: {:?}",
                // query_str.chars().nth(position)
                // );
                panic!(
                    "Query compilation failed at position {}: {}",
                    position, message
                );
            }
            Err(e) => panic!("Query compilation failed: {:?}", e),
        }
    }

    #[test]
    fn test_invalid_match_regex_is_structured_compile_error() {
        let grammar = create_test_grammar();
        for predicate in ["#match?", "#not-match?"] {
            let query_str = format!(r#"(identifier) @name ({predicate} @name "[")"#);
            let expected_position = query_str.find("\"[\"").unwrap();
            match compile_query(&query_str, &grammar) {
                Err(QueryError::RegexError {
                    position,
                    pattern,
                    message,
                }) => {
                    assert_eq!(position, expected_position);
                    assert_eq!(pattern, "[");
                    assert!(!message.is_empty());
                }
                other => panic!("expected structured RegexError, got {other:?}"),
            }
        }
    }

    #[test]
    fn test_valid_match_regex_compiles() {
        let grammar = create_test_grammar();
        let query = compile_query(r#"(identifier) @name (#match? @name "a|ab")"#, &grammar)
            .expect("valid full-string regex must compile");
        assert_eq!(query.patterns[0].predicates.len(), 1);
    }

    fn consumer_grammar() -> Grammar {
        use adze_ir::{FieldId, ProductionId, Rule, Symbol, Token, TokenPattern};
        let mut grammar = Grammar::new("consumer".to_string());
        for (id, name) in [(1u16, "num"), (2, "word")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::Regex("[a-z0-9]+".to_string()),
                    fragile: false,
                },
            );
        }
        for (id, name) in [
            (10u16, "list"),
            (11, "item"),
            (12, "expr"),
            (13, "binary"),
            (14, "leaf"),
            (15, "bag"),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(1), "items".to_string());
        let mut pid = ProductionId(0);
        let mut add =
            |grammar: &mut Grammar, lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>| {
                grammar.add_rule(Rule {
                    lhs: SymbolId(lhs),
                    rhs,
                    precedence: None,
                    associativity: None,
                    fields,
                    production_id: pid,
                });
                pid = ProductionId(pid.0 + 1);
            };
        use Symbol::{NonTerminal as nt, Repeat, Terminal as term};
        add(
            &mut grammar,
            10,
            vec![Repeat(Box::new(nt(SymbolId(11))))],
            vec![],
        );
        add(&mut grammar, 11, vec![term(SymbolId(1))], vec![]);
        add(&mut grammar, 12, vec![nt(SymbolId(13))], vec![]);
        add(&mut grammar, 12, vec![nt(SymbolId(14))], vec![]);
        add(
            &mut grammar,
            13,
            vec![nt(SymbolId(12)), nt(SymbolId(12))],
            vec![],
        );
        add(&mut grammar, 14, vec![term(SymbolId(2))], vec![]);
        // bag -> items: item* (field repeat carrier)
        add(
            &mut grammar,
            15,
            vec![Repeat(Box::new(nt(SymbolId(11))))],
            vec![(FieldId(1), 0)],
        );
        grammar.supertypes.push(SymbolId(12));
        grammar
    }

    #[test]
    fn test_validated_query_accepts_repeat_carriers_and_subtypes() {
        let grammar = consumer_grammar();
        // Child repeat carrier: (item)+ under list.
        assert!(compile_query_validated("(list (item)+)", &grammar).is_ok());
        // Field repeat carrier: items: (item)* in bag.
        assert!(compile_query_validated("(bag items: (item)*)", &grammar).is_ok());
        // Subtype child: binary is an expr subtype, but expr admits only
        // itself; a subtype pattern under binary is admitted via expr.
        assert!(compile_query_validated("(binary (leaf) (binary))", &grammar).is_ok());
        let query = compile_query_validated("(expr) @e", &grammar).unwrap();
        assert_eq!(
            query.subtype_targets.get(&SymbolId(12)),
            Some(&vec![SymbolId(13), SymbolId(14)])
        );
    }

    #[test]
    fn test_validated_query_rejects_non_carrier_quantifier_and_wrong_child() {
        let grammar = consumer_grammar();
        // item's num child is singular: (num)+ has no repeat carrier.
        assert!(matches!(
            compile_query_validated("(item (num)+)", &grammar),
            Err(QueryError::InvalidQuantifier { .. })
        ));
        // binary is not a child of list.
        assert!(matches!(
            compile_query_validated("(list (binary))", &grammar),
            Err(QueryError::InvalidChild { .. })
        ));
        // Unknown field on list.
        assert!(matches!(
            compile_query_validated("(list items: (item))", &grammar),
            Err(QueryError::InvalidField(_))
        ));
        // Permissive compile remains available for legacy patterns.
        assert!(compile_query("(item (num)+)", &grammar).is_ok());
    }

    #[test]
    fn test_validated_query_rejects_child_under_childless_owner() {
        let grammar = consumer_grammar();
        // num is a terminal leaf: it admits no child nodes at all.
        assert!(matches!(
            compile_query_validated("(num (binary))", &grammar),
            Err(QueryError::InvalidChild { .. })
        ));
    }

    #[test]
    fn test_validated_query_child_pattern_admitted_through_field_carrier() {
        let grammar = consumer_grammar();
        // bag admits item only through its `items:` field repeat carrier;
        // an unfielded child pattern still matches that child in a tree,
        // so the carrier must admit and quantify it.
        assert!(compile_query_validated("(bag (item)+)", &grammar).is_ok());
        assert!(compile_query_validated("(bag (item))", &grammar).is_ok());
        // A kind admitted by neither children nor any field is rejected.
        assert!(matches!(
            compile_query_validated("(bag (binary))", &grammar),
            Err(QueryError::InvalidChild { .. })
        ));
    }

    #[test]
    fn test_supertype_pattern_matches_subtype_node() {
        use crate::parser_v4::ParseNode;
        use crate::query::matcher_v2::QueryMatcher;
        let grammar = consumer_grammar();
        let query = compile_query("(expr) @e", &grammar).unwrap();
        let node = |symbol: u16, start: usize, end: usize, children: Vec<ParseNode>| ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: start,
            end_byte: end,
            field_name: None,
            alias_symbol_id: None,
            children,
        };
        // binary(13) is a subtype of expr(12); leaf(14) is the other.
        let root = node(
            13,
            0,
            3,
            vec![node(14, 0, 1, vec![]), node(14, 2, 3, vec![])],
        );
        let matcher = QueryMatcher::new(&query, "a b", &[]);
        let matches = matcher.matches(&root);
        // Root binary plus both leaf children match (expr).
        assert_eq!(matches.len(), 3);
    }

    #[test]
    fn test_query_with_anchors() {
        let grammar = create_test_grammar();
        let query = compile_query(r#"(statement . (expression) .)"#, &grammar).unwrap();
        let children = &query.patterns[0].root.children;

        assert!(matches!(children.first(), Some(PatternChild::Anchor)));
        assert!(matches!(children.get(1), Some(PatternChild::Node(_))));
        assert!(matches!(children.get(2), Some(PatternChild::Anchor)));
    }
}
