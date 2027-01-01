// Query language parser
// Parses Tree-sitter's S-expression query syntax

use super::ast::*;
use adze_ir::{Grammar, SymbolId};
use std::collections::HashMap;

enum Symbols<'a> {
    Grammar(&'a Grammar),
    #[cfg(feature = "query")]
    Language(&'a crate::document::LanguageMetadata),
}

/// Maximum nesting of one pattern. Parsing, matching, formatting and
/// dropping a pattern all recurse once or more per level.
pub(crate) const MAX_PATTERN_DEPTH: usize = 128;

/// Parser for tree-sitter query language
///
/// A pattern may nest at most 128 levels. Deeper input returns
/// [`QueryError::SyntaxError`] at the first node past the limit.
pub struct QueryParser<'a> {
    input: &'a str,
    position: usize,
    depth: usize,
    symbols: Symbols<'a>,
    check_modifiers: bool,
    capture_names: HashMap<String, u32>,
    next_capture_id: u32,
    /// Conditions of the pattern that is being read.
    predicates: Vec<Predicate>,
    property_settings: Vec<PropertySetting>,
    property_predicates: Vec<PropertyPredicate>,
}

impl<'a> QueryParser<'a> {
    /// Create a new query parser
    pub fn new(input: &'a str, grammar: &'a Grammar) -> Self {
        Self::with_symbols(input, Symbols::Grammar(grammar))
    }

    #[cfg(feature = "query")]
    pub(super) fn for_language(
        input: &'a str,
        language: &'a crate::document::LanguageMetadata,
    ) -> Self {
        Self::with_symbols(input, Symbols::Language(language))
    }

    fn with_symbols(input: &'a str, symbols: Symbols<'a>) -> Self {
        Self {
            input,
            position: 0,
            depth: 0,
            symbols,
            check_modifiers: false,
            capture_names: HashMap::new(),
            next_capture_id: 0,
            predicates: Vec::new(),
            property_settings: Vec::new(),
            property_predicates: Vec::new(),
        }
    }

    // A PatternNode has one capture and one quantifier slot. Checked
    // compilers must reject unrepresentable syntax before parsing loses it.
    pub(super) fn parse_checked_syntax(mut self) -> Result<Query, QueryError> {
        self.check_modifiers = true;
        self.parse()
    }

    /// Parse the query
    pub fn parse(mut self) -> Result<Query, QueryError> {
        let mut patterns = Vec::new();
        self.skip_whitespace();

        while !self.is_at_end() {
            let start_byte = self.position;

            // `((kind) @name (#eq? @name "text"))` keeps a pattern and its
            // predicates in one group, as Tree-sitter requires.
            let grouped = self.opens_group();
            if grouped {
                self.consume_char('(');
                self.skip_whitespace();
            }
            if !matches!(self.peek_char(), Some('(' | '[' | '"')) && !self.at_wildcard() {
                return Err(self.syntax_error("Expected '(', '[', '_' or '\"' to start pattern"));
            }
            let mut root = self.parse_pattern_node(true)?;

            self.skip_whitespace();
            while self.peek_ahead("(#") {
                self.parse_condition()?;
                self.skip_whitespace();
            }

            if grouped {
                if !self.consume_char(')') {
                    return Err(self.syntax_error(
                        "Expected ')' to close group. A group holds one pattern and its predicates",
                    ));
                }
                self.parse_postfix_modifiers(&mut root, true)?;
            }

            patterns.push(Pattern {
                root,
                predicates: std::mem::take(&mut self.predicates),
                start_byte,
            });

            self.skip_whitespace();
        }

        Ok(Query {
            source: self.input.to_string(),
            patterns,
            capture_names: self.capture_names,
            property_settings: self.property_settings,
            property_predicates: self.property_predicates,
            subtype_targets: match self.symbols {
                Symbols::Grammar(grammar) => subtype_targets_for(grammar),
                #[cfg(feature = "query")]
                Symbols::Language(language) => language
                    .symbols()
                    .iter()
                    .filter_map(|kind| {
                        let id = kind.symbol_id();
                        let targets = language.subtypes(id);
                        (!targets.is_empty()).then(|| (id, targets.to_vec()))
                    })
                    .collect(),
            },
            // Parsing alone does not bind a schema; `compile_query` records
            // the identity and kind names after this returns.
            schema_identity: None,
            kind_names: std::collections::BTreeMap::new(),
        })
    }

    /// Whether this `(` holds a pattern instead of a node kind.
    fn opens_group(&self) -> bool {
        let Some(inside) = self.rest(self.position).strip_prefix('(') else {
            return false;
        };
        let start = self.after_whitespace(self.input.len() - inside.len());
        let first = self.rest(start);
        first.starts_with(['(', '[', '"']) && !first.starts_with("(#")
    }

    /// Whether `_` stands here on its own.
    fn at_wildcard(&self) -> bool {
        self.rest(self.position)
            .strip_prefix('_')
            // `_?` is an optional wildcard.
            .is_some_and(|rest| rest.starts_with('?') || !rest.starts_with(is_identifier_char))
    }

    /// Parse a predicate or directive, wherever it is in the pattern.
    fn parse_condition(&mut self) -> Result<(), QueryError> {
        self.consume_char('(');
        self.consume_char('#');
        let predicate = self.parse_predicate()?;
        match predicate {
            Predicate::Set {
                property,
                capture,
                value,
            } => self.property_settings.push(PropertySetting {
                key: property,
                value,
                capture,
            }),
            Predicate::Is {
                property,
                capture,
                value,
            } => self.property_predicates.push(PropertyPredicate {
                key: property,
                value,
                capture,
                is_positive: true,
            }),
            Predicate::IsNot {
                property,
                capture,
                value,
            } => self.property_predicates.push(PropertyPredicate {
                key: property,
                value,
                capture,
                is_positive: false,
            }),
            predicate => self.predicates.push(predicate),
        }
        self.skip_whitespace();
        if !self.consume_char(')') {
            return Err(self.syntax_error("Expected ')' after predicate"));
        }
        Ok(())
    }

    /// Parse `[...]`, whose branches are nodes, quoted tokens or fields.
    fn parse_alternatives(&mut self) -> Result<PatternNode, QueryError> {
        self.check_depth()?;
        self.depth += 1;
        self.consume_char('[');
        let mut branches = Vec::new();
        self.skip_whitespace();
        while !self.consume_char(']') {
            if self.is_at_end() {
                return Err(self.syntax_error("Expected ']' to close alternatives"));
            }
            let branch_at = self.position;
            let branch = if let Ok(name) = self.peek_field_name() {
                self.parse_field(name)?
            } else {
                self.parse_pattern_child()?
            };
            let fits = match &branch {
                PatternChild::Anchor => false,
                PatternChild::Token(_) => true,
                PatternChild::Node(node) => node.quantifier == Quantifier::One,
                PatternChild::Field { node, .. } => node.quantifier == Quantifier::One,
            };
            if !fits {
                self.position = branch_at;
                return Err(self.syntax_error(
                    "Each alternative is one node. Put an anchor or quantifier outside the brackets",
                ));
            }
            branches.push(branch);
            self.skip_whitespace();
        }
        if branches.is_empty() {
            return Err(self.syntax_error("Expected a pattern between '[' and ']'"));
        }
        self.depth -= 1;
        Ok(PatternNode::matching(NodeTest::OneOf(branches)))
    }

    /// Parse the `name:` that was seen here and its pattern.
    fn parse_field(&mut self, name: String) -> Result<PatternChild, QueryError> {
        self.parse_identifier()?;
        self.consume_char(':');
        let node = Box::new(self.parse_pattern_node(false)?);
        Ok(PatternChild::Field { name, node })
    }

    // Grouped and bare nodes share the same inline modifiers.
    fn parse_node_head(&mut self, is_root: bool, bare: bool) -> Result<PatternNode, QueryError> {
        self.skip_whitespace();
        let mut node = if self.at_wildcard() {
            self.advance();
            PatternNode::matching(if bare {
                NodeTest::Any
            } else {
                NodeTest::AnyNamed
            })
        } else {
            let node_type = self.parse_identifier()?;
            let symbol = self.find_symbol(&node_type)?;
            PatternNode::new(symbol, self.is_named_symbol(symbol))
        };
        self.skip_whitespace();
        self.parse_capture(&mut node)?;
        self.skip_whitespace();
        self.parse_quantifier(&mut node, is_root)?;
        Ok(node)
    }

    /// Refuse a node, grouped or bare, that would exceed the nesting limit.
    fn check_depth(&self) -> Result<(), QueryError> {
        if self.depth >= MAX_PATTERN_DEPTH {
            return Err(self.syntax_error(&format!(
                "Patterns can nest at most {MAX_PATTERN_DEPTH} levels"
            )));
        }
        Ok(())
    }

    /// Parse a pattern node when opening paren already consumed
    fn parse_pattern_node_no_paren(&mut self, is_root: bool) -> Result<PatternNode, QueryError> {
        self.check_depth()?;
        self.depth += 1;
        let mut node = self.parse_node_head(is_root, false)?;

        // Parse children and fields
        self.skip_whitespace();
        while self.peek_char() != Some(')') {
            if self.is_at_end() {
                return Err(self.syntax_error("Unexpected end of input"));
            }

            // Skip whitespace before checking for field/child
            self.skip_whitespace();

            // Check if we're at the closing paren after whitespace
            if self.peek_char() == Some(')') {
                break;
            }

            // Try to parse as field first
            match self.peek_field_name() {
                Ok(field_name) => {
                    if let PatternChild::Field { name, node: field } =
                        self.parse_field(field_name)?
                    {
                        node.add_field(name, *field);
                    }
                }
                Err(_) if self.peek_ahead("(#") => self.parse_condition()?,
                Err(_) => {
                    // Not a field, parse as regular child
                    let child = self.parse_pattern_child()?;
                    node.add_child(child);

                    // Skip whitespace after child to check for more children
                    self.skip_whitespace();
                }
            }
        }

        self.depth -= 1;
        Ok(node)
    }

    /// Parse a pattern node
    fn parse_pattern_node(&mut self, is_root: bool) -> Result<PatternNode, QueryError> {
        self.skip_whitespace();
        let mut node = match self.peek_char() {
            Some('(') => {
                self.advance();
                let node = self.parse_pattern_node_no_paren(is_root)?;
                if !self.consume_char(')') {
                    return Err(self.syntax_error("Expected ')' to close node"));
                }
                node
            }
            Some('[') => self.parse_alternatives()?,
            Some('"') => PatternNode::matching(NodeTest::Token(self.parse_string()?)),
            _ => {
                self.check_depth()?;
                let node = self.parse_node_head(is_root, true)?;
                if matches!(node.test, NodeTest::Kind) {
                    return Ok(node);
                }
                node
            }
        };
        self.parse_postfix_modifiers(&mut node, is_root)?;
        Ok(node)
    }

    fn parse_postfix_modifiers(
        &mut self,
        node: &mut PatternNode,
        is_root: bool,
    ) -> Result<(), QueryError> {
        loop {
            self.skip_whitespace();
            if !self.parse_quantifier(node, is_root)? && !self.parse_capture(node)? {
                return Ok(());
            }
        }
    }

    fn parse_capture(&mut self, node: &mut PatternNode) -> Result<bool, QueryError> {
        if self.peek_char() != Some('@') {
            return Ok(false);
        }
        if self.check_modifiers && node.capture.is_some() {
            return Err(self.syntax_error("Only one capture per pattern node is supported"));
        }
        self.advance();
        let name = self.parse_identifier()?;
        node.capture = Some(self.get_or_create_capture(&name));
        Ok(true)
    }

    fn parse_quantifier(
        &mut self,
        node: &mut PatternNode,
        is_root: bool,
    ) -> Result<bool, QueryError> {
        let quantifier = match self.peek_char() {
            Some('?') => Quantifier::Optional,
            Some('+') => Quantifier::Plus,
            Some('*') => Quantifier::Star,
            _ => return Ok(false),
        };
        if self.check_modifiers {
            if is_root {
                return Err(
                    self.syntax_error("Quantify a child or field instead of the pattern root")
                );
            }
            if node.quantifier != Quantifier::One {
                return Err(
                    self.syntax_error("Only one quantifier per child or field is supported")
                );
            }
        }
        self.advance();
        node.quantifier = quantifier;
        Ok(true)
    }

    /// Parse a pattern child (node or token)
    fn parse_pattern_child(&mut self) -> Result<PatternChild, QueryError> {
        self.skip_whitespace();

        if self.consume_char('.') {
            Ok(PatternChild::Anchor)
        } else {
            let node = self.parse_pattern_node(false)?;
            Ok(match node.test {
                NodeTest::Token(token)
                    if node.capture.is_none() && node.quantifier == Quantifier::One =>
                {
                    PatternChild::Token(token)
                }
                _ => PatternChild::Node(node),
            })
        }
    }

    /// Parse a predicate
    fn parse_predicate(&mut self) -> Result<Predicate, QueryError> {
        let name = self.parse_identifier()?;

        match name.as_str() {
            "eq?" => self.parse_eq_predicate(),
            "not-eq?" => self.parse_not_eq_predicate(),
            "match?" => self.parse_match_predicate(),
            "not-match?" => self.parse_not_match_predicate(),
            "set!" => self.parse_set_directive(),
            "is?" => self.parse_is_predicate(),
            "is-not?" => self.parse_is_not_predicate(),
            "any-of?" => self.parse_any_of_predicate(),
            _ => Err(QueryError::InvalidPredicate(format!(
                "Unsupported predicate: #{}",
                name
            ))),
        }
    }

    /// Parse #eq? predicate
    fn parse_eq_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture1 = self.parse_capture_ref()?;
        self.skip_whitespace();

        if self.peek_char() == Some('@') {
            let capture2 = self.parse_capture_ref()?;
            Ok(Predicate::Eq {
                capture1,
                capture2: Some(capture2),
                value: None,
            })
        } else {
            let value = self.parse_string()?;
            Ok(Predicate::Eq {
                capture1,
                capture2: None,
                value: Some(value),
            })
        }
    }

    // Similar implementations for other predicates...
    fn parse_not_eq_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture1 = self.parse_capture_ref()?;
        self.skip_whitespace();

        if self.peek_char() == Some('@') {
            let capture2 = self.parse_capture_ref()?;
            Ok(Predicate::NotEq {
                capture1,
                capture2: Some(capture2),
                value: None,
            })
        } else {
            let value = self.parse_string()?;
            Ok(Predicate::NotEq {
                capture1,
                capture2: None,
                value: Some(value),
            })
        }
    }

    fn parse_match_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture = self.parse_capture_ref()?;
        self.skip_whitespace();
        let regex_position = self.position;
        let regex = self.parse_string()?;
        self.validate_predicate_regex(&regex, regex_position)?;
        Ok(Predicate::Match { capture, regex })
    }

    fn parse_not_match_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture = self.parse_capture_ref()?;
        self.skip_whitespace();
        let regex_position = self.position;
        let regex = self.parse_string()?;
        self.validate_predicate_regex(&regex, regex_position)?;
        Ok(Predicate::NotMatch { capture, regex })
    }

    fn validate_predicate_regex(&self, regex: &str, position: usize) -> Result<(), QueryError> {
        regex::Regex::new(regex)
            .map(|_| ())
            .map_err(|error| QueryError::RegexError {
                position,
                pattern: regex.to_string(),
                message: error.to_string(),
            })
    }

    fn parse_set_directive(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let property = self.parse_identifier()?;
        self.skip_whitespace();

        let (capture, value) = if self.peek_char() == Some('@') {
            (Some(self.parse_capture_ref()?), None)
        } else if self.peek_char() == Some('"') {
            (None, Some(self.parse_string()?))
        } else {
            (None, None)
        };

        Ok(Predicate::Set {
            property,
            capture,
            value,
        })
    }

    fn parse_is_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let property = self.parse_identifier()?;
        self.skip_whitespace();

        let (capture, value) = if self.peek_char() == Some('@') {
            (Some(self.parse_capture_ref()?), None)
        } else if self.peek_char() == Some('"') {
            (None, Some(self.parse_string()?))
        } else {
            (None, None)
        };

        Ok(Predicate::Is {
            property,
            capture,
            value,
        })
    }

    fn parse_is_not_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let property = self.parse_identifier()?;
        self.skip_whitespace();

        let (capture, value) = if self.peek_char() == Some('@') {
            (Some(self.parse_capture_ref()?), None)
        } else if self.peek_char() == Some('"') {
            (None, Some(self.parse_string()?))
        } else {
            (None, None)
        };

        Ok(Predicate::IsNot {
            property,
            capture,
            value,
        })
    }

    fn parse_any_of_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture = self.parse_capture_ref()?;
        let mut values = Vec::new();

        self.skip_whitespace();
        while self.peek_char() == Some('"') {
            values.push(self.parse_string()?);
            self.skip_whitespace();
        }

        Ok(Predicate::AnyOf { capture, values })
    }

    // Helper methods

    fn parse_capture_ref(&mut self) -> Result<u32, QueryError> {
        if !self.consume_char('@') {
            return Err(self.syntax_error("Expected '@' for capture reference"));
        }
        let name = self.parse_identifier()?;
        self.capture_names
            .get(&name)
            .copied()
            .ok_or(QueryError::InvalidCapture(name))
    }

    fn get_or_create_capture(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.capture_names.get(name) {
            id
        } else {
            let id = self.next_capture_id;
            self.capture_names.insert(name.to_string(), id);
            self.next_capture_id += 1;
            id
        }
    }

    fn find_symbol(&self, name: &str) -> Result<SymbolId, QueryError> {
        let symbol = match self.symbols {
            Symbols::Grammar(grammar) => grammar
                .tokens
                .iter()
                .find(|(_, token)| token.name == name)
                .map(|(&id, _)| id)
                .or_else(|| {
                    grammar
                        .rules
                        .keys()
                        .copied()
                        .find(|id| grammar.rule_names.get(id).is_some_and(|n| n == name))
                }),
            #[cfg(feature = "query")]
            Symbols::Language(language) => {
                // A quoted literal can have the same spelling as a named kind.
                // Parenthesized names select named nodes, never the literal.
                let mut candidates = language
                    .symbols()
                    .iter()
                    .filter(|kind| kind.name() == name && (kind.is_named() || kind.is_supertype()));
                let first = candidates.next();
                if candidates.next().is_some() {
                    return Err(self.syntax_error(&format!("Ambiguous node type: {name}")));
                }
                first.map(|kind| kind.symbol_id())
            }
        };
        symbol.ok_or_else(|| QueryError::UndefinedNodeType(name.to_string()))
    }

    fn is_named_symbol(&self, _symbol: SymbolId) -> bool {
        // For now, assume all rule symbols are named
        // and token symbols starting with uppercase are named
        true
    }

    fn parse_identifier(&mut self) -> Result<String, QueryError> {
        self.skip_whitespace();
        let start = self.position;

        // First character must be alphabetic or underscore
        if let Some(ch) = self.peek_char()
            && !ch.is_alphabetic()
            && ch != '_'
        {
            return Err(self.syntax_error("Expected identifier"));
        }

        while let Some(ch) = self.peek_char() {
            if is_identifier_char(ch) {
                self.advance();
            } else {
                break;
            }
        }

        if self.position == start {
            return Err(self.syntax_error("Expected identifier"));
        }

        Ok(self.input[start..self.position].to_string())
    }

    fn parse_string(&mut self) -> Result<String, QueryError> {
        if !self.consume_char('"') {
            return Err(self.syntax_error("Expected '\"' to start string"));
        }

        let mut result = String::new();

        while let Some(ch) = self.peek_char() {
            if ch == '"' {
                self.advance();
                return Ok(result);
            } else if ch == '\\' {
                self.advance();
                if let Some(escaped) = self.peek_char() {
                    self.advance();
                    match escaped {
                        'n' => result.push('\n'),
                        'r' => result.push('\r'),
                        't' => result.push('\t'),
                        '\\' => result.push('\\'),
                        '"' => result.push('"'),
                        _ => {
                            result.push('\\');
                            result.push(escaped);
                        }
                    }
                }
            } else {
                result.push(ch);
                self.advance();
            }
        }

        Err(self.syntax_error("Unterminated string"))
    }

    fn peek_field_name(&mut self) -> Result<String, QueryError> {
        let saved_pos = self.position;

        // Try to parse identifier, but catch any errors
        let result = match self.parse_identifier() {
            Ok(name) => name,
            Err(_) => {
                // Not an identifier, restore position and return error
                self.position = saved_pos;
                return Err(QueryError::SyntaxError {
                    position: self.position,
                    message: "Not a field name".to_string(),
                });
            }
        };

        // Check if followed by colon
        if self.peek_char() == Some(':') {
            self.position = saved_pos;
            Ok(result)
        } else {
            self.position = saved_pos;
            Err(QueryError::SyntaxError {
                position: self.position,
                message: "Not a field name".to_string(),
            })
        }
    }

    #[allow(dead_code)]
    fn peek_identifier(&mut self) -> Result<String, QueryError> {
        let saved_pos = self.position;
        let result = self.parse_identifier();
        self.position = saved_pos;
        result
    }

    /// The input from this position on.
    fn rest(&self, position: usize) -> &'a str {
        self.input.get(position..).unwrap_or_default()
    }

    fn peek_ahead(&self, s: &str) -> bool {
        self.rest(self.position).starts_with(s)
    }

    fn skip_whitespace(&mut self) {
        self.position = self.after_whitespace(self.position);
    }

    /// The position after white space and `;` comments.
    fn after_whitespace(&self, mut position: usize) -> usize {
        loop {
            let rest = self.rest(position);
            let text = rest.trim_start();
            position += rest.len() - text.len();
            if !text.starts_with(';') {
                return position;
            }
            position += text.find('\n').unwrap_or(text.len());
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.rest(self.position).chars().next()
    }

    fn consume_char(&mut self, expected: char) -> bool {
        if self.peek_char() == Some(expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn advance(&mut self) {
        if let Some(ch) = self.peek_char() {
            self.position += ch.len_utf8();
        }
    }

    fn is_at_end(&self) -> bool {
        self.position >= self.input.len()
    }

    fn syntax_error(&self, message: &str) -> QueryError {
        QueryError::SyntaxError {
            position: self.position,
            message: message.to_string(),
        }
    }
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '!' | '?')
}

/// Resolved subtype targets per supertype, from the canonical schema.
pub(crate) fn subtype_targets_for(
    grammar: &Grammar,
) -> std::collections::HashMap<SymbolId, Vec<SymbolId>> {
    adze_tablegen::field_schema::subtype_semantics_for_grammar(grammar)
        .into_iter()
        .map(|(supertype, targets)| {
            let ids = targets
                .iter()
                .filter_map(|target| match target {
                    adze_ir::Symbol::Terminal(id)
                    | adze_ir::Symbol::NonTerminal(id)
                    | adze_ir::Symbol::External(id) => Some(*id),
                    _ => None,
                })
                .collect();
            (supertype, ids)
        })
        .collect()
}
