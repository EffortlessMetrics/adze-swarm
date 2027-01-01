// Query compiler - compiles query strings into Query objects
use super::ast::{Branch, NodeTest, PatternChild, PatternNode, Quantifier, Query, QueryError};
use super::parser::QueryParser;
use super::schema_identity::{QuerySchemaIdentity, bind_query, kind_name};
use adze_ir::{Grammar, SymbolId};
use std::collections::BTreeSet;

/// Compile a query string into a Query object.
///
/// The returned query records the schema it was compiled against (see
/// [`Query::schema_identity`]) and the kind name of every symbol its patterns
/// reference, so a document-backed checked match can refuse a query/document
/// schema mismatch instead of returning an empty capture list.
pub fn compile_query(source: &str, grammar: &Grammar) -> Result<Query, super::QueryError> {
    let query = QueryParser::new(source, grammar).parse()?;
    Ok(bind_grammar(query, grammar))
}

fn bind_grammar(mut query: Query, grammar: &Grammar) -> Query {
    bind_query(&mut query, QuerySchemaIdentity::of_grammar(grammar), |id| {
        kind_name(grammar, id)
    });
    query
}

/// Compile a query and validate it against the canonical schema.
///
/// This is the node-types consumer for queries: field names must be
/// granted to the owner, child/field target kinds must be admitted by the
/// owner's `fields`/`children` (directly or through `subtypes`), and a
/// `+`/`*` quantifier is accepted only where the corresponding field or
/// child can occur more than once (`multiple`). `?` is accepted everywhere,
/// and each node has at most one quantifier.
/// The permissive [`compile_query`] remains for legacy grammars whose
/// patterns predate canonical child facts.
pub fn compile_query_validated(
    source: &str,
    grammar: &Grammar,
) -> Result<Query, super::QueryError> {
    let parsed = QueryParser::new(source, grammar).parse_checked_syntax()?;
    let query = bind_grammar(parsed, grammar);
    let fields = adze_tablegen::field_schema::field_semantics_for_grammar(grammar);
    let children = adze_tablegen::field_schema::child_semantics_for_grammar(grammar);
    let mut renamed = BTreeSet::new();
    for sequence in grammar.alias_sequences.values() {
        renamed.extend(sequence.aliases.iter().flatten());
    }
    let is_alias = |id| renamed.contains(&kind_name(grammar, id));
    let is_field = |name: &str| grammar.fields.values().any(|field| field == name);
    let holds_extra = |owner, child: SymbolId| {
        !grammar.tokens.contains_key(&owner) && grammar.extras.contains(&child)
    };
    validate(&query, is_alias, is_field, holds_extra, |owner| {
        children
            .get(&owner)
            .map(|facts| (None, facts))
            .into_iter()
            .chain(
                fields
                    .get(&owner)
                    .into_iter()
                    .flatten()
                    .map(|(name, facts)| (Some(name.as_str()), facts)),
            )
            .map(|(field, facts)| Carrier {
                field,
                targets: leaf_ids(&facts.targets),
                multiple: facts.multiple,
            })
    })?;
    Ok(query)
}

/// Why a query could not be compiled for a document.
#[cfg(feature = "query")]
#[derive(Debug, thiserror::Error)]
pub enum DocumentQueryError {
    /// The language did not supply canonical schema information.
    #[error(transparent)]
    Schema(#[from] super::QuerySchemaError),
    /// The pattern was malformed or disagrees with the language schema.
    #[error(transparent)]
    Query(#[from] QueryError),
}

/// Compile and validate a query using the language of a parsed document.
///
/// Use this for generated grammars. The document supplies symbol IDs,
/// fields, child kinds, cardinality and subtypes. No IR grammar, separate
/// source text or hand-built symbol table is required. ABI-only documents
/// without canonical facts return [`DocumentQueryError::Schema`].
///
/// The returned query owns no references to the document. Call
/// [`Query::matches_document`] on each new parse to verify the binding and
/// match against that parse's own source.
#[cfg(feature = "query")]
pub fn compile_query_for_document(
    source: &str,
    document: &crate::document::AdzeDocument,
) -> Result<Query, DocumentQueryError> {
    let language = document.language();
    let identity = QuerySchemaIdentity::of_language(language).ok_or_else(|| {
        super::QuerySchemaError::SchemaUnavailable {
            language: language.name().to_owned(),
        }
    })?;
    let mut query = QueryParser::for_language(source, language).parse_checked_syntax()?;
    bind_query(&mut query, identity, |id| {
        language
            .symbol_name(id)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("symbol_{}", id.0))
    });
    let extra_rules = document.extra_rules();
    validate(
        &query,
        |id| language.is_alias_kind(id),
        |name| {
            // The field table can be empty although rules declare fields.
            language.field_id_for_name(name).is_some()
                || language.symbols().iter().any(|kind| {
                    let mut fields = language.query_owner_fields(kind.symbol_id());
                    fields.any(|(field, _)| field == name)
                })
        },
        |owner, child| {
            let kind = |id| language.symbol(id);
            (extra_rules.contains(&child) || kind(child).is_some_and(|kind| kind.is_extra()))
                && kind(owner).is_some_and(|kind| !kind.is_terminal())
        },
        |owner| {
            language
                .child_semantics(owner)
                .map(|facts| (None, facts))
                .into_iter()
                .chain(
                    std::iter::once(owner)
                        .chain(language.supertypes_with_fields_for(owner))
                        .flat_map(|owner| language.query_owner_fields(owner))
                        .map(|(name, facts)| (Some(name), facts)),
                )
                .map(|(field, facts)| Carrier {
                    field,
                    targets: facts.target_kinds.iter().copied(),
                    multiple: facts.multiple,
                })
        },
    )?;
    Ok(query)
}

// Grammar-based and generated queries share one validator. Only the source
// of the canonical field and unfielded-child facts differs.
struct Carrier<'a, T> {
    field: Option<&'a str>,
    targets: T,
    multiple: bool,
}

fn leaf_ids(targets: &[adze_ir::Symbol]) -> impl Iterator<Item = SymbolId> {
    targets.iter().filter_map(|target| match target {
        adze_ir::Symbol::Terminal(id)
        | adze_ir::Symbol::NonTerminal(id)
        | adze_ir::Symbol::External(id) => Some(*id),
        _ => None,
    })
}

fn admitted(
    candidate: SymbolId,
    mut targets: impl Iterator<Item = SymbolId>,
    query: &Query,
) -> bool {
    targets.any(|target| {
        candidate == target
            || query
                .subtype_targets
                .get(&target)
                .is_some_and(|subs| subs.contains(&candidate))
            || query
                .subtype_targets
                .get(&candidate)
                .is_some_and(|subs| subs.contains(&target))
    })
}

fn validate<'a, I, T>(
    query: &Query,
    is_alias: impl Fn(SymbolId) -> bool,
    is_field: impl Fn(&str) -> bool,
    // Whether an extra kind, such as a comment, can stand inside the owner.
    holds_extra: impl Fn(SymbolId, SymbolId) -> bool,
    carriers: impl Fn(SymbolId) -> I,
) -> Result<(), QueryError>
where
    I: Iterator<Item = Carrier<'a, T>>,
    T: Iterator<Item = SymbolId>,
{
    let mut pending: Vec<&PatternNode> = query.patterns.iter().rev().map(|p| &p.root).collect();
    while let Some(node) = pending.pop() {
        if let NodeTest::OneOf(_) = node.test {
            pending.extend(
                node.branches()
                    .into_iter()
                    .filter_map(|branch| match branch {
                        Branch::Node(_, node) => Some(node),
                        Branch::Token(_) => None,
                    }),
            );
            continue;
        }
        // The facts belong to a kind, so a wildcard has none. A node that is
        // shown under an alias has the children of the rule behind it.
        let has_facts = matches!(node.test, NodeTest::Kind) && !is_alias(node.symbol);
        if let Some(name) = node.absent_fields.iter().find(|name| !is_field(name)) {
            return Err(QueryError::InvalidField(name.clone()));
        }
        if let Some(supertype) = node.supertype {
            let kinds = query.subtype_targets.get(&supertype);
            // The list has no names that only an alias gives.
            if !is_alias(node.symbol) && !kinds.is_some_and(|kinds| kinds.contains(&node.symbol)) {
                let name = |id| query.kind_names.get(&id).cloned().unwrap_or_default();
                return Err(QueryError::InvalidChild {
                    owner: name(supertype),
                    child: name(node.symbol),
                });
            }
        }
        for pattern in &node.children {
            let (field, place) = match pattern {
                PatternChild::Field { name, node } => (Some(name.as_str()), node.as_ref()),
                PatternChild::Node(child) => (None, child),
                PatternChild::Token(_) | PatternChild::Anchor => continue,
            };
            let branches = place.branches();
            let only = branches.len() == 1;
            let mut refused = None;
            let mut fits = false;
            for branch in branches {
                let (inner, child) = match branch {
                    Branch::Node(inner, child) => (inner, Some(child)),
                    Branch::Token(inner) => (inner, None),
                };
                let place = Place {
                    owner: node.symbol,
                    field: inner.or(field),
                    // Several branches can take turns in a repetition.
                    quantifier: if only {
                        place.quantifier
                    } else {
                        Quantifier::One
                    },
                };
                // A name that no rule uses is a mistake, whatever stands beside it.
                if let Some(name) = place.field.filter(|name| !is_field(name)) {
                    return Err(QueryError::InvalidField(name.to_owned()));
                }
                let checked = if has_facts {
                    // The facts list named children by their own kinds. They
                    // say nothing about a wildcard, a quoted token or a kind
                    // that only an alias shows.
                    let listed = child
                        .filter(|child| matches!(child.test, NodeTest::Kind))
                        .map(|child| child.symbol)
                        .filter(|symbol| !is_alias(*symbol));
                    let extra = listed.is_some_and(|child| holds_extra(node.symbol, child));
                    if extra && place.field.is_none() {
                        // An extra can stand anywhere, any number of times.
                        Ok(())
                    } else {
                        check_place(&place, listed, carriers(node.symbol), query)
                    }
                } else {
                    Ok(())
                };
                if let Err(error) = checked {
                    refused.get_or_insert(error);
                    continue;
                }
                fits = true;
                pending.extend(child);
            }
            // As in Tree-sitter, one branch that can occur here is enough.
            if let Some(error) = refused.filter(|_| !fits) {
                return Err(error);
            }
        }
    }
    Ok(())
}

/// Where a child pattern stands.
struct Place<'a> {
    owner: SymbolId,
    field: Option<&'a str>,
    quantifier: Quantifier,
}

fn check_place<'a, T>(
    place: &Place<'_>,
    listed: Option<SymbolId>,
    carriers: impl Iterator<Item = Carrier<'a, T>>,
    query: &Query,
) -> Result<(), QueryError>
where
    T: Iterator<Item = SymbolId>,
{
    let kind = |id: SymbolId| {
        query
            .kind_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("symbol_{}", id.0))
    };
    // An unfielded child may also match a field edge. A named field must be
    // granted to this owner and admit the requested kind.
    let mut granted = false;
    let mut found = false;
    let mut multiple = false;
    for facts in carriers {
        if place.field.is_some() && facts.field != place.field {
            continue;
        }
        granted = true;
        if listed.is_some_and(|child| admitted(child, facts.targets, query)) {
            found = true;
            multiple |= facts.multiple;
        }
    }
    if let Some(name) = place.field
        && !granted
    {
        return Err(QueryError::InvalidField(name.to_owned()));
    }
    let Some(child) = listed else {
        return Ok(());
    };
    if !found {
        return Err(QueryError::InvalidChild {
            owner: kind(place.owner),
            child: kind(child),
        });
    }
    let quantifier = match place.quantifier {
        Quantifier::Plus if !multiple => "+",
        Quantifier::Star if !multiple => "*",
        _ => return Ok(()),
    };
    Err(QueryError::InvalidQuantifier {
        owner: kind(place.owner),
        child: kind(child),
        quantifier,
    })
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
            .expect("valid regex must compile");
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
    fn validated_syntax_rejects_unsupported_modifiers_without_changing_legacy_queries() {
        let grammar = consumer_grammar();
        for (pattern, at) in [("(list (item)++)", 13), ("(list (item+)*)", 13)] {
            compile_query(pattern, &grammar).expect("legacy syntax stays permissive");
            let error = compile_query_validated(pattern, &grammar).unwrap_err();
            assert!(
                matches!(error, QueryError::SyntaxError { position, .. } if position == at),
                "{pattern}: {error}"
            );
        }
    }

    #[test]
    fn validated_syntax_accepts_what_published_queries_use() {
        let grammar = consumer_grammar();
        for pattern in [
            "(list)*",
            "(item) (list)?",
            "(list) @a @b",
            "(list (item @a) @b)",
            "((list) @a . (item))",
            "((list)+ @a (#lua-match? @a \"x\") (#set! priority 105))",
            "(list ((item) @a (#eq? @a word)))",
            "(bag !items)",
            "(expr/binary)",
            "(ERROR (item))",
        ] {
            let query = compile_query_validated(pattern, &grammar);
            assert!(query.is_ok(), "{pattern}: {query:?}");
        }
        for (pattern, at) in [
            ("((list) (item))+", 15),
            ("((list) .)", 0),
            ("(list ((item) (item))*)", 21),
            ("(bag items: ((item) (item)))", 12),
            ("(bag items: (.))", 15),
            ("(list (.))", 9),
        ] {
            let error = compile_query_validated(pattern, &grammar).unwrap_err();
            assert!(
                matches!(error, QueryError::SyntaxError { position, .. } if position == at),
                "{pattern}: {error}"
            );
        }
        for pattern in ["(bag !typo)", "((bag !typo) . (list))"] {
            let error = compile_query_validated(pattern, &grammar).unwrap_err();
            assert!(matches!(error, QueryError::InvalidField(field) if field == "typo"));
        }
        // An item is no expression.
        assert!(matches!(
            compile_query_validated("(expr/item)", &grammar),
            Err(QueryError::InvalidChild { .. })
        ));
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

    #[cfg(feature = "query")]
    #[test]
    fn test_document_query_preserves_ir_repetitions_and_subtype_targets() {
        use crate::document::AdzeDocument;
        use crate::parser_v4::ParseNode;
        let grammar = consumer_grammar();
        let mut table = adze_glr_core::ParseTable::default();
        table.field_names.push("items".to_owned());
        let root = ParseNode {
            symbol: SymbolId(14),
            symbol_id: SymbolId(14),
            children: Vec::new(),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
        };
        let doc = AdzeDocument::from_parse_result("a", root, 0, &grammar.name, &grammar, &table);
        for pattern in [
            "(list (item)+)",
            "(bag items: (item)*)",
            "(binary (leaf) (binary))",
        ] {
            compile_query_for_document(pattern, &doc).unwrap();
        }
        let query = compile_query_for_document("(expr) @e", &doc).unwrap();
        assert_eq!(
            query.kind_names.get(&SymbolId(14)).map(String::as_str),
            Some("leaf")
        );
        let hits = query.matches_document(&doc).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].captures[0].node_id, doc.syntax().root_id());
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
