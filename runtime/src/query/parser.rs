// Query language parser
// Parses Tree-sitter's S-expression query syntax

use super::ast::*;
use super::predicate_eval::compile_full_string_regex;
use adze_ir::{Grammar, SymbolId};
use std::collections::HashMap;

enum Symbols<'a> {
    Grammar(&'a Grammar),
    #[cfg(feature = "query")]
    Language(&'a crate::document::LanguageMetadata),
}

/// Parser for tree-sitter query language
pub struct QueryParser<'a> {
    input: &'a str,
    position: usize,
    symbols: Symbols<'a>,
    capture_names: HashMap<String, u32>,
    next_capture_id: u32,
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
            symbols,
            capture_names: HashMap::new(),
            next_capture_id: 0,
        }
    }

    /// Parse the query
    pub fn parse(mut self) -> Result<Query, QueryError> {
        let mut patterns = Vec::new();
        let mut property_settings = Vec::new();
        let mut property_predicates = Vec::new();

        self.skip_whitespace();

        while !self.is_at_end() {
            let start_byte = self.position;

            // Each pattern starts with a '('
            if !self.consume_char('(') {
                return Err(self.syntax_error("Expected '(' to start pattern"));
            }

            // Parse the pattern - the opening paren was already consumed
            let mut root = self.parse_pattern_node_no_paren()?;

            // Consume closing paren of pattern
            if !self.consume_char(')') {
                return Err(self.syntax_error("Expected ')' to close pattern"));
            }
            self.parse_postfix_modifiers(&mut root)?;

            let mut predicates = Vec::new();

            // Parse predicates after the pattern
            self.skip_whitespace();
            while self.peek_char() == Some('(') {
                if self.peek_ahead("(#") {
                    self.consume_char('(');
                    self.consume_char('#');

                    let predicate = self.parse_predicate()?;

                    // Handle property settings and predicates
                    match &predicate {
                        Predicate::Set {
                            property,
                            capture,
                            value,
                        } => {
                            property_settings.push(PropertySetting {
                                key: property.clone(),
                                value: value.clone(),
                                capture: *capture,
                            });
                        }
                        Predicate::Is {
                            property,
                            capture,
                            value,
                        } => {
                            property_predicates.push(PropertyPredicate {
                                key: property.clone(),
                                value: value.clone(),
                                capture: *capture,
                                is_positive: true,
                            });
                        }
                        Predicate::IsNot {
                            property,
                            capture,
                            value,
                        } => {
                            property_predicates.push(PropertyPredicate {
                                key: property.clone(),
                                value: value.clone(),
                                capture: *capture,
                                is_positive: false,
                            });
                        }
                        _ => predicates.push(predicate),
                    }

                    if !self.consume_char(')') {
                        return Err(self.syntax_error("Expected ')' after predicate"));
                    }
                } else {
                    break;
                }
                self.skip_whitespace();
            }

            patterns.push(Pattern {
                root,
                predicates,
                start_byte,
            });

            self.skip_whitespace();
        }

        Ok(Query {
            source: self.input.to_string(),
            patterns,
            capture_names: self.capture_names,
            property_settings,
            property_predicates,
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

    /// Parse a pattern node when opening paren already consumed
    fn parse_pattern_node_no_paren(&mut self) -> Result<PatternNode, QueryError> {
        self.skip_whitespace();

        // Parse node type
        let node_type = self.parse_identifier()?;

        // Look up symbol in grammar
        let symbol = self.find_symbol(&node_type)?;
        let is_named = self.is_named_symbol(symbol);

        let mut node = PatternNode::new(symbol, is_named);

        // Parse capture name
        self.skip_whitespace();
        if self.peek_char() == Some('@') {
            self.consume_char('@');
            let capture_name = self.parse_identifier()?;
            let capture_id = self.get_or_create_capture(&capture_name);
            node.capture = Some(capture_id);
        }

        // Parse quantifier
        self.skip_whitespace();
        match self.peek_char() {
            Some('?') => {
                self.advance();
                node.quantifier = Quantifier::Optional;
            }
            Some('+') => {
                self.advance();
                node.quantifier = Quantifier::Plus;
            }
            Some('*') => {
                self.advance();
                node.quantifier = Quantifier::Star;
            }
            _ => {}
        }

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
                    self.parse_identifier()?; // consume field name
                    self.consume_char(':');
                    self.skip_whitespace(); // Skip whitespace after colon
                    let field_node = self.parse_pattern_node()?;
                    node.add_field(field_name, field_node);
                }
                Err(_) => {
                    // Not a field, parse as regular child
                    let child = self.parse_pattern_child()?;
                    node.add_child(child);

                    // Skip whitespace after child to check for more children
                    self.skip_whitespace();
                }
            }
        }

        Ok(node)
    }

    /// Parse a pattern node
    fn parse_pattern_node(&mut self) -> Result<PatternNode, QueryError> {
        self.skip_whitespace();

        // Check for opening paren (for grouped nodes)
        let has_paren = self.consume_char('(');

        if has_paren {
            let mut node = self.parse_pattern_node_no_paren()?;
            if !self.consume_char(')') {
                return Err(self.syntax_error("Expected ')' to close node"));
            }

            self.parse_postfix_modifiers(&mut node)?;

            Ok(node)
        } else {
            // Parse node type without parens
            let node_type = self.parse_identifier()?;

            // Look up symbol in grammar
            let symbol = self.find_symbol(&node_type)?;
            let is_named = self.is_named_symbol(symbol);

            let mut node = PatternNode::new(symbol, is_named);

            // Parse capture name
            self.skip_whitespace();
            if self.peek_char() == Some('@') {
                self.consume_char('@');
                let capture_name = self.parse_identifier()?;
                let capture_id = self.get_or_create_capture(&capture_name);
                node.capture = Some(capture_id);
            }

            // Parse quantifier
            self.skip_whitespace();
            match self.peek_char() {
                Some('?') => {
                    self.advance();
                    node.quantifier = Quantifier::Optional;
                }
                Some('+') => {
                    self.advance();
                    node.quantifier = Quantifier::Plus;
                }
                Some('*') => {
                    self.advance();
                    node.quantifier = Quantifier::Star;
                }
                _ => {}
            }

            Ok(node)
        }
    }

    fn parse_postfix_modifiers(&mut self, node: &mut PatternNode) -> Result<(), QueryError> {
        let mut saw_modifier = true;

        while saw_modifier {
            saw_modifier = false;
            self.skip_whitespace();

            if let Some(quantifier) = self.parse_quantifier() {
                node.quantifier = quantifier;
                saw_modifier = true;
            }

            self.skip_whitespace();

            if self.peek_char() == Some('@') {
                self.consume_char('@');
                let capture_name = self.parse_identifier()?;
                let capture_id = self.get_or_create_capture(&capture_name);
                node.capture = Some(capture_id);
                saw_modifier = true;
            }
        }

        Ok(())
    }

    fn parse_quantifier(&mut self) -> Option<Quantifier> {
        match self.peek_char() {
            Some('?') => {
                self.advance();
                Some(Quantifier::Optional)
            }
            Some('+') => {
                self.advance();
                Some(Quantifier::Plus)
            }
            Some('*') => {
                self.advance();
                Some(Quantifier::Star)
            }
            _ => None,
        }
    }

    /// Parse a pattern child (node or token)
    fn parse_pattern_child(&mut self) -> Result<PatternChild, QueryError> {
        self.skip_whitespace();

        if self.consume_char('.') {
            Ok(PatternChild::Anchor)
        } else if self.peek_char() == Some('"') {
            // String literal (anonymous token)
            let token = self.parse_string()?;
            Ok(PatternChild::Token(token))
        } else {
            // Pattern node
            let node = self.parse_pattern_node()?;
            Ok(PatternChild::Node(node))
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
        compile_full_string_regex(regex)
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
            if ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == '.' || ch == '!' || ch == '?'
            {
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

    fn peek_ahead(&self, s: &str) -> bool {
        self.input[self.position..].starts_with(s)
    }

    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() || ch == ';' {
                self.advance();
                if ch == ';' {
                    // Skip comment to end of line
                    while let Some(ch) = self.peek_char() {
                        self.advance();
                        if ch == '\n' {
                            break;
                        }
                    }
                }
            } else {
                break;
            }
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.input[self.position..].chars().next()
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
