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
    /// The number of that pattern.
    pattern_index: usize,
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
            pattern_index: 0,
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
            let field = self.check_modifiers && self.peek_field_name().is_ok();
            if !field && !matches!(self.peek_char(), Some('(' | '[' | '"')) && !self.at_wildcard() {
                return Err(self.syntax_error("Expected '(', '[', '_' or '\"' to start pattern"));
            }
            // `((kind) @name (#eq? @name "text"))` keeps a pattern and its
            // predicates in one group, as Tree-sitter requires.
            let mut root = if field {
                let mut parts = Vec::new();
                self.parse_parts(&mut parts)?;
                self.siblings(parts, start_byte)?
            } else if self.opens_group() {
                let group_at = self.position;
                let parts = self.parse_group()?;
                self.siblings(parts, group_at)?
            } else {
                *self.parse_pattern_node()?
            };

            self.skip_whitespace();
            while self.peek_ahead("(#") {
                self.parse_condition()?;
                self.skip_whitespace();
            }
            if self.check_modifiers && root.quantifier != Quantifier::One {
                let mut siblings = PatternNode::matching(NodeTest::Siblings);
                siblings.add_child(PatternChild::Node(root));
                root = siblings;
            }

            patterns.push(Pattern {
                root,
                predicates: std::mem::take(&mut self.predicates),
                start_byte,
            });
            self.pattern_index = patterns.len();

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
                Symbols::Language(language) => {
                    let named = shown_kinds(language);
                    let kinds = language.symbols().iter();
                    kinds
                        .filter_map(|kind| {
                            let id = kind.symbol_id();
                            let mut targets = language.subtypes(id).to_vec();
                            if kind.is_named() && kind.is_visible() {
                                let same = named.get(kind.name()).into_iter().flatten();
                                targets.extend(same.copied().filter(|other| *other != id));
                            }
                            (!targets.is_empty()).then_some((id, targets))
                        })
                        .collect()
                }
            },
            // Parsing alone does not bind a schema; `compile_query` records
            // the identity and kind names after this returns.
            schema_identity: None,
            kind_names: std::collections::BTreeMap::new(),
        })
    }

    /// Parse `(...)` that holds patterns instead of one node. A group inside a
    /// group adds its parts to it, unless it has a single part.
    fn parse_group(&mut self) -> Result<Vec<PatternChild>, QueryError> {
        self.check_depth()?;
        self.depth += 1;
        self.consume_char('(');
        let mut parts = Vec::new();
        self.skip_whitespace();
        while !self.consume_char(')') {
            if self.is_at_end() {
                return Err(self.syntax_error("Expected ')' to close group"));
            }
            if self.peek_ahead("(#") {
                self.parse_condition()?;
            } else {
                self.parse_parts(&mut parts)?;
            }
            self.skip_whitespace();
        }
        self.depth -= 1;
        self.finish_group(parts)
    }

    /// Parse what stands behind the `)` of a group.
    fn finish_group(
        &mut self,
        mut parts: Vec<PatternChild>,
    ) -> Result<Vec<PatternChild>, QueryError> {
        self.skip_whitespace();
        // An anchor at the end counts for nothing below a node, and the top of a
        // query refuses it.
        let alone = match parts.split_first() {
            Some((first, rest)) => {
                let is_anchor = |part: &PatternChild| matches!(part, PatternChild::Anchor);
                !is_anchor(first) && rest.iter().all(is_anchor)
            }
            None => false,
        };
        if self.peek_char() == Some('@') || alone {
            // What stands behind the group belongs to its node. Of several
            // siblings, Tree-sitter gives a capture to the first.
            if let Some(first) = parts.first_mut()
                && let PatternChild::Token(text) = first
            {
                let node = PatternNode::matching(NodeTest::Token(std::mem::take(text)));
                *first = PatternChild::Node(node);
            }
            let node = match parts.first_mut() {
                Some(PatternChild::Node(node)) => Some(node),
                Some(PatternChild::Field { node, .. }) => Some(&mut **node),
                _ => None,
            };
            if let Some(node) = node {
                if alone {
                    self.parse_postfix_modifiers(node)?;
                }
                while self.parse_capture(node)? {
                    self.skip_whitespace();
                }
            }
        }
        if matches!(self.peek_char(), Some('@' | '?' | '*' | '+')) {
            return Err(
                self.syntax_error("A quantifier needs one pattern, not a group of siblings")
            );
        }
        Ok(parts)
    }

    /// Parse a group below a node. Tree-sitter ignores an anchor at its end.
    fn parse_inner_group(&mut self) -> Result<Vec<PatternChild>, QueryError> {
        let mut parts = self.parse_group()?;
        while matches!(parts.last(), Some(PatternChild::Anchor)) {
            parts.pop();
        }
        if parts.is_empty() {
            return Err(self.syntax_error("A group needs a pattern"));
        }
        Ok(parts)
    }

    /// Parse one part of a list of children: a node, token, field, anchor or
    /// group.
    ///
    /// Patterns nest through the functions from here to
    /// `parse_pattern_node_no_paren`. Without optimization every temporary value
    /// has its own place on the stack, and a pattern or an error is large. So
    /// those on the way down only pass boxed nodes on, and what builds or moves
    /// a node is in functions that have returned before the next level starts.
    fn parse_parts(&mut self, parts: &mut Vec<PatternChild>) -> Result<(), QueryError> {
        if self.opens_group() {
            parts.append(&mut self.parse_inner_group()?);
            return Ok(());
        }
        match self.peek_field_name() {
            Ok(name) => self.parse_field_part(name, parts),
            Err(_) => self.parse_pattern_child(parts),
        }
    }

    /// Parse the `name:` that was seen here and its pattern or group.
    fn parse_field_part(
        &mut self,
        name: String,
        parts: &mut Vec<PatternChild>,
    ) -> Result<(), QueryError> {
        self.parse_identifier()?;
        self.consume_char(':');
        self.skip_whitespace();
        if !self.opens_group() {
            let node = self.parse_pattern_node()?;
            push_field(parts, name, node);
            return Ok(());
        }
        let group_at = self.position;
        let group = self.parse_inner_group()?;
        self.add_field_group(name, group, group_at, parts)
    }

    /// Add the one pattern of a group behind `name:`, and the anchors beside it.
    fn add_field_group(
        &self,
        name: String,
        group: Vec<PatternChild>,
        group_at: usize,
        parts: &mut Vec<PatternChild>,
    ) -> Result<(), QueryError> {
        let nodes = group
            .iter()
            .filter(|part| !matches!(part, PatternChild::Anchor));
        if nodes.count() != 1 {
            self.single(Vec::new(), group_at)?;
        }
        for part in group {
            parts.push(match part {
                PatternChild::Anchor => part,
                part => PatternChild::Field {
                    name: name.clone(),
                    node: self.single(vec![part], group_at)?,
                },
            });
        }
        Ok(())
    }

    /// The pattern for a group that stands where one pattern is expected.
    fn single(
        &self,
        mut parts: Vec<PatternChild>,
        group_at: usize,
    ) -> Result<Box<PatternNode>, QueryError> {
        match (parts.pop(), parts.is_empty()) {
            (Some(PatternChild::Node(node)), true) => Ok(Box::new(node)),
            _ => Err(QueryError::SyntaxError {
                position: group_at,
                message: "A group of siblings can stand only at the top of a query or in a \
                          list of children"
                    .to_string(),
            }),
        }
    }

    /// The root pattern for a group at the top of a query.
    fn siblings(
        &self,
        parts: Vec<PatternChild>,
        group_at: usize,
    ) -> Result<PatternNode, QueryError> {
        let refuse = |message: &str| {
            Err(QueryError::SyntaxError {
                position: group_at,
                message: message.to_string(),
            })
        };
        match parts.as_slice() {
            [] => refuse("A group needs a pattern"),
            [PatternChild::Anchor, ..] | [.., PatternChild::Anchor] => {
                refuse("An anchor at the top of a query needs a pattern on both sides")
            }
            [PatternChild::Node(_)] => Ok(*self.single(parts, group_at)?),
            _ => {
                let mut root = PatternNode::matching(NodeTest::Siblings);
                root.children = parts;
                Ok(root)
            }
        }
    }

    /// Whether this `(` holds a pattern instead of a node kind.
    fn opens_group(&self) -> bool {
        let Some(inside) = self.rest(self.position).strip_prefix('(') else {
            return false;
        };
        let start = self.after_whitespace(self.input.len() - inside.len());
        let first = self.rest(start);
        first.starts_with(['(', '[', '"', '.']) && !first.starts_with("(#")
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
                pattern_index: self.pattern_index,
                key: property,
                value,
                capture,
            }),
            Predicate::Is {
                property,
                capture,
                value,
            } => self.property_predicates.push(PropertyPredicate {
                pattern_index: self.pattern_index,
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
                pattern_index: self.pattern_index,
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
    fn parse_alternatives(&mut self) -> Result<Box<PatternNode>, QueryError> {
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
            if let Ok(name) = self.peek_field_name() {
                self.parse_field(name, &mut branches)?;
            } else {
                self.parse_pattern_child(&mut branches)?;
            }
            let fits = match branches.last() {
                Some(PatternChild::Token(_)) => true,
                Some(PatternChild::Node(node)) => node.quantifier == Quantifier::One,
                Some(PatternChild::Field { node, .. }) => node.quantifier == Quantifier::One,
                Some(PatternChild::Anchor) | None => false,
            };
            if !fits {
                self.position = branch_at;
                return Err(self.syntax_error(
                    "Each alternative is one node. Put an anchor or quantifier outside the brackets",
                ));
            }
            self.skip_whitespace();
        }
        if branches.is_empty() {
            return Err(self.syntax_error("Expected a pattern between '[' and ']'"));
        }
        self.depth -= 1;
        Ok(boxed(NodeTest::OneOf(branches)))
    }

    /// Parse the `name:` that was seen here and its pattern.
    fn parse_field(
        &mut self,
        name: String,
        branches: &mut Vec<PatternChild>,
    ) -> Result<(), QueryError> {
        self.parse_identifier()?;
        self.consume_char(':');
        let node = self.parse_pattern_node()?;
        push_field(branches, name, node);
        Ok(())
    }

    // Grouped and bare nodes share the same inline modifiers.
    fn parse_node_head(&mut self, bare: bool) -> Result<Box<PatternNode>, QueryError> {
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
            if node_type == "ERROR" && self.find_symbol("ERROR").is_err() {
                PatternNode::matching(NodeTest::Error)
            } else {
                let symbol = self.find_symbol(&node_type)?;
                if !bare {
                    self.skip_whitespace();
                }
                if !bare && self.consume_char('/') {
                    let kind = self.parse_identifier()?;
                    let kind = self.find_symbol(&kind)?;
                    let mut node = PatternNode::new(kind, self.is_named_symbol(kind));
                    node.supertype = Some(symbol);
                    node
                } else {
                    PatternNode::new(symbol, self.is_named_symbol(symbol))
                }
            }
        };
        self.skip_whitespace();
        self.parse_capture(&mut node)?;
        self.skip_whitespace();
        self.parse_quantifier(&mut node)?;
        Ok(Box::new(node))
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
    fn parse_pattern_node_no_paren(&mut self) -> Result<Box<PatternNode>, QueryError> {
        self.check_depth()?;
        self.depth += 1;
        let mut node = self.parse_node_head(false)?;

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

            if self.consume_char('!') {
                node.absent_fields.push(self.parse_identifier()?);
            } else if self.peek_ahead("(#") {
                self.parse_condition()?;
            } else {
                let mut parts = Vec::new();
                self.parse_parts(&mut parts)?;
                add_parts(&mut node, parts);
            }
            self.skip_whitespace();
        }

        self.depth -= 1;
        Ok(node)
    }

    /// Parse a pattern node
    fn parse_pattern_node(&mut self) -> Result<Box<PatternNode>, QueryError> {
        self.skip_whitespace();
        let mut node = match self.peek_char() {
            Some('(') if self.opens_group() => {
                let group_at = self.position;
                let parts = self.parse_group()?;
                self.single(parts, group_at)?
            }
            Some('(') => {
                self.advance();
                let node = self.parse_pattern_node_no_paren()?;
                if !self.consume_char(')') {
                    return Err(self.syntax_error("Expected ')' to close node"));
                }
                node
            }
            Some('[') => self.parse_alternatives()?,
            Some('"') => boxed(NodeTest::Token(self.parse_string()?)),
            _ => {
                self.check_depth()?;
                let node = self.parse_node_head(true)?;
                if matches!(node.test, NodeTest::Kind) {
                    return Ok(node);
                }
                node
            }
        };
        self.parse_postfix_modifiers(&mut node)?;
        Ok(node)
    }

    fn parse_postfix_modifiers(&mut self, node: &mut PatternNode) -> Result<(), QueryError> {
        loop {
            self.skip_whitespace();
            if !self.parse_quantifier(node)? && !self.parse_capture(node)? {
                return Ok(());
            }
        }
    }

    fn parse_capture(&mut self, node: &mut PatternNode) -> Result<bool, QueryError> {
        if self.peek_char() != Some('@') {
            return Ok(false);
        }
        self.advance();
        let name = self.parse_identifier()?;
        let capture = self.get_or_create_capture(&name);
        if node.capture.is_none() {
            node.capture = Some(capture);
        } else {
            node.more_captures.push(capture);
        }
        Ok(true)
    }

    fn parse_quantifier(&mut self, node: &mut PatternNode) -> Result<bool, QueryError> {
        let quantifier = match self.peek_char() {
            Some('?') => Quantifier::Optional,
            Some('+') => Quantifier::Plus,
            Some('*') => Quantifier::Star,
            _ => return Ok(false),
        };
        if self.check_modifiers && node.quantifier != Quantifier::One {
            return Err(self.syntax_error("Only one quantifier per child or field is supported"));
        }
        self.advance();
        node.quantifier = quantifier;
        Ok(true)
    }

    /// Parse a pattern child (node or token) and add it to `parts`.
    fn parse_pattern_child(&mut self, parts: &mut Vec<PatternChild>) -> Result<(), QueryError> {
        self.skip_whitespace();
        if self.consume_char('.') {
            parts.push(PatternChild::Anchor);
        } else {
            let node = self.parse_pattern_node()?;
            push_child(parts, node);
        }
        Ok(())
    }

    /// Parse a predicate
    fn parse_predicate(&mut self) -> Result<Predicate, QueryError> {
        let name = self.parse_identifier()?;

        match name.as_str() {
            "eq?" => {
                let (capture1, capture2, value) = self.parse_comparison()?;
                Ok(Predicate::Eq {
                    capture1,
                    capture2,
                    value,
                })
            }
            "not-eq?" => {
                let (capture1, capture2, value) = self.parse_comparison()?;
                Ok(Predicate::NotEq {
                    capture1,
                    capture2,
                    value,
                })
            }
            "match?" => self.parse_match_predicate(),
            "not-match?" => self.parse_not_match_predicate(),
            "set!" => {
                let (property, capture, value) = self.parse_property()?;
                Ok(Predicate::Set {
                    property,
                    capture,
                    value,
                })
            }
            "is?" => {
                let (property, capture, value) = self.parse_property()?;
                Ok(Predicate::Is {
                    property,
                    capture,
                    value,
                })
            }
            "is-not?" => {
                let (property, capture, value) = self.parse_property()?;
                Ok(Predicate::IsNot {
                    property,
                    capture,
                    value,
                })
            }
            "any-of?" => {
                let (capture, values) = self.parse_listed()?;
                Ok(Predicate::AnyOf { capture, values })
            }
            "not-any-of?" => {
                let (capture, values) = self.parse_listed()?;
                let values: Vec<_> = values.iter().map(|value| regex::escape(value)).collect();
                Ok(Predicate::NotMatch {
                    capture,
                    // No text equals one of no values.
                    regex: if values.is_empty() {
                        r"[^\s\S]".to_owned()
                    } else {
                        format!("\\A(?:{})\\z", values.join("|"))
                    },
                })
            }
            // Tree-sitter's own library tests these, so ignoring them would
            // give other matches.
            "any-eq?" | "any-not-eq?" | "any-match?" | "any-not-match?" => Err(
                QueryError::InvalidPredicate(format!("Unsupported predicate: #{name}")),
            ),
            // The caller reads and applies the others, as with Tree-sitter.
            _ if self.check_modifiers && name.ends_with(['?', '!']) => Ok(Predicate::Custom {
                name,
                args: self.parse_arguments()?,
            }),
            _ => Err(QueryError::InvalidPredicate(format!(
                "Unsupported predicate: #{name}"
            ))),
        }
    }

    /// Parse `@capture` and what to compare it with, a capture or a text.
    fn parse_comparison(&mut self) -> Result<(u32, Option<u32>, Option<String>), QueryError> {
        self.skip_whitespace();
        let first = self.parse_capture_ref()?;
        self.skip_whitespace();
        if self.peek_char() == Some('@') {
            Ok((first, Some(self.parse_capture_ref()?), None))
        } else {
            Ok((first, None, Some(self.parse_text()?)))
        }
    }

    /// Parse `@capture` and the texts behind it.
    fn parse_listed(&mut self) -> Result<(u32, Vec<String>), QueryError> {
        self.skip_whitespace();
        let capture = self.parse_capture_ref()?;
        let mut values = Vec::new();
        self.skip_whitespace();
        while self.peek_char() != Some(')') {
            values.push(self.parse_text()?);
            self.skip_whitespace();
        }
        Ok((capture, values))
    }

    /// Parse the key and value of a property, with a capture before or
    /// behind the key.
    fn parse_property(&mut self) -> Result<(String, Option<u32>, Option<String>), QueryError> {
        let mut capture = None;
        let mut texts = Vec::new();
        for argument in self.parse_arguments()? {
            match argument {
                PredicateArg::Capture(id) if capture.is_none() => capture = Some(id),
                PredicateArg::String(text) if texts.len() < 2 => texts.push(text),
                _ => return Err(self.syntax_error("Expected ')' after predicate")),
            }
        }
        let mut texts = texts.into_iter();
        let key = texts
            .next()
            .ok_or_else(|| self.syntax_error("Expected a property name"))?;
        Ok((key, capture, texts.next()))
    }

    /// Parse every argument up to the closing parenthesis.
    fn parse_arguments(&mut self) -> Result<Vec<PredicateArg>, QueryError> {
        let mut arguments = Vec::new();
        self.skip_whitespace();
        while !matches!(self.peek_char(), Some(')') | None) {
            arguments.push(if self.peek_char() == Some('@') {
                PredicateArg::Capture(self.parse_capture_ref()?)
            } else {
                PredicateArg::String(self.parse_text()?)
            });
            self.skip_whitespace();
        }
        Ok(arguments)
    }

    /// Parse a quoted text or a bare word, which stands for itself.
    fn parse_text(&mut self) -> Result<String, QueryError> {
        let rest = self.rest(self.position);
        let end = rest.find(|ch| !is_identifier_char(ch));
        let word = rest.get(..end.unwrap_or(rest.len())).unwrap_or_default();
        if word.is_empty() {
            return self.parse_string();
        }
        self.position += word.len();
        Ok(word.to_string())
    }

    fn parse_match_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture = self.parse_capture_ref()?;
        self.skip_whitespace();
        let regex_position = self.position;
        let regex = self.parse_text()?;
        self.validate_predicate_regex(&regex, regex_position)?;
        Ok(Predicate::Match { capture, regex })
    }

    fn parse_not_match_predicate(&mut self) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        let capture = self.parse_capture_ref()?;
        self.skip_whitespace();
        let regex_position = self.position;
        let regex = self.parse_text()?;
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
                // A rule and an alias can share a name. `shown_kinds` lists the
                // others beside the first.
                candidates.next().map(|kind| kind.symbol_id())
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

// A debug build gives every temporary pattern its own place in the frame of the
// function that makes it. The functions below keep that place out of the frames
// that wait for the next level of a nested pattern.

fn boxed(test: NodeTest) -> Box<PatternNode> {
    Box::new(PatternNode::matching(test))
}

/// Add a pattern, or the text alone of a token without a capture or quantifier.
#[expect(
    clippy::boxed_local,
    reason = "unboxing in the caller would put the pattern into its frame"
)]
fn push_child(parts: &mut Vec<PatternChild>, node: Box<PatternNode>) {
    let node = *node;
    parts.push(match node.test {
        NodeTest::Token(token) if node.capture.is_none() && node.quantifier == Quantifier::One => {
            PatternChild::Token(token)
        }
        _ => PatternChild::Node(node),
    });
}

fn push_field(parts: &mut Vec<PatternChild>, name: String, node: Box<PatternNode>) {
    parts.push(PatternChild::Field { name, node });
}

fn add_parts(node: &mut PatternNode, parts: Vec<PatternChild>) {
    for part in parts {
        match part {
            PatternChild::Field { name, node: field } => node.add_field(name, *field),
            part => node.add_child(part),
        }
    }
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '!' | '?')
}

/// The other named kinds that the tree shows under the name of `kind`.
#[cfg(feature = "query")]
fn shown_kinds(
    language: &crate::document::LanguageMetadata,
) -> std::collections::HashMap<&str, Vec<SymbolId>> {
    let mut kinds: std::collections::HashMap<_, Vec<_>> = std::collections::HashMap::new();
    for kind in language.symbols() {
        if kind.is_named() && kind.is_visible() {
            kinds.entry(kind.name()).or_default().push(kind.symbol_id());
        }
    }
    kinds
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
