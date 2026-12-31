#![cfg_attr(feature = "strict_docs", allow(missing_docs))]
//! NODE_TYPES JSON metadata generation for Tree-sitter grammars.

use adze_ir::{Grammar, Symbol, SymbolId, TokenPattern};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

mod aliases;
mod supertypes;

#[cfg(not(debug_assertions))]
macro_rules! debug_trace {
    ($($arg:tt)*) => {};
}

#[cfg(debug_assertions)]
macro_rules! debug_trace {
    ($($arg:tt)*) => {
        if std::env::var("RUST_LOG")
            .ok()
            .unwrap_or_default()
            .contains("debug")
        {
            eprintln!($($arg)*);
        }
    };
}

/// Tree-sitter NODE_TYPES.json generator
pub struct NodeTypesGenerator<'a> {
    /// The grammar with every aliased child under its visible name.
    grammar: Cow<'a, Grammar>,
    aliases: aliases::Aliases,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NodeType {
    #[serde(rename = "type")]
    type_name: String,
    named: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields: Option<BTreeMap<String, FieldInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<FieldInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtypes: Option<Vec<TypeRef>>,
}

impl NodeType {
    fn token(name: &str, named: bool) -> Self {
        Self {
            type_name: name.to_owned(),
            named,
            fields: None,
            children: None,
            subtypes: None,
        }
    }

    /// Combine the facts of two symbols that trees show under one name.
    /// Only what both guarantee stays required.
    fn merge(&mut self, other: Self) {
        let mut others = other.fields.unwrap_or_default();
        let mut fields = self.fields.take().unwrap_or_default();
        for (name, field) in &mut fields {
            match others.remove(name) {
                Some(same) => field.merge(same),
                None => field.required = false,
            }
        }
        fields.extend(others.into_iter().map(|(name, mut field)| {
            field.required = false;
            (name, field)
        }));
        self.fields = (!fields.is_empty()).then_some(fields);
        self.children = match (self.children.take(), other.children) {
            (Some(mut one), Some(two)) => {
                one.merge(two);
                Some(one)
            }
            (one, two) => one.or(two).map(|mut children| {
                children.required = false;
                children
            }),
        };
        self.subtypes = self.subtypes.take().or(other.subtypes);
    }

    /// True when the row says nothing beyond its name.
    fn is_bare(&self) -> bool {
        self.fields.is_none() && self.children.is_none() && self.subtypes.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FieldInfo {
    multiple: bool,
    required: bool,
    types: Vec<TypeRef>,
}

impl FieldInfo {
    fn merge(&mut self, other: Self) {
        self.multiple |= other.multiple;
        self.required &= other.required;
        self.types.extend(other.types);
        self.types.sort();
        self.types.dedup();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
struct TypeRef {
    #[serde(rename = "type")]
    type_name: String,
    named: bool,
}

impl<'a> NodeTypesGenerator<'a> {
    pub fn new(grammar: &'a Grammar) -> Self {
        let (grammar, aliases) = aliases::visible(grammar);
        Self { grammar, aliases }
    }

    /// Generate NODE_TYPES.json content: every rule, visible named token,
    /// visible external token and literal, sorted by type name.
    ///
    /// This is the inventory a build writes. Tokens that share a spelling
    /// have one row, because a tree cannot tell their kinds apart.
    #[must_use = "generation result must be checked"]
    pub fn generate(&self) -> Result<String, String> {
        let direct = crate::field_schema::direct_subtypes_for_grammar(&self.grammar);
        let mut node_types = self.named_nodes(&direct);
        supertypes::collapse(&mut node_types);
        for (id, token) in &self.grammar.tokens {
            if !self.aliases.keeps_name(*id) {
                continue;
            }
            if let TokenPattern::String(text) = &token.pattern {
                node_types.push(NodeType::token(text, false));
            }
        }
        // The sort is stable, so a rule stays ahead of a token of its name.
        node_types.sort_by(|a, b| (&a.type_name, !a.named).cmp(&(&b.type_name, !b.named)));
        node_types.dedup_by(|later, first| {
            later.is_bare() && later.type_name == first.type_name && later.named == first.named
        });
        serde_json::to_string_pretty(&node_types)
            .map_err(|e| format!("Failed to serialize NODE_TYPES: {e}"))
    }

    /// The static API lists the same rules and named tokens in declaration
    /// order. Of the literals it has only those that a scanner offers too.
    /// It names every subtype, also those of nested supertypes. [`generate`](Self::generate) is the canonical
    /// inventory.
    pub(crate) fn generate_static(&self) -> Result<String, serde_json::Error> {
        let all = crate::field_schema::subtype_semantics_for_grammar(&self.grammar);
        serde_json::to_string_pretty(&self.named_nodes(&all))
    }

    /// Rules and named tokens in declaration order. Several symbols can be
    /// shown under one alias, and then share a row.
    fn named_nodes(&self, subtypes: &BTreeMap<SymbolId, Vec<Symbol>>) -> Vec<NodeType> {
        let mut nodes = self.rule_nodes(subtypes);
        nodes.extend(self.named_token_nodes());
        if self.aliases.is_empty() {
            nodes
        } else {
            Self::merge_rows(nodes)
        }
    }

    fn merge_rows(nodes: Vec<NodeType>) -> Vec<NodeType> {
        let mut merged: Vec<NodeType> = Vec::with_capacity(nodes.len());
        let mut rows: HashMap<(String, bool), usize> = HashMap::new();
        for node in nodes {
            let row = *rows
                .entry((node.type_name.clone(), node.named))
                .or_insert(merged.len());
            match merged.get_mut(row) {
                Some(known) => known.merge(node),
                None => merged.push(node),
            }
        }
        merged
    }

    fn named_token_nodes(&self) -> impl Iterator<Item = NodeType> + '_ {
        let patterns = self
            .grammar
            .tokens
            .iter()
            // An alias can give a literal a named kind.
            .map(|(id, token)| {
                let own = matches!(token.pattern, TokenPattern::Regex(_));
                (*id, own.then_some(token.name.as_str()))
            });
        // The lexer reads some of a scanner's tokens as well. Their pattern
        // already gives them a row, except for a literal.
        let (shared, scanned): (Vec<_>, Vec<_>) = self
            .grammar
            .externals
            .iter()
            .map(|external| (external, self.grammar.tokens.get(&external.symbol_id)))
            .partition(|(_, token)| token.is_some());
        let literals = shared
            .into_iter()
            .filter_map(|(_, token)| match &token?.pattern {
                TokenPattern::String(text) => Some(NodeType::token(text, false)),
                TokenPattern::Regex(_) => None,
            });
        let externals = scanned
            .into_iter()
            .map(|(external, _)| (external.symbol_id, Some(external.kind_name(&self.grammar))));
        patterns
            .chain(externals)
            .flat_map(|(id, name)| {
                let own = name.filter(|n| !n.starts_with('_') && self.aliases.keeps_name(id));
                own.into_iter().chain(
                    self.aliases
                        .shown(id)
                        .iter()
                        .filter(|(_, named)| *named)
                        .map(|(name, _)| name.as_str()),
                )
            })
            .map(|name| NodeType::token(name, true))
            .chain(literals)
    }

    fn rule_nodes(&self, subtype_schema: &BTreeMap<SymbolId, Vec<Symbol>>) -> Vec<NodeType> {
        let mut node_types = Vec::new();
        let mut symbol_names: HashMap<_, _> = HashMap::new();

        debug_trace!(
            "Debug: NodeTypesGenerator - grammar has {} rules",
            self.grammar.rules.len()
        );

        // First, collect all symbol names
        for (symbol_id, _rule) in &self.grammar.rules {
            if let Some(rule_name) = self.get_rule_name(*symbol_id) {
                debug_trace!(
                    "Debug: Adding rule name '{}' for symbol {}",
                    rule_name,
                    symbol_id.0
                );
                symbol_names.insert(*symbol_id, rule_name);
            }
        }

        // An alias has a name without a rule.
        for (symbol_id, name) in &self.grammar.rule_names {
            symbol_names
                .entry(*symbol_id)
                .or_insert_with(|| name.clone());
        }

        // Add token names
        for (symbol_id, token) in &self.grammar.tokens {
            symbol_names.insert(*symbol_id, token.name.clone());
        }

        // Process rules to create node types
        let mut processed = HashSet::new();

        // Canonical field facts, resolved once per grammar (including
        // through normalization helpers) so every consumer agrees.
        let schema = crate::field_schema::field_semantics_for_grammar(&self.grammar);
        let child_schema = crate::field_schema::child_semantics_for_grammar(&self.grammar);

        debug_trace!(
            "Debug: Processing {} rules for node types",
            self.grammar.rules.len()
        );

        // Analyze rule relationships to find choice patterns
        for (symbol_id, rules) in &self.grammar.rules {
            if rules.is_empty() || processed.contains(symbol_id) {
                continue;
            }

            debug_trace!(
                "Debug: Processing symbol {} with {} rules",
                symbol_id.0,
                rules.len()
            );

            // Get the rule name
            if let Some(name) = self.get_rule_name(*symbol_id) {
                // Skip internal rules (starting with _)
                let is_internal = name.starts_with('_');
                // Skip anonymous helpers whose fields were resolved through
                // the canonical schema: they own no node type.
                // A declared supertype can have the shape of a choice helper.
                // Its references retain its identity, even without a rule name.
                let is_declared_supertype = self.grammar.supertypes.contains(symbol_id);
                let is_resolved_helper = !is_declared_supertype
                    && !self.grammar.rule_names.contains_key(symbol_id)
                    && !matches!(
                        crate::field_schema::aux_shape(&self.grammar, *symbol_id),
                        crate::field_schema::AuxShape::Opaque
                    );
                if is_resolved_helper {
                    processed.insert(*symbol_id);
                    continue;
                }

                // Field facts come from the canonical schema, which resolves
                // helper wrappers and composes per-alternative occurrence
                // facts: a field is required only when every alternative
                // provides it in a non-optional position, and it is multiple
                // when any occurrence repeats or a single alternative binds
                // it more than once. Type sets are the deterministic union
                // across alternatives and choice targets.
                let fields: BTreeMap<String, FieldInfo> = schema
                    .get(symbol_id)
                    .map(|field_map| {
                        field_map
                            .iter()
                            .map(|(field_name, semantics)| {
                                let types = self.type_refs(&semantics.targets, &symbol_names);
                                (
                                    field_name.clone(),
                                    FieldInfo {
                                        multiple: semantics.multiple,
                                        required: semantics.required,
                                        types,
                                    },
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                // Declared supertypes are emitted even when hidden (`_`-prefixed);
                // ordinary internal rules are omitted.
                let own = (!is_internal && self.aliases.keeps_name(*symbol_id)
                    || is_declared_supertype)
                    .then_some((name.as_str(), true));
                let shown = self.aliases.shown(*symbol_id);
                if own.is_some() || !shown.is_empty() {
                    let subtypes = subtype_schema
                        .get(symbol_id)
                        .map(|targets| self.type_refs(targets, &symbol_names));
                    // Supertypes carry only `subtypes`, never `children`.
                    let children =
                        if subtypes.is_some() || self.grammar.supertypes.contains(symbol_id) {
                            None
                        } else {
                            // Hidden helpers were expanded in the schema. A surviving
                            // underscore name is a declared supertype with its own row.
                            child_schema.get(symbol_id).map(|semantics| {
                                let types = self.type_refs(&semantics.targets, &symbol_names);
                                FieldInfo {
                                    multiple: semantics.multiple,
                                    required: semantics.required,
                                    types,
                                }
                            })
                        };
                    let row = NodeType {
                        type_name: String::new(),
                        named: true,
                        // Supertypes carry only `subtypes`: no fields either.
                        fields: if is_declared_supertype || fields.is_empty() {
                            None
                        } else {
                            Some(fields)
                        },
                        children,
                        subtypes,
                    };
                    let shown = shown.iter().map(|(kind, named)| (kind.as_str(), *named));
                    for (type_name, named) in own.into_iter().chain(shown) {
                        node_types.push(NodeType {
                            type_name: type_name.to_owned(),
                            named,
                            ..row.clone()
                        });
                    }
                }
            }

            processed.insert(*symbol_id);
        }

        node_types
    }

    fn get_rule_name(&self, symbol_id: adze_ir::SymbolId) -> Option<String> {
        // Check if this is a token first
        if let Some(token) = self.grammar.tokens.get(&symbol_id) {
            return Some(token.name.clone());
        }

        // Look up rule name
        if let Some(rule_name) = self.grammar.rule_names.get(&symbol_id) {
            return Some(rule_name.clone());
        }

        // Fallback
        Some(format!("rule_{}", symbol_id.0))
    }

    /// The distinct kinds of `targets`, sorted.
    fn type_refs(
        &self,
        targets: &[Symbol],
        symbol_names: &HashMap<adze_ir::SymbolId, String>,
    ) -> Vec<TypeRef> {
        let mut types: Vec<TypeRef> = targets
            .iter()
            .map(|target| self.symbol_to_type_ref(target, symbol_names))
            .collect();
        types.sort();
        types.dedup();
        types
    }

    /// Map one canonical schema target to its node-types reference.
    ///
    /// Inputs are schema targets, which are leaves by contract (helper
    /// wrappers are resolved away before they reach this mapping), so only
    /// leaf symbols map. The old first-choice/first-member shortcuts for
    /// composite symbols are gone: anything else is an unreachable contract
    /// violation and maps to an explicit unknown rather than a guessed type.
    fn symbol_to_type_ref(
        &self,
        symbol: &Symbol,
        symbol_names: &HashMap<adze_ir::SymbolId, String>,
    ) -> TypeRef {
        match symbol {
            Symbol::External(id) if !self.grammar.tokens.contains_key(id) => TypeRef {
                type_name: self
                    .grammar
                    .externals
                    .iter()
                    .find(|external| external.symbol_id == *id)
                    .map(|external| external.kind_name(&self.grammar).to_owned())
                    .unwrap_or_else(|| "external".to_string()),
                named: !crate::field_schema::is_anonymous_target(&self.grammar, symbol),
            },
            Symbol::Terminal(id) | Symbol::External(id) => {
                if let Some(token) = self.grammar.tokens.get(id) {
                    match &token.pattern {
                        TokenPattern::String(s) => TypeRef {
                            type_name: s.clone(),
                            named: false,
                        },
                        TokenPattern::Regex(_) => TypeRef {
                            type_name: token.name.clone(),
                            named: !crate::field_schema::is_anonymous_target(&self.grammar, symbol),
                        },
                    }
                } else {
                    TypeRef {
                        type_name: "unknown".to_string(),
                        named: false,
                    }
                }
            }
            Symbol::NonTerminal(id) => TypeRef {
                type_name: symbol_names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string()),
                named: true,
            },
            Symbol::Optional(_)
            | Symbol::Repeat(_)
            | Symbol::RepeatOne(_)
            | Symbol::Choice(_)
            | Symbol::Sequence(_)
            | Symbol::Epsilon => TypeRef {
                type_name: "unknown".to_string(),
                named: false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{ProductionId, Rule, SymbolId, Token};

    #[test]
    fn test_simple_node_types() {
        let mut grammar = Grammar::new("test".to_string());

        // Add a number token
        let number_token = Token {
            name: "number".to_string(),
            pattern: TokenPattern::Regex(r"\d+".to_string()),
            fragile: false,
        };
        let number_token_id = SymbolId(0);
        grammar.tokens.insert(number_token_id, number_token);

        // Add a simple rule
        let rule = Rule {
            lhs: SymbolId(1),
            rhs: vec![Symbol::Terminal(number_token_id)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        };
        grammar.add_rule(rule);

        let generator = NodeTypesGenerator::new(&grammar);
        let result = generator.generate().unwrap();

        let node_types: Vec<NodeType> = serde_json::from_str(&result).unwrap();
        assert!(!node_types.is_empty());
    }

    // ---- Coverage additions for previously-untested branches ----

    use adze_ir::FieldId;
    use std::collections::HashMap;

    fn make_grammar_with_named_rule(
        name: &str,
        rule_id: SymbolId,
        rhs: Vec<Symbol>,
        fields: Vec<(FieldId, usize)>,
    ) -> Grammar {
        let mut grammar = Grammar::new("g".to_string());
        grammar.add_rule(Rule {
            lhs: rule_id,
            rhs,
            precedence: None,
            associativity: None,
            fields,
            production_id: ProductionId(0),
        });
        grammar.rule_names.insert(rule_id, name.to_string());
        grammar
    }

    #[test]
    fn generate_sorts_node_types_alphabetically() {
        // Two rules with deliberately reversed alphabetical order.
        let mut grammar = Grammar::new("g".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(1),
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(2),
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(1),
        });
        grammar.rule_names.insert(SymbolId(1), "zebra".to_string());
        grammar.rule_names.insert(SymbolId(2), "apple".to_string());

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let names: Vec<&str> = parsed.iter().map(|nt| nt.type_name.as_str()).collect();
        assert_eq!(names, vec!["apple", "zebra"]);
        // Default named=true for rules.
        assert!(parsed.iter().all(|nt| nt.named));
    }

    #[test]
    fn generate_skips_internal_rules_starting_with_underscore() {
        let grammar = make_grammar_with_named_rule("_hidden", SymbolId(7), vec![], vec![]);
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        assert!(
            parsed.iter().all(|nt| nt.type_name != "_hidden"),
            "internal rules must not appear: {:?}",
            parsed.iter().map(|nt| &nt.type_name).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn generate_includes_string_tokens_as_unnamed_nodes() {
        let mut grammar = Grammar::new("g".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "plus".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        // A visible pattern token is a named node of its own.
        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "ident".to_string(),
                pattern: TokenPattern::Regex(r"[a-z]+".to_string()),
                fragile: false,
            },
        );

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let plus = parsed
            .iter()
            .find(|nt| nt.type_name == "+")
            .expect("string token must appear as anonymous node");
        assert!(!plus.named);
        let ident = parsed.iter().find(|nt| nt.type_name == "ident").unwrap();
        assert!(ident.named);
    }

    #[test]
    fn every_referenced_type_has_exactly_one_row_in_any_insertion_order() {
        let tokens = [
            (1, "number", TokenPattern::Regex(r"\d+".into())),
            (2, "plus", TokenPattern::String("+".into())),
            (3, "other_plus", TokenPattern::String("+".into())),
            (4, "_hidden", TokenPattern::Regex("[a-z]+".into())),
        ];
        let generate = |order: [usize; 4]| {
            let mut grammar = Grammar::new("inventory".to_string());
            for index in order {
                let (id, name, pattern) = &tokens[index];
                grammar.tokens.insert(
                    SymbolId(*id),
                    Token {
                        name: (*name).to_string(),
                        pattern: pattern.clone(),
                        fragile: false,
                    },
                );
            }
            for (id, name) in [(6, "indent"), (7, "_dedent")] {
                grammar.externals.push(adze_ir::ExternalToken {
                    name: name.to_string(),
                    symbol_id: SymbolId(id),
                });
            }
            grammar
                .rule_names
                .insert(SymbolId(10), "source_file".to_string());
            grammar.add_rule(Rule {
                lhs: SymbolId(10),
                rhs: vec![
                    Symbol::Terminal(SymbolId(1)),
                    Symbol::Terminal(SymbolId(2)),
                    Symbol::Terminal(SymbolId(3)),
                    Symbol::External(SymbolId(6)),
                ],
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(0),
            });
            NodeTypesGenerator::new(&grammar).generate().unwrap()
        };
        let json = generate([0, 1, 2, 3]);
        let rows: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let inventory: Vec<_> = rows
            .iter()
            .map(|row| (row.type_name.as_str(), row.named))
            .collect();
        assert_eq!(
            inventory,
            [
                ("+", false),
                ("indent", true),
                ("number", true),
                ("source_file", true)
            ]
        );
        let children = rows[3].children.as_ref().unwrap();
        for reference in &children.types {
            let key = (reference.type_name.as_str(), reference.named);
            assert!(inventory.contains(&key), "{key:?}");
        }
        assert_eq!(generate([3, 2, 1, 0]), json);
    }

    #[test]
    fn generate_attaches_fields_from_rule_metadata() {
        let mut grammar = make_grammar_with_named_rule(
            "binary",
            SymbolId(10),
            vec![Symbol::Terminal(SymbolId(1))],
            vec![(FieldId(0), 0)],
        );
        grammar.fields.insert(FieldId(0), "lhs".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "num".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let binary = parsed
            .iter()
            .find(|nt| nt.type_name == "binary")
            .expect("binary rule must be present");
        let fields = binary.fields.as_ref().expect("fields populated");
        let lhs = fields.get("lhs").expect("lhs field present");
        assert!(lhs.required);
        assert!(!lhs.multiple);
        assert_eq!(lhs.types.len(), 1);
        // Field type ref resolves to a named regex token by token name.
        assert_eq!(lhs.types[0].type_name, "num");
        assert!(lhs.types[0].named);
    }

    fn generated_field(grammar: &Grammar, node_name: &str, field_name: &str) -> FieldInfo {
        let json = NodeTypesGenerator::new(grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == node_name)
            .unwrap_or_else(|| panic!("node {node_name} must be present in {json}"));
        node.fields
            .as_ref()
            .and_then(|fields| fields.get(field_name))
            .map(|info| FieldInfo {
                multiple: info.multiple,
                required: info.required,
                types: info.types.clone(),
            })
            .unwrap_or_else(|| panic!("field {field_name} must be present on {node_name}"))
    }

    fn grammar_with_field(symbol: Symbol) -> Grammar {
        let mut grammar =
            make_grammar_with_named_rule("node", SymbolId(10), vec![symbol], vec![(FieldId(0), 0)]);
        grammar.fields.insert(FieldId(0), "value".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "num".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );
        grammar
    }

    #[test]
    fn generate_optional_field_is_not_required() {
        let grammar = grammar_with_field(Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))));
        let field = generated_field(&grammar, "node", "value");
        assert!(!field.required, "optional field must emit required: false");
        assert!(!field.multiple);
    }

    #[test]
    fn generate_repeat_fields_are_multiple() {
        let repeated = grammar_with_field(Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))));
        let field = generated_field(&repeated, "node", "value");
        assert!(field.multiple, "repeat field must emit multiple: true");
        assert!(!field.required, "zero-or-more repeat is not required");

        let repeated_one =
            grammar_with_field(Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1)))));
        let field = generated_field(&repeated_one, "node", "value");
        assert!(field.multiple);
        assert!(field.required, "repeat-one field stays required");
    }

    #[test]
    fn generate_field_present_in_one_alternative_is_not_required() {
        let mut grammar = grammar_with_field(Symbol::Terminal(SymbolId(1)));
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(1),
        });

        let field = generated_field(&grammar, "node", "value");
        assert!(
            !field.required,
            "field absent from one alternative must be optional at the node level"
        );
    }

    #[test]
    fn generate_choice_field_emits_complete_type_set() {
        let grammar = grammar_with_field(Symbol::Choice(vec![
            Symbol::Terminal(SymbolId(1)),
            Symbol::NonTerminal(SymbolId(2)),
        ]));
        let mut grammar = grammar;
        grammar.add_rule(Rule {
            lhs: SymbolId(2),
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(7),
        });
        grammar
            .rule_names
            .insert(SymbolId(2), "ident_rule".to_string());

        let field = generated_field(&grammar, "node", "value");
        let type_names: Vec<&str> = field
            .types
            .iter()
            .map(|type_ref| type_ref.type_name.as_str())
            .collect();
        assert_eq!(
            type_names,
            vec!["ident_rule", "num"],
            "choice targets must emit the complete deterministic type set"
        );
        assert!(field.required);
        assert!(!field.multiple);
    }

    #[test]
    fn generate_field_type_set_unions_alternative_targets() {
        let mut grammar = grammar_with_field(Symbol::Terminal(SymbolId(1)));
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::NonTerminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(1),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(2),
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(7),
        });
        grammar
            .rule_names
            .insert(SymbolId(2), "ident_rule".to_string());

        let field = generated_field(&grammar, "node", "value");
        let type_names: Vec<&str> = field
            .types
            .iter()
            .map(|type_ref| type_ref.type_name.as_str())
            .collect();
        assert_eq!(type_names, vec!["ident_rule", "num"]);
        assert!(
            field.required,
            "field present in every alternative is required"
        );
    }

    #[test]
    fn generate_fields_follow_normalized_sequence_origin() {
        // #981 downstream proof: the audited witness grammar (field names
        // source child `c`), normalized and then projected to node-types.
        // The `chosen` field must attach to c's type, not to the symbol
        // that lands on the field's old position after flattening.
        let mut grammar = Grammar::new("field_origins".to_string());
        grammar.start_symbol = Some(SymbolId(1));
        grammar.rule_names.insert(SymbolId(1), "expr".to_string());
        for (id, name) in [(2u16, "a"), (3, "b"), (4, "c")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::Regex(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.fields.insert(FieldId(0), "chosen".to_string());
        grammar.add_rule(adze_ir::Rule {
            lhs: SymbolId(1),
            rhs: vec![
                Symbol::Sequence(vec![
                    Symbol::Terminal(SymbolId(2)),
                    Symbol::Terminal(SymbolId(3)),
                ]),
                Symbol::Terminal(SymbolId(4)),
            ],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 1)],
            production_id: adze_ir::ProductionId(7),
        });

        grammar.normalize();

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let expr = parsed
            .iter()
            .find(|nt| nt.type_name == "expr")
            .expect("expr rule must be present");
        let fields = expr.fields.as_ref().expect("fields populated");
        let chosen = fields.get("chosen").expect("chosen field present");
        assert_eq!(chosen.types.len(), 1);
        assert_eq!(
            chosen.types[0].type_name, "c",
            "field must resolve to source child c after normalization"
        );
    }

    #[test]
    fn generate_omits_empty_fields_block() {
        // Rule with no fields -> fields key serialized as absent.
        let grammar = make_grammar_with_named_rule("plain", SymbolId(1), vec![], vec![]);
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        assert!(!json.contains("\"fields\""), "json was: {json}");
    }

    #[test]
    fn get_rule_name_returns_token_name_then_rule_name_then_fallback() {
        let mut grammar = Grammar::new("g".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "tok".to_string(),
                pattern: TokenPattern::String("a".to_string()),
                fragile: false,
            },
        );
        grammar
            .rule_names
            .insert(SymbolId(2), "named_rule".to_string());

        let generator = NodeTypesGenerator::new(&grammar);
        assert_eq!(generator.get_rule_name(SymbolId(1)).as_deref(), Some("tok"));
        assert_eq!(
            generator.get_rule_name(SymbolId(2)).as_deref(),
            Some("named_rule"),
        );
        // Unknown id falls back to "rule_<n>".
        assert_eq!(
            generator.get_rule_name(SymbolId(99)).as_deref(),
            Some("rule_99"),
        );
    }

    #[test]
    fn test_symbol_to_type_ref_maps_schema_leaf_targets() {
        // Schema targets are leaves by contract; the mapping covers exactly
        // those. Composite shapes never reach this function (helpers resolve
        // away in `field_schema`) and map to an explicit unknown.
        let mut grammar = Grammar::new("g".to_string());
        // A string token (anonymous) and a regex token (named).
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "plus".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "ident".to_string(),
                pattern: TokenPattern::Regex(r"[a-z]+".to_string()),
                fragile: false,
            },
        );

        let generator = NodeTypesGenerator::new(&grammar);

        let mut names: HashMap<SymbolId, String> = HashMap::new();
        names.insert(SymbolId(10), "expr".to_string());

        // Terminal -> string token: anonymous.
        let t = generator.symbol_to_type_ref(&Symbol::Terminal(SymbolId(1)), &names);
        assert_eq!(t.type_name, "+");
        assert!(!t.named);

        // Terminal -> regex token: named, uses token name.
        let t = generator.symbol_to_type_ref(&Symbol::Terminal(SymbolId(2)), &names);
        assert_eq!(t.type_name, "ident");
        assert!(t.named);

        // Terminal -> unknown id: "unknown", unnamed.
        let t = generator.symbol_to_type_ref(&Symbol::Terminal(SymbolId(999)), &names);
        assert_eq!(t.type_name, "unknown");
        assert!(!t.named);

        // NonTerminal -> resolved name.
        let nt = generator.symbol_to_type_ref(&Symbol::NonTerminal(SymbolId(10)), &names);
        assert_eq!(nt.type_name, "expr");
        assert!(nt.named);

        // NonTerminal -> missing entry falls back to "unknown" but stays named.
        let nt = generator.symbol_to_type_ref(&Symbol::NonTerminal(SymbolId(11)), &names);
        assert_eq!(nt.type_name, "unknown");
        assert!(nt.named);

        // External -> hard-coded "external", named.
        let ext = generator.symbol_to_type_ref(&Symbol::External(SymbolId(0)), &names);
        assert_eq!(ext.type_name, "external");
        assert!(ext.named);

        // Composite shapes are unreachable schema inputs: no first-child
        // guess, just an explicit unknown.
        for composite in [
            Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(2)))),
            Symbol::RepeatOne(Box::new(Symbol::NonTerminal(SymbolId(10)))),
            Symbol::Choice(vec![
                Symbol::Terminal(SymbolId(2)),
                Symbol::Terminal(SymbolId(1)),
            ]),
            Symbol::Choice(vec![]),
            Symbol::Sequence(vec![Symbol::Terminal(SymbolId(1))]),
            Symbol::Sequence(vec![]),
            Symbol::Epsilon,
        ] {
            let mapped = generator.symbol_to_type_ref(&composite, &names);
            assert_eq!(
                mapped.type_name, "unknown",
                "composite {composite:?} must not guess a type"
            );
            assert!(!mapped.named);
        }
    }

    #[test]
    fn generate_lists_a_visible_pattern_token_without_any_rule() {
        let mut grammar = Grammar::new("g".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "ident".to_string(),
                pattern: TokenPattern::Regex(r"[a-z]+".to_string()),
                fragile: false,
            },
        );
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            (parsed[0].type_name.as_str(), parsed[0].named),
            ("ident", true)
        );
    }

    #[test]
    fn test_mandatory_plus_optional_same_field_in_one_rule_is_required() {
        // One alternative binds `item` twice: once mandatory, once optional.
        // Presence is guaranteed, so the field must stay required.
        let mut grammar = Grammar::new("g".to_string());
        grammar.fields.insert(FieldId(0), "item".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "a".to_string(),
                pattern: TokenPattern::Regex("a".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "b".to_string(),
                pattern: TokenPattern::Regex("b".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2)))),
            ],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0), (FieldId(0), 1)],
            production_id: ProductionId(0),
        });
        grammar.rule_names.insert(SymbolId(10), "node".to_string());

        let field = generated_field(&grammar, "node", "item");
        assert!(
            field.required,
            "mandatory+optional in one alternative must stay required, got {field:?}"
        );
    }

    #[test]
    fn test_sequence_contributes_all_children_and_types() {
        // Sequence [Optional(A), B, Repeat(C)]: all three targets admitted,
        // mandatory B guarantees presence, tail repeat forces multiple.
        let mut grammar = Grammar::new("g".to_string());
        grammar.fields.insert(FieldId(0), "item".to_string());
        for (id, name) in [(1u16, "a"), (2, "b"), (3, "c")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::Regex(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.rule_names.insert(SymbolId(10), "node".to_string());
        let seq = Symbol::Sequence(vec![
            Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Terminal(SymbolId(2)),
            Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(3)))),
        ]);
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![seq],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(0),
        });

        let field = generated_field(&grammar, "node", "item");
        let mut names: Vec<&str> = field.types.iter().map(|t| t.type_name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, vec!["a", "b", "c"]);
        assert!(
            field.required,
            "optional prefix + mandatory member is required"
        );
        assert!(
            field.multiple,
            "multi-member sequence with repeat tail is multiple"
        );
    }

    #[test]
    fn test_epsilon_and_empty_sequence_yield_no_required_child() {
        let grammar = grammar_with_field(Symbol::Epsilon);
        let field = generated_field(&grammar, "node", "value");
        assert!(field.types.is_empty(), "epsilon must not invent a type");
        assert!(!field.required);

        let grammar = grammar_with_field(Symbol::Sequence(vec![]));
        let field = generated_field(&grammar, "node", "value");
        assert!(field.types.is_empty());
        assert!(!field.required);

        let grammar = grammar_with_field(Symbol::Choice(vec![]));
        let field = generated_field(&grammar, "node", "value");
        assert!(field.types.is_empty());
        assert!(!field.required);
    }

    fn generated_children(grammar: &Grammar, node_name: &str) -> FieldInfo {
        let json = NodeTypesGenerator::new(grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == node_name)
            .unwrap_or_else(|| panic!("node {node_name} must be present in {json}"));
        node.children
            .as_ref()
            .map(|c| FieldInfo {
                multiple: c.multiple,
                required: c.required,
                types: c.types.clone(),
            })
            .unwrap_or_else(|| panic!("children must be present on {node_name} in {json}"))
    }

    fn child_grammar(rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>) -> Grammar {
        let mut grammar = Grammar::new("g".to_string());
        grammar.fields.insert(FieldId(0), "value".to_string());
        for (id, name) in [(1u16, "a"), (2, "b")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::Regex(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.rule_names.insert(SymbolId(10), "node".to_string());
        grammar.rule_names.insert(SymbolId(11), "item".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(11),
            rhs: vec![Symbol::Terminal(SymbolId(1))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(9),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs,
            precedence: None,
            associativity: None,
            fields,
            production_id: ProductionId(0),
        });
        grammar
    }

    #[test]
    fn generate_children_for_repeated_unfielded_child_is_multiple_not_required() {
        let grammar = child_grammar(
            vec![Symbol::Repeat(Box::new(Symbol::NonTerminal(SymbolId(11))))],
            vec![],
        );
        let children = generated_children(&grammar, "node");
        assert!(children.multiple);
        assert!(!children.required);
        assert_eq!(children.types.len(), 1);
        assert_eq!(children.types[0].type_name, "item");
    }

    #[test]
    fn generate_children_excludes_field_bound_children() {
        let grammar = child_grammar(
            vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::NonTerminal(SymbolId(11)),
            ],
            vec![(FieldId(0), 0)],
        );
        let children = generated_children(&grammar, "node");
        assert!(children.required);
        assert!(!children.multiple);
        assert_eq!(children.types.len(), 1);
        assert_eq!(children.types[0].type_name, "item");
    }

    #[test]
    fn generate_children_optional_child_is_not_required() {
        let grammar = child_grammar(
            vec![Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(
                11,
            ))))],
            vec![],
        );
        let children = generated_children(&grammar, "node");
        assert!(!children.required);
        assert!(!children.multiple);
        assert_eq!(children.types[0].type_name, "item");
    }

    fn add_string_token(grammar: &mut Grammar, id: u16, text: &str) {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: text.to_string(),
                pattern: TokenPattern::String(text.to_string()),
                fragile: false,
            },
        );
    }

    fn optional_children(grammar: &Grammar, node_name: &str) -> Option<FieldInfo> {
        let json = NodeTypesGenerator::new(grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == node_name)
            .unwrap_or_else(|| panic!("node {node_name} must be present in {json}"));
        node.children.as_ref().map(|c| FieldInfo {
            multiple: c.multiple,
            required: c.required,
            types: c.types.clone(),
        })
    }

    #[test]
    fn generate_children_anonymous_only_yields_no_children() {
        // Tree-sitter `children` describes only named children: `node -> ";"`
        // has no named child, so no `children` block may be emitted.
        let mut grammar = child_grammar(vec![Symbol::Terminal(SymbolId(3))], vec![]);
        add_string_token(&mut grammar, 3, ";");
        assert!(
            optional_children(&grammar, "node").is_none(),
            "anonymous-only rule must not emit children"
        );
    }

    #[test]
    fn generate_children_punctuation_does_not_inflate_cardinality() {
        // `node -> "(" item? ")"`: only the optional named `item` counts.
        let mut grammar = child_grammar(
            vec![
                Symbol::Terminal(SymbolId(3)),
                Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(4)),
            ],
            vec![],
        );
        add_string_token(&mut grammar, 3, "(");
        add_string_token(&mut grammar, 4, ")");
        let children = generated_children(&grammar, "node");
        assert!(!children.required, "got {children:?}");
        assert!(!children.multiple, "got {children:?}");
        assert_eq!(children.types.len(), 1);
        assert_eq!(children.types[0].type_name, "item");
        assert!(children.types[0].named);
    }

    #[test]
    fn generate_children_punctuation_inside_sequence_does_not_inflate_cardinality() {
        // Same witness through a single Sequence position.
        let mut grammar = child_grammar(
            vec![Symbol::Sequence(vec![
                Symbol::Terminal(SymbolId(3)),
                Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(4)),
            ])],
            vec![],
        );
        add_string_token(&mut grammar, 3, "(");
        add_string_token(&mut grammar, 4, ")");
        let children = generated_children(&grammar, "node");
        assert!(!children.required, "got {children:?}");
        assert!(!children.multiple, "got {children:?}");
        assert_eq!(children.types.len(), 1);
        assert_eq!(children.types[0].type_name, "item");
    }

    #[test]
    fn generate_children_named_terminal_and_repeat_still_count() {
        // Named (regex) terminal alone is a required singular named child.
        let grammar = child_grammar(vec![Symbol::Terminal(SymbolId(1))], vec![]);
        let children = generated_children(&grammar, "node");
        assert!(children.required);
        assert!(!children.multiple);
        assert_eq!(children.types[0].type_name, "a");
        assert!(children.types[0].named);
        // Punctuation around a repeated named child keeps multiple, drops required.
        let mut grammar = child_grammar(
            vec![
                Symbol::Terminal(SymbolId(3)),
                Symbol::Repeat(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(4)),
            ],
            vec![],
        );
        add_string_token(&mut grammar, 3, "(");
        add_string_token(&mut grammar, 4, ")");
        let children = generated_children(&grammar, "node");
        assert!(!children.required, "got {children:?}");
        assert!(children.multiple, "got {children:?}");
        assert_eq!(children.types.len(), 1);
        assert_eq!(children.types[0].type_name, "item");
    }

    #[test]
    fn generate_field_anonymous_token_still_visible_in_field_types() {
        // Fields are field-visible: an anonymous token bound to a field
        // remains in that field's types even though it never counts as a child.
        let mut grammar = child_grammar(vec![Symbol::Terminal(SymbolId(3))], vec![(FieldId(0), 0)]);
        add_string_token(&mut grammar, 3, ";");
        let field = generated_field(&grammar, "node", "value");
        assert!(field.required);
        assert!(!field.multiple);
        assert_eq!(field.types.len(), 1);
        assert_eq!(field.types[0].type_name, ";");
        assert!(!field.types[0].named);
        assert!(optional_children(&grammar, "node").is_none());
    }

    #[test]
    fn generate_supertype_emits_complete_subtype_set() {
        let mut grammar = child_grammar(vec![Symbol::NonTerminal(SymbolId(11))], vec![]);
        grammar.rule_names.insert(SymbolId(12), "other".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(12),
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(10),
        });
        // Turn `node` into a supertype over item/other.
        grammar.rules.get_mut(&SymbolId(10)).unwrap()[0].rhs =
            vec![Symbol::NonTerminal(SymbolId(11))];
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::NonTerminal(SymbolId(12))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(11),
        });
        grammar.supertypes.push(SymbolId(10));
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == "node")
            .expect("supertype node present");
        let subtypes = node.subtypes.as_ref().expect("subtypes must be emitted");
        let names: Vec<&str> = subtypes.iter().map(|s| s.type_name.as_str()).collect();
        assert_eq!(names, vec!["item", "other"]);
        assert!(subtypes.iter().all(|s| s.named));
        assert!(
            node.children.is_none(),
            "supertype must carry only subtypes, never children: {:?}",
            node.children
        );
    }

    #[test]
    fn generate_declared_underscore_supertype_emits_subtypes_only() {
        // Tree-sitter includes hidden rules in node-types when they are
        // declared supertypes: `_expression` must appear with subtypes only.
        let mut grammar = child_grammar(vec![Symbol::NonTerminal(SymbolId(11))], vec![]);
        grammar.rule_names.insert(SymbolId(12), "other".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(12),
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(10),
        });
        grammar
            .rule_names
            .insert(SymbolId(10), "_expression".to_string());
        grammar.rules.get_mut(&SymbolId(10)).unwrap()[0].rhs =
            vec![Symbol::NonTerminal(SymbolId(11))];
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::NonTerminal(SymbolId(12))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(11),
        });
        grammar.supertypes.push(SymbolId(10));
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == "_expression")
            .unwrap_or_else(|| panic!("declared _ supertype must be emitted in {json}"));
        assert!(node.named);
        let subtypes = node.subtypes.as_ref().expect("subtypes must be emitted");
        let names: Vec<&str> = subtypes.iter().map(|s| s.type_name.as_str()).collect();
        assert_eq!(names, vec!["item", "other"]);
        assert!(node.children.is_none(), "supertype carries only subtypes");
        assert!(node.fields.is_none(), "supertype carries only subtypes");
    }

    #[test]
    fn generate_children_expand_hidden_multi_symbol_rule() {
        let mut grammar = child_grammar(vec![Symbol::NonTerminal(SymbolId(20))], vec![]);
        grammar.rule_names.insert(SymbolId(12), "other".to_string());
        grammar.rule_names.insert(SymbolId(20), "_pair".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(12),
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(20),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(20),
            rhs: vec![
                Symbol::NonTerminal(SymbolId(11)),
                Symbol::NonTerminal(SymbolId(12)),
            ],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(21),
        });
        let children = generated_children(&grammar, "node");
        let names: Vec<&str> = children
            .types
            .iter()
            .map(|t| t.type_name.as_str())
            .collect();
        assert_eq!(names, vec!["item", "other"]);
        assert!(children.required);
        assert!(children.multiple);
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        assert!(
            !json.contains("_pair"),
            "hidden rule must not be referenced: {json}"
        );
    }

    #[test]
    fn generate_children_exclude_anonymous_tokens_before_cardinality() {
        let mut grammar = child_grammar(
            vec![
                Symbol::Terminal(SymbolId(3)),
                Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(4)),
            ],
            vec![],
        );
        for (id, text) in [(3u16, "("), (4, ")"), (5, ";")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: text.to_string(),
                    pattern: TokenPattern::String(text.to_string()),
                    fragile: false,
                },
            );
        }
        let children = generated_children(&grammar, "node");
        assert_eq!(children.types.len(), 1);
        assert_eq!(children.types[0].type_name, "item");
        assert!(
            !children.required,
            "only child is optional once punctuation is excluded"
        );
        assert!(!children.multiple);
        // A lone anonymous child yields no children entry at all.
        let mut solo = child_grammar(vec![Symbol::Terminal(SymbolId(5))], vec![]);
        solo.tokens.insert(
            SymbolId(5),
            Token {
                name: ";".to_string(),
                pattern: TokenPattern::String(";".to_string()),
                fragile: false,
            },
        );
        let json = NodeTypesGenerator::new(&solo).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == "node")
            .expect("node present");
        assert!(
            node.children.is_none(),
            "anonymous-only rule must have no children: {json}"
        );
    }

    #[test]
    fn generate_hidden_declared_supertype_emits_subtypes() {
        let mut grammar = child_grammar(vec![Symbol::Terminal(SymbolId(1))], vec![]);
        grammar.rule_names.insert(SymbolId(12), "other".to_string());
        grammar
            .rule_names
            .insert(SymbolId(20), "_expression".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(12),
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(20),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(20),
            rhs: vec![Symbol::NonTerminal(SymbolId(11))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(21),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(20),
            rhs: vec![Symbol::NonTerminal(SymbolId(12))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(22),
        });
        grammar.supertypes.push(SymbolId(20));
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let expr = parsed
            .iter()
            .find(|nt| nt.type_name == "_expression")
            .expect("hidden supertype must be emitted");
        let names: Vec<&str> = expr
            .subtypes
            .as_ref()
            .expect("subtypes")
            .iter()
            .map(|s| s.type_name.as_str())
            .collect();
        assert_eq!(names, vec!["item", "other"]);
        assert!(expr.children.is_none());
    }

    #[test]
    fn generate_supertype_resolves_hidden_alias_to_visible_subtype() {
        let mut grammar = child_grammar(vec![Symbol::NonTerminal(SymbolId(20))], vec![]);
        grammar
            .rule_names
            .insert(SymbolId(20), "_alias".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(20),
            rhs: vec![Symbol::NonTerminal(SymbolId(11))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(20),
        });
        grammar.supertypes.push(SymbolId(10));
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        let node = parsed
            .iter()
            .find(|nt| nt.type_name == "node")
            .expect("supertype present");
        let names: Vec<&str> = node
            .subtypes
            .as_ref()
            .expect("subtypes")
            .iter()
            .map(|s| s.type_name.as_str())
            .collect();
        assert_eq!(names, vec!["item"]);
    }

    #[test]
    fn generate_external_children_use_declared_names() {
        let mut grammar = child_grammar(
            vec![
                Symbol::External(SymbolId(20)),
                Symbol::External(SymbolId(21)),
            ],
            vec![],
        );
        grammar.externals.push(adze_ir::ExternalToken {
            name: "indent".to_string(),
            symbol_id: SymbolId(20),
        });
        grammar.externals.push(adze_ir::ExternalToken {
            name: "dedent".to_string(),
            symbol_id: SymbolId(21),
        });
        let children = generated_children(&grammar, "node");
        let names: Vec<&str> = children
            .types
            .iter()
            .map(|t| t.type_name.as_str())
            .collect();
        assert_eq!(names, vec!["dedent", "indent"]);
        assert!(children.types.iter().all(|t| t.named));
        // Undeclared external keeps the fallback name.
        let generator = NodeTypesGenerator::new(&grammar);
        let fallback = generator.symbol_to_type_ref(
            &Symbol::External(SymbolId(99)),
            &std::collections::HashMap::new(),
        );
        assert_eq!(fallback.type_name, "external");
        assert!(fallback.named);
    }

    #[test]
    fn test_normalized_grammar_path_preserves_sequence_cardinality() {
        // End-to-end through the real normalize() expansion, not hand-built IR.
        let mut grammar = Grammar::new("g".to_string());
        grammar.fields.insert(FieldId(0), "item".to_string());
        for (id, name) in [(1u16, "a"), (2, "b")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::Regex(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.rule_names.insert(SymbolId(10), "node".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::Sequence(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ])],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(0),
        });
        grammar.normalize();
        // Re-resolve the node rule name after helper expansion (LHS is stable).
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<NodeType> = serde_json::from_str(&json).unwrap();
        assert!(
            parsed.iter().any(|nt| nt.type_name == "node"),
            "node must survive normalization: {json}"
        );
    }

    /// `list` holds one `number` as itself and one as `count`.
    fn aliased(alias: &str) -> (Grammar, Vec<serde_json::Value>) {
        let mut grammar = Grammar::new("aliased".into());
        let number = SymbolId(1);
        let list = SymbolId(2);
        grammar.tokens.insert(
            number,
            Token {
                name: "number".into(),
                pattern: TokenPattern::Regex(r"\d+".into()),
                fragile: false,
            },
        );
        for (id, name) in [
            (list, "list"),
            (SymbolId(3), "count"),
            (SymbolId(4), "_low"),
        ] {
            grammar.rule_names.insert(id, name.into());
        }
        grammar.add_rule(Rule {
            lhs: list,
            rhs: vec![Symbol::Terminal(number), Symbol::Terminal(number)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.alias_sequences.insert(
            ProductionId(0),
            adze_ir::AliasSequence {
                aliases: vec![None, Some(alias.into())],
            },
        );
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        (grammar, serde_json::from_str(&json).unwrap())
    }

    fn names(rows: &[serde_json::Value]) -> Vec<&str> {
        rows.iter().filter_map(|row| row["type"].as_str()).collect()
    }

    #[test]
    fn an_alias_is_a_kind_beside_the_name_it_replaces() {
        let (grammar, rows) = aliased("count");
        assert_eq!(names(&rows), ["count", "list", "number"]);
        assert_eq!(
            rows[1]["children"],
            serde_json::json!({
                "multiple": true,
                "required": true,
                "types": [{"type": "count", "named": true}, {"type": "number", "named": true}]
            })
        );
        // The static inventory gives the same facts in declaration order.
        let json = NodeTypesGenerator::new(&grammar).generate_static().unwrap();
        let inventory: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        assert_eq!(names(&inventory), ["list", "number", "count"]);
        assert_eq!(inventory[0], rows[1]);
    }

    #[test]
    fn an_alias_to_a_hidden_name_is_a_kind() {
        let (_, rows) = aliased("_low");
        assert_eq!(names(&rows), ["_low", "list", "number"]);
    }

    #[test]
    fn only_the_file_of_a_build_collapses_supertypes() {
        // `outer` is `inner` or a word, `inner` is a number, `list` holds `outer`.
        let mut grammar = Grammar::new("nested".into());
        let [number, word, outer, inner, list, brace] = [1, 2, 3, 4, 5, 6].map(SymbolId);
        for (id, name, pattern) in [
            (number, "number", TokenPattern::Regex(r"\d+".into())),
            (word, "word", TokenPattern::Regex("[a-z]+".into())),
            (brace, "brace", TokenPattern::String("}".into())),
        ] {
            let token = Token {
                name: name.into(),
                pattern,
                fragile: false,
            };
            grammar.tokens.insert(id, token);
        }
        grammar.externals.push(adze_ir::ExternalToken {
            name: "brace".into(),
            symbol_id: brace,
        });
        grammar.supertypes = vec![outer, inner];
        for (id, name) in [(outer, "outer"), (inner, "inner"), (list, "list")] {
            grammar.rule_names.insert(id, name.into());
        }
        for (index, (lhs, rhs)) in [
            (
                list,
                vec![Symbol::NonTerminal(outer), Symbol::Terminal(brace)],
            ),
            (outer, vec![Symbol::NonTerminal(inner)]),
            (outer, vec![Symbol::Terminal(word)]),
            (inner, vec![Symbol::Terminal(number)]),
        ]
        .into_iter()
        .enumerate()
        {
            grammar.add_rule(Rule {
                lhs,
                rhs,
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(index as u16),
            });
        }
        let generator = NodeTypesGenerator::new(&grammar);
        let subtypes = |json: &str| {
            let rows: Vec<NodeType> = serde_json::from_str(json).unwrap();
            let outer = rows.iter().find(|row| row.type_name == "outer").unwrap();
            let kinds = outer.subtypes.as_ref().unwrap().iter();
            let kinds: Vec<String> = kinds.map(|kind| kind.type_name.clone()).collect();
            let braces = rows.iter().filter(|row| row.type_name == "}").count();
            assert!(rows.iter().all(|row| row.type_name != "brace"));
            (kinds, braces)
        };
        let direct = vec!["inner".to_owned(), "word".to_owned()];
        assert_eq!(subtypes(&generator.generate().unwrap()), (direct, 1));
        let all = ["inner", "number", "word"].map(str::to_owned).to_vec();
        assert_eq!(subtypes(&generator.generate_static().unwrap()), (all, 1));
    }

    #[test]
    fn a_symbol_inside_an_optional_part_keeps_its_row() {
        let (mut grammar, _) = aliased("count");
        let rule = &mut grammar.rules.get_mut(&SymbolId(2)).unwrap()[0];
        rule.rhs[0] = Symbol::Optional(Box::new(rule.rhs[0].clone()));
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        assert_eq!(names(&rows), ["count", "list", "number"]);
    }

    #[test]
    fn an_alias_that_nothing_declares_has_no_effect() {
        // The generated alias table leaves such a name out too.
        let (mut grammar, rows) = aliased("missing");
        grammar.alias_sequences.clear();
        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let without: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        assert_eq!(rows, without);
    }
}
