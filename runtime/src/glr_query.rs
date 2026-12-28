//! Query processing for GLR parse forests.
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

// Query support for GLR parse results
// Implements Tree-sitter's query language for pattern matching on GLR trees

use adze_ir::{Grammar, SymbolId};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;

/// A simple tree representation for query matching
#[derive(Debug, Clone)]
pub struct Subtree {
    pub symbol: SymbolId,
    pub children: Vec<Subtree>,
    #[allow(dead_code)]
    pub start_byte: usize,
    #[allow(dead_code)]
    pub end_byte: usize,
}

/// A query pattern for matching against GLR parse trees
#[derive(Debug, Clone)]
pub struct Query {
    /// The patterns to match
    pub patterns: Vec<Pattern>,
    /// Capture names mapped to indices
    pub capture_names: HashMap<String, u32>,
    /// Predicate functions
    pub predicates: Vec<Predicate>,
}

/// A pattern is a tree structure to match
#[derive(Debug, Clone)]
pub struct Pattern {
    /// The root node of the pattern
    pub root: PatternNode,
    /// Predicates that must be satisfied
    pub predicate_indices: Vec<usize>,
}

/// A node in a pattern tree
#[derive(Debug, Clone)]
pub struct PatternNode {
    /// The symbol to match (None for wildcard)
    symbol: Option<SymbolId>,
    /// Capture name if this node should be captured
    capture: Option<String>,
    /// Child patterns
    children: Vec<PatternChild>,
    /// Whether this is an anchor (must match at root)
    #[allow(dead_code)]
    is_anchor: bool,
}

/// A child in a pattern can be required or have quantifiers
#[derive(Debug, Clone)]
pub struct PatternChild {
    /// The child pattern node
    node: PatternNode,
    /// Quantifier for this child
    quantifier: Quantifier,
    /// Whether this is a field name match
    #[allow(dead_code)]
    field_name: Option<String>,
}

/// Quantifiers for pattern matching
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantifier {
    /// Exactly one (default)
    One,
    /// Zero or one (?)
    ZeroOrOne,
    /// Zero or more (*)
    ZeroOrMore,
    /// One or more (+)
    OneOrMore,
}

/// Predicates for additional matching constraints
///
/// Each one compares the source text of its captures, so it needs
/// [`QueryCursor::matches_with_source`]. A capture with no text fails the
/// constraint, and a repeated capture must satisfy it every time.
#[derive(Debug, Clone)]
pub enum Predicate {
    /// #eq? predicate - captures must be equal
    Equal(Vec<u32>),
    /// #not-eq? predicate - captures must not be equal
    NotEqual(Vec<u32>),
    /// #match? predicate - capture must match regex
    Match(u32, String),
    /// #not-match? predicate - capture must not match regex
    NotMatch(u32, String),
    /// #any-of? predicate - capture must be one of values
    AnyOf(u32, Vec<String>),
}

/// A match found by running a query against a GLR-forest [`Subtree`].
///
/// This is the GLR-forest-specific shape: captures hold `Subtree`s, not
/// `ParseNode`s. It shares its name — but not its definition — with
/// `query::matcher::QueryMatch` (source-free tree matcher) and
/// `query::matcher_v2::QueryMatch` (source-aware; the recommended primary,
/// see #861). The document-backed matcher is the recommended entry point
/// for new code; do not unify these types here.
#[derive(Debug, Clone)]
pub struct QueryMatch {
    /// Index of the pattern that matched
    pub pattern_index: usize,
    /// Captured nodes
    pub captures: Vec<QueryCapture>,
}

/// A captured node from a GLR-forest query match.
///
/// Holds a [`Subtree`], unlike the same-named `query::matcher::QueryCapture`
/// and `query::matcher_v2::QueryCapture` types, which capture recursive-tree
/// nodes instead.
#[derive(Debug, Clone)]
pub struct QueryCapture {
    /// Index of the capture
    pub index: u32,
    /// The captured subtree
    pub subtree: Subtree,
}

/// Query parser for Tree-sitter query syntax
///
/// Error positions are byte offsets into the query text. A pattern may nest
/// at most 128 levels. The parser refuses the next opening parenthesis with
/// [`QueryError::ExpectedCloseParen`].
pub struct QueryParser<'a> {
    grammar: &'a Grammar,
    input: &'a str,
    position: usize,
    depth: usize,
}

/// Parsing, matching and dropping a pattern recurse for every level.
const MAX_PATTERN_DEPTH: usize = 128;

impl<'a> QueryParser<'a> {
    pub fn new(grammar: &'a Grammar, input: &'a str) -> Self {
        Self {
            grammar,
            input,
            position: 0,
            depth: 0,
        }
    }

    /// Parse a query string
    pub fn parse(mut self) -> Result<Query, QueryError> {
        let mut patterns = Vec::new();
        let mut capture_names = HashMap::new();
        let mut predicates = Vec::new();
        let mut next_capture_id = 0;

        self.skip_whitespace();
        while !self.is_at_end() {
            // Parse a pattern
            let (pattern_node, pattern_predicates) =
                self.parse_pattern(&mut capture_names, &mut next_capture_id)?;

            let predicate_start = predicates.len();
            for pred in pattern_predicates {
                predicates.push(pred);
            }
            let predicate_end = predicates.len();

            patterns.push(Pattern {
                root: pattern_node,
                predicate_indices: (predicate_start..predicate_end).collect(),
            });

            self.skip_whitespace();
        }

        if patterns.is_empty() {
            return Err(QueryError::EmptyQuery);
        }

        Ok(Query {
            patterns,
            capture_names,
            predicates,
        })
    }

    /// Parse a single pattern
    fn parse_pattern(
        &mut self,
        capture_names: &mut HashMap<String, u32>,
        next_capture_id: &mut u32,
    ) -> Result<(PatternNode, Vec<Predicate>), QueryError> {
        self.skip_whitespace();

        if !self.consume_char('(') {
            return Err(QueryError::ExpectedOpenParen(self.position));
        }

        let node = self.parse_pattern_node(capture_names, next_capture_id)?;
        let mut predicates = Vec::new();

        // Parse predicates
        self.skip_whitespace();
        while self.peek_char() == Some('(') && self.peek_ahead(1) == Some('#') {
            predicates.push(self.parse_predicate(capture_names)?);
            self.skip_whitespace();
        }

        Ok((node, predicates))
    }

    /// Parse a pattern node
    fn parse_pattern_node(
        &mut self,
        capture_names: &mut HashMap<String, u32>,
        next_capture_id: &mut u32,
    ) -> Result<PatternNode, QueryError> {
        self.depth += 1;
        self.skip_whitespace();

        // Check for anchor
        let is_anchor = self.consume_char('.');

        // Parse node type or wildcard
        let symbol = if self.consume_char('_') {
            None // Wildcard
        } else {
            let node_type = self.parse_identifier()?;
            self.find_symbol(&node_type)?
        };

        // Parse children
        let mut children = Vec::new();
        self.skip_whitespace();

        while self.peek_char() != Some(')') && !self.is_at_end() {
            // Check for field name
            let field_name = if self.peek_char() == Some('[') {
                self.advance();
                let name = self.parse_identifier()?;
                if !self.consume_char(']') {
                    return Err(QueryError::ExpectedCloseBracket(self.position));
                }
                self.skip_whitespace();
                if !self.consume_char(':') {
                    return Err(QueryError::ExpectedColon(self.position));
                }
                Some(name)
            } else {
                None
            };

            // Parse child pattern
            self.skip_whitespace();
            if self.depth >= MAX_PATTERN_DEPTH {
                return Err(QueryError::ExpectedCloseParen(self.position));
            }
            if !self.consume_char('(') {
                return Err(QueryError::ExpectedOpenParen(self.position));
            }

            let child_node = self.parse_pattern_node(capture_names, next_capture_id)?;

            // Parse quantifier
            self.skip_whitespace();
            let quantifier = match self.peek_char() {
                Some('?') => {
                    self.advance();
                    Quantifier::ZeroOrOne
                }
                Some('*') => {
                    self.advance();
                    Quantifier::ZeroOrMore
                }
                Some('+') => {
                    self.advance();
                    Quantifier::OneOrMore
                }
                _ => Quantifier::One,
            };

            children.push(PatternChild {
                node: child_node,
                quantifier,
                field_name,
            });

            self.skip_whitespace();
        }

        if !self.consume_char(')') {
            return Err(QueryError::ExpectedCloseParen(self.position));
        }
        self.depth -= 1;

        // Check for capture after the node
        self.skip_whitespace();
        let capture = if self.peek_char() == Some('@') {
            self.advance();
            let name = self.parse_identifier()?;
            if !capture_names.contains_key(&name) {
                capture_names.insert(name.clone(), *next_capture_id);
                *next_capture_id += 1;
            }
            Some(name)
        } else {
            None
        };

        Ok(PatternNode {
            symbol,
            capture,
            children,
            is_anchor,
        })
    }

    /// Parse a predicate
    fn parse_predicate(
        &mut self,
        capture_names: &HashMap<String, u32>,
    ) -> Result<Predicate, QueryError> {
        self.skip_whitespace();
        if !self.consume_char('(') {
            return Err(QueryError::ExpectedOpenParen(self.position));
        }
        if !self.consume_char('#') {
            return Err(QueryError::ExpectedHash(self.position));
        }

        let predicate_name = self.parse_identifier()?;
        if !self.consume_char('?') {
            return Err(QueryError::ExpectedQuestionMark(self.position));
        }

        self.skip_whitespace();

        let predicate = match predicate_name.as_str() {
            "eq" | "not-eq" => {
                let mut captures = Vec::new();
                while self.peek_char() == Some('@') {
                    self.advance();
                    let name = self.parse_identifier()?;
                    let id = capture_names
                        .get(&name)
                        .ok_or(QueryError::UnknownCapture(name))?;
                    captures.push(*id);
                    self.skip_whitespace();
                }
                if captures.len() < 2 {
                    return Err(QueryError::InvalidPredicate(format!(
                        "{predicate_name}? requires at least 2 captures"
                    )));
                }
                if predicate_name == "eq" {
                    Predicate::Equal(captures)
                } else {
                    Predicate::NotEqual(captures)
                }
            }
            "match" | "not-match" => {
                let capture_id = self.parse_predicate_capture(capture_names)?;
                let pattern = self.parse_string()?;
                if let Err(error) = regex::Regex::new(&pattern) {
                    return Err(QueryError::InvalidPredicate(format!(
                        "{predicate_name}? has an invalid regex: {error}"
                    )));
                }
                if predicate_name == "match" {
                    Predicate::Match(capture_id, pattern)
                } else {
                    Predicate::NotMatch(capture_id, pattern)
                }
            }
            "any-of" => {
                let capture_id = self.parse_predicate_capture(capture_names)?;
                let mut values = Vec::new();
                while self.peek_char() == Some('"') {
                    values.push(self.parse_string()?);
                    self.skip_whitespace();
                }
                if values.is_empty() {
                    return Err(QueryError::ExpectedString(self.position));
                }
                Predicate::AnyOf(capture_id, values)
            }
            _ => return Err(QueryError::UnknownPredicate(predicate_name)),
        };

        self.skip_whitespace();
        if !self.consume_char(')') {
            return Err(QueryError::ExpectedCloseParen(self.position));
        }

        Ok(predicate)
    }

    /// Parse the capture a predicate applies to and the space after it
    fn parse_predicate_capture(
        &mut self,
        capture_names: &HashMap<String, u32>,
    ) -> Result<u32, QueryError> {
        if !self.consume_char('@') {
            return Err(QueryError::ExpectedAt(self.position));
        }
        let name = self.parse_identifier()?;
        let id = capture_names
            .get(&name)
            .copied()
            .ok_or(QueryError::UnknownCapture(name))?;
        self.skip_whitespace();
        Ok(id)
    }

    /// Find a symbol by name in the grammar
    fn find_symbol(&self, name: &str) -> Result<Option<SymbolId>, QueryError> {
        // Check tokens
        for (id, token) in &self.grammar.tokens {
            if token.name == name {
                return Ok(Some(*id));
            }
        }

        // Check non-terminals
        for (id, rule_name) in &self.grammar.rule_names {
            if rule_name == name {
                return Ok(Some(*id));
            }
        }

        Err(QueryError::UnknownNodeType(name.to_string()))
    }

    // Parsing utilities
    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() || ch == ';' {
                self.advance();
                // Skip comments
                if ch == ';' {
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

    fn rest(&self) -> &'a str {
        // `advance` moves by whole characters, so this is always a boundary.
        self.input.get(self.position..).unwrap_or_default()
    }

    fn peek_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_ahead(&self, n: usize) -> Option<char> {
        self.rest().chars().nth(n)
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.position += ch.len_utf8();
        Some(ch)
    }

    fn consume_char(&mut self, expected: char) -> bool {
        if self.peek_char() == Some(expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn is_at_end(&self) -> bool {
        self.position >= self.input.len()
    }

    fn parse_identifier(&mut self) -> Result<String, QueryError> {
        let start = self.position;

        // First character must be letter or underscore
        match self.peek_char() {
            Some(ch) if ch.is_alphabetic() || ch == '_' => self.advance(),
            _ => return Err(QueryError::ExpectedIdentifier(self.position)),
        };

        // Rest can be alphanumeric, underscore, or hyphen
        while let Some(ch) = self.peek_char() {
            if ch.is_alphanumeric() || ch == '_' || ch == '-' {
                self.advance();
            } else {
                break;
            }
        }

        Ok(self.input[start..self.position].to_string())
    }

    fn parse_string(&mut self) -> Result<String, QueryError> {
        if !self.consume_char('"') {
            return Err(QueryError::ExpectedString(self.position));
        }

        let mut result = String::new();
        let mut escaped = false;

        while let Some(ch) = self.advance() {
            if escaped {
                match ch {
                    'n' => result.push('\n'),
                    't' => result.push('\t'),
                    'r' => result.push('\r'),
                    '\\' => result.push('\\'),
                    '"' => result.push('"'),
                    _ => {
                        result.push('\\');
                        result.push(ch);
                    }
                }
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return Ok(result);
            } else {
                result.push(ch);
            }
        }

        Err(QueryError::UnterminatedString(self.position))
    }
}

/// Query execution engine for GLR-forest [`Subtree`]s.
///
/// This cursor bounds search by maximum depth. It is a different type from
/// the same-named `query::cursor::QueryCursor`, which bounds recursive-tree
/// matching by byte range and root-only flags. For document-backed matching
/// prefer the `matcher_v2` path (see #861).
pub struct QueryCursor {
    /// Maximum depth to search
    max_depth: Option<usize>,
}

impl Default for QueryCursor {
    fn default() -> Self {
        Self::new()
    }
}

impl QueryCursor {
    pub fn new() -> Self {
        Self { max_depth: None }
    }

    /// Set maximum depth for pattern matching
    pub fn set_max_depth(&mut self, depth: usize) {
        self.max_depth = Some(depth);
    }

    /// Execute a query on a subtree.
    ///
    /// Without the source, a pattern that has a predicate matches nothing.
    /// Use [`Self::matches_with_source`] for those.
    pub fn matches<'a>(
        &self,
        query: &'a Query,
        root: &'a Subtree,
    ) -> impl Iterator<Item = QueryMatch> + 'a {
        self.query_matches(query, root, None)
    }

    /// Execute a query on a subtree of `source`, comparing captured text in
    /// predicates.
    ///
    /// Each node is tried once per pattern. A predicate checks the first
    /// structural match there, so a failure does not try other children.
    pub fn matches_with_source<'a>(
        &self,
        query: &'a Query,
        root: &'a Subtree,
        source: &'a str,
    ) -> impl Iterator<Item = QueryMatch> + 'a {
        self.query_matches(query, root, Some(source))
    }

    fn query_matches<'a>(
        &self,
        query: &'a Query,
        root: &'a Subtree,
        source: Option<&'a str>,
    ) -> QueryMatches<'a> {
        QueryMatches {
            query,
            root,
            source,
            pattern_index: 0,
            node_stack: vec![(root, 0)],
            max_depth: self.max_depth,
            captures: Vec::new(),
            regexes: HashMap::new(),
        }
    }
}

/// Iterator over query matches
struct QueryMatches<'a> {
    query: &'a Query,
    root: &'a Subtree,
    source: Option<&'a str>,
    pattern_index: usize,
    node_stack: Vec<(&'a Subtree, usize)>,
    max_depth: Option<usize>,
    /// The nodes captured so far. A match copies them once it is complete.
    captures: Vec<(u32, &'a Subtree)>,
    /// Compiled `#match?` patterns. One that is not valid has no regex.
    regexes: HashMap<&'a str, Option<regex::Regex>>,
}

/// Pairs of pattern and node child from which matching has failed.
///
/// Some patterns can fail from one child and still match from a later one,
/// so no single limit covers them. A pair costs one bit in a dense search,
/// and a lone failure costs one page wherever its child is.
#[derive(Default)]
pub(crate) struct FailedCursors {
    /// Each pattern's pages, sorted by page number.
    rows: Vec<Vec<CursorPage>>,
}

/// Bits for 256 consecutive children.
struct CursorPage {
    number: usize,
    bits: [u64; 4],
}

impl FailedCursors {
    pub(crate) fn contains(&self, pattern: usize, cursor: usize) -> bool {
        let Some(row) = self.rows.get(pattern) else {
            return false;
        };
        row.binary_search_by_key(&(cursor / 256), |page| page.number)
            .ok()
            .and_then(|found| row.get(found)?.bits.get(cursor % 256 / 64))
            .is_some_and(|word| word >> (cursor % 64) & 1 == 1)
    }

    pub(crate) fn insert(&mut self, pattern: usize, cursor: usize) {
        if self.rows.len() <= pattern {
            self.rows.resize_with(pattern + 1, Vec::new);
        }
        let Some(row) = self.rows.get_mut(pattern) else {
            return;
        };
        let number = cursor / 256;
        let at = row
            .binary_search_by_key(&number, |page| page.number)
            .unwrap_or_else(|at| {
                row.insert(
                    at,
                    CursorPage {
                        number,
                        bits: [0; 4],
                    },
                );
                at
            });
        if let Some(word) = row
            .get_mut(at)
            .and_then(|page| page.bits.get_mut(cursor % 256 / 64))
        {
            *word |= 1 << (cursor % 64);
        }
    }
}

/// One pattern child whose later siblings are still being matched.
struct SequenceFrame<'p> {
    pattern: &'p PatternChild,
    pattern_idx: usize,
    /// First node child this pattern may use.
    node_idx: usize,
    /// First node child not yet tried.
    cursor: usize,
    /// Matching this node child or a later one first has already failed.
    /// A run must start at `node_idx` and does not use this.
    limit: usize,
    /// Set once the choice that a quantifier offers only once was used.
    last_choice_taken: bool,
    /// Capture count when the frame opened.
    captured: usize,
}

impl<'a> Iterator for QueryMatches<'a> {
    type Item = QueryMatch;

    fn next(&mut self) -> Option<Self::Item> {
        while self.pattern_index < self.query.patterns.len() {
            let pattern = &self.query.patterns[self.pattern_index];

            // Try to match pattern at current position
            if let Some(result) = self.find_next_match(pattern) {
                return Some(result);
            }

            // Move to next pattern
            self.pattern_index += 1;
            self.node_stack = vec![(self.root, 0)];
        }

        None
    }
}

impl<'a> QueryMatches<'a> {
    fn find_next_match(&mut self, pattern: &Pattern) -> Option<QueryMatch> {
        while let Some((node, depth)) = self.node_stack.pop() {
            // Check depth limit
            if let Some(max) = self.max_depth
                && depth > max
            {
                continue;
            }

            // Clear captures for new match attempt
            self.captures.clear();

            // Try to match pattern at this node
            if self.match_pattern_node(&pattern.root, node, depth) {
                // Check predicates
                if self.check_predicates(pattern) {
                    // Found a match!
                    let result = QueryMatch {
                        pattern_index: self.pattern_index,
                        captures: self
                            .captures
                            .iter()
                            .map(|&(index, subtree)| QueryCapture {
                                index,
                                subtree: subtree.clone(),
                            })
                            .collect(),
                    };

                    // Continue searching from children
                    self.add_children_to_stack(node, depth + 1);

                    return Some(result);
                }
            }

            // Add children to continue depth-first search
            self.add_children_to_stack(node, depth + 1);
        }

        None
    }

    /// Match one node. A failed attempt leaves `captures` as it found them.
    fn match_pattern_node(
        &mut self,
        pattern: &PatternNode,
        node: &'a Subtree,
        _depth: usize,
    ) -> bool {
        let captured = self.captures.len();

        // Check symbol match
        if let Some(expected_symbol) = pattern.symbol
            && node.symbol != expected_symbol
        {
            return false;
        }

        // Capture if needed
        if let Some(ref capture_name) = pattern.capture
            && let Some(&capture_id) = self.query.capture_names.get(capture_name)
        {
            self.captures.push((capture_id, node));
        }

        // Match children
        if !self.match_children(&pattern.children, &node.children) {
            self.captures.truncate(captured);
            return false;
        }

        true
    }

    fn match_children(
        &mut self,
        pattern_children: &[PatternChild],
        node_children: &'a [Subtree],
    ) -> bool {
        // If no pattern children, match any node
        if pattern_children.is_empty() {
            return true;
        }

        // Try to match pattern children as a subsequence of node children
        // This allows Tree-sitter queries like (parent (child)) to match
        // even if parent has other children besides child.
        //
        // Every open frame waits for the pattern after it, so a long row of
        // siblings takes heap space rather than call stack.
        //
        // Captures do not influence the structural search, so a suffix that
        // failed once fails again. Remembering it keeps several optional or
        // repeated children from trying every combination.
        //
        // Only a `+` must start exactly at its cursor. Once none remains, a
        // later cursor has fewer choices, so one limit per pattern records
        // every failure. Up to the last `+` each pair is recorded on its own.
        let mut failed = FailedCursors::default();
        let mut exhausted_from = vec![usize::MAX; pattern_children.len()];
        let monotonic_from = pattern_children
            .iter()
            .rposition(|pattern| pattern.quantifier == Quantifier::OneOrMore)
            .map_or(0, |last| last + 1);
        let mut open: Vec<SequenceFrame<'_>> = Vec::new();
        let mut next = Some((0, 0));
        loop {
            if let Some((pattern_idx, node_idx)) = next {
                // All pattern children matched
                let Some(pattern) = pattern_children.get(pattern_idx) else {
                    return true;
                };
                let limit = exhausted_from
                    .get(pattern_idx)
                    .copied()
                    .unwrap_or(usize::MAX);
                let has_failed = if pattern_idx < monotonic_from {
                    failed.contains(pattern_idx, node_idx)
                } else {
                    node_idx >= limit
                };
                if !has_failed {
                    open.push(SequenceFrame {
                        pattern,
                        pattern_idx,
                        node_idx,
                        cursor: node_idx,
                        limit,
                        last_choice_taken: false,
                        captured: self.captures.len(),
                    });
                }
            }
            let Some(frame) = open.last_mut() else {
                return false;
            };
            next = self
                .next_choice(frame, node_children)
                .map(|node_idx| (frame.pattern_idx + 1, node_idx));
            if next.is_none() {
                // Leave the captures as they were before this suffix.
                self.captures.truncate(frame.captured);
                if frame.pattern_idx < monotonic_from {
                    // A run that starts inside this one ends where it does,
                    // so every later start has failed with it.
                    let last = match frame.pattern.quantifier {
                        Quantifier::One | Quantifier::ZeroOrOne => frame.node_idx,
                        Quantifier::ZeroOrMore | Quantifier::OneOrMore => frame.cursor,
                    };
                    for start in frame.node_idx..=last {
                        failed.insert(frame.pattern_idx, start);
                    }
                }
                if let Some(limit) = exhausted_from.get_mut(frame.pattern_idx) {
                    *limit = frame.node_idx.min(*limit);
                }
                open.pop();
            }
        }
    }

    /// Match the frame's pattern in the next way it allows. Returns where
    /// the following pattern continues, or `None` when no choice is left.
    fn next_choice(
        &mut self,
        frame: &mut SequenceFrame<'_>,
        node_children: &'a [Subtree],
    ) -> Option<usize> {
        let pattern = &frame.pattern.node;
        match frame.pattern.quantifier {
            Quantifier::One => {
                // Commit to the first matching child
                if frame.last_choice_taken {
                    return None;
                }
                frame.last_choice_taken = true;
                // Only the first match of an earlier attempt was tried, so
                // its limit says nothing about a start at or after it.
                let end = if frame.node_idx < frame.limit {
                    frame.limit
                } else {
                    node_children.len()
                };
                self.next_matching_child(pattern, node_children, frame.node_idx..end)
            }
            Quantifier::ZeroOrOne => {
                // Try matching, but also try skipping this pattern
                self.captures.truncate(frame.captured);
                if frame.last_choice_taken {
                    return None;
                }
                if let Some(end) =
                    self.next_matching_child(pattern, node_children, frame.cursor..frame.limit)
                {
                    frame.cursor = end;
                    return Some(end);
                }
                frame.last_choice_taken = true;
                Some(frame.node_idx)
            }
            Quantifier::ZeroOrMore if !frame.last_choice_taken => {
                // Try zero matches first
                frame.last_choice_taken = true;
                Some(frame.node_idx)
            }
            // Extend the run that starts at `node_idx` by one child
            Quantifier::ZeroOrMore | Quantifier::OneOrMore => {
                let child = node_children.get(frame.cursor)?;
                self.match_pattern_node(pattern, child, 0).then(|| {
                    frame.cursor += 1;
                    frame.cursor
                })
            }
        }
    }

    /// Index after the first child in `range` that matches `pattern`.
    fn next_matching_child(
        &mut self,
        pattern: &PatternNode,
        node_children: &'a [Subtree],
        range: Range<usize>,
    ) -> Option<usize> {
        let children = node_children.iter().enumerate();
        for (index, child) in children.take(range.end).skip(range.start) {
            if self.match_pattern_node(pattern, child, 0) {
                return Some(index + 1);
            }
        }
        None
    }

    /// Whether every predicate the pattern names holds. An index with no
    /// predicate behind it is a malformed query, and never holds.
    fn check_predicates(&mut self, pattern: &Pattern) -> bool {
        let query = self.query;
        pattern.predicate_indices.iter().all(|&index| {
            let predicate = query.predicates.get(index);
            predicate.is_some_and(|predicate| self.check_predicate(predicate))
        })
    }

    fn check_predicate(&mut self, predicate: &'a Predicate) -> bool {
        match predicate {
            Predicate::Equal(capture_ids) => self.all_equal(capture_ids) == Some(true),
            Predicate::NotEqual(capture_ids) => self.all_differ(capture_ids) == Some(true),
            Predicate::Match(capture_id, pattern) => {
                self.all_match(*capture_id, pattern, true) == Some(true)
            }
            Predicate::NotMatch(capture_id, pattern) => {
                self.all_match(*capture_id, pattern, false) == Some(true)
            }
            Predicate::AnyOf(capture_id, values) => self
                .capture_texts(*capture_id)
                .is_some_and(|texts| texts.iter().all(|text| values.iter().any(|v| v == text))),
        }
    }

    /// Whether every occurrence of every capture has the same text, or `None`
    /// when any text is unavailable. The parser refuses a comparison with fewer than two operands,
    /// and a hand-built one has no answer either.
    fn all_equal(&self, capture_ids: &[u32]) -> Option<bool> {
        if capture_ids.len() < 2 {
            return None;
        }
        let texts: Vec<_> = capture_ids
            .iter()
            .map(|&id| self.capture_texts(id))
            .collect::<Option<_>>()?;
        let mut texts = texts.iter().flatten();
        let first = texts.next()?;
        Some(texts.all(|text| text == first))
    }

    /// Whether no text of one capture is also a text of another one, or `None`
    /// under the same conditions as [`Self::all_equal`].
    fn all_differ(&self, capture_ids: &[u32]) -> Option<bool> {
        if capture_ids.len() < 2 {
            return None;
        }
        let mut seen = HashSet::new();
        let mut differ = true;
        for &id in capture_ids {
            let texts: HashSet<_> = self.capture_texts(id)?.into_iter().collect();
            differ &= texts.is_disjoint(&seen);
            seen.extend(texts);
        }
        Some(differ)
    }

    /// Whether every occurrence gives the `expected` answer to the pattern,
    /// or `None` when any text is unavailable. The parser refuses an invalid pattern. A hand-built one
    /// is unavailable too.
    fn all_match(&mut self, capture_id: u32, pattern: &'a str, expected: bool) -> Option<bool> {
        let texts = self.capture_texts(capture_id)?;
        let regex = self
            .regexes
            .entry(pattern)
            .or_insert_with(|| regex::Regex::new(pattern).ok())
            .as_ref()?;
        Some(texts.iter().all(|text| regex.is_match(text) == expected))
    }

    /// Text of every node captured under `capture_id`, or `None` when nothing
    /// was captured or any of it is unavailable.
    fn capture_texts(&self, capture_id: u32) -> Option<Vec<&'a str>> {
        let source = self.source?;
        let texts: Vec<_> = self
            .captures
            .iter()
            .filter(|(index, _)| *index == capture_id)
            .map(|(_, subtree)| source.get(subtree.start_byte..subtree.end_byte))
            .collect::<Option<_>>()?;
        (!texts.is_empty()).then_some(texts)
    }

    fn add_children_to_stack(&mut self, node: &'a Subtree, depth: usize) {
        // Add children in reverse order for depth-first traversal
        for child in node.children.iter().rev() {
            self.node_stack.push((child, depth));
        }
    }
}

/// Query parsing and execution errors
#[derive(Debug, Clone)]
pub enum QueryError {
    EmptyQuery,
    ExpectedOpenParen(usize),
    ExpectedCloseParen(usize),
    ExpectedCloseBracket(usize),
    ExpectedColon(usize),
    ExpectedHash(usize),
    ExpectedQuestionMark(usize),
    ExpectedAt(usize),
    ExpectedIdentifier(usize),
    ExpectedString(usize),
    UnterminatedString(usize),
    UnknownNodeType(String),
    UnknownCapture(String),
    UnknownPredicate(String),
    InvalidPredicate(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::EmptyQuery => write!(f, "Query cannot be empty"),
            QueryError::ExpectedOpenParen(pos) => write!(f, "Expected '(' at position {}", pos),
            QueryError::ExpectedCloseParen(pos) => write!(f, "Expected ')' at position {}", pos),
            QueryError::ExpectedCloseBracket(pos) => write!(f, "Expected ']' at position {}", pos),
            QueryError::ExpectedColon(pos) => write!(f, "Expected ':' at position {}", pos),
            QueryError::ExpectedHash(pos) => write!(f, "Expected '#' at position {}", pos),
            QueryError::ExpectedQuestionMark(pos) => write!(f, "Expected '?' at position {}", pos),
            QueryError::ExpectedAt(pos) => write!(f, "Expected '@' at position {}", pos),
            QueryError::ExpectedIdentifier(pos) => {
                write!(f, "Expected identifier at position {}", pos)
            }
            QueryError::ExpectedString(pos) => write!(f, "Expected string at position {}", pos),
            QueryError::UnterminatedString(pos) => {
                write!(f, "Unterminated string at position {}", pos)
            }
            QueryError::UnknownNodeType(name) => write!(f, "Unknown node type: {}", name),
            QueryError::UnknownCapture(name) => write!(f, "Unknown capture: @{}", name),
            QueryError::UnknownPredicate(name) => write!(f, "Unknown predicate: #{}?", name),
            QueryError::InvalidPredicate(msg) => write!(f, "Invalid predicate: {}", msg),
        }
    }
}

impl std::error::Error for QueryError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_query_parser_simple() {
        let mut grammar = Grammar::new("test".to_string());

        // Add some test symbols
        let expr_id = SymbolId(0);
        grammar.rule_names.insert(expr_id, "expression".to_string());

        let add_id = SymbolId(1);
        grammar.tokens.insert(
            add_id,
            adze_ir::Token {
                name: "plus".to_string(),
                pattern: adze_ir::TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );

        // Parse a simple query
        let parser = QueryParser::new(&grammar, "(expression (plus))");
        let query = parser.parse().unwrap();

        assert_eq!(query.patterns.len(), 1);
        assert_eq!(query.capture_names.len(), 0);
    }

    #[test]
    fn test_query_parser_with_captures() {
        let mut grammar = Grammar::new("test".to_string());

        let expr_id = SymbolId(0);
        grammar.rule_names.insert(expr_id, "expression".to_string());

        // Parse query with captures
        let parser = QueryParser::new(&grammar, "(expression) @expr");
        let query = parser.parse().unwrap();

        assert_eq!(query.patterns.len(), 1);
        assert_eq!(query.capture_names.len(), 1);
        assert_eq!(query.capture_names.get("expr"), Some(&0));
    }

    #[test]
    fn test_query_parser_with_quantifiers() {
        let mut grammar = Grammar::new("test".to_string());

        let list_id = SymbolId(0);
        grammar.rule_names.insert(list_id, "list".to_string());

        let item_id = SymbolId(1);
        grammar.rule_names.insert(item_id, "item".to_string());

        // Parse query with quantifiers
        let parser = QueryParser::new(&grammar, "(list (item)*)");
        let query = parser.parse().unwrap();

        assert_eq!(query.patterns.len(), 1);
        let pattern = &query.patterns[0];
        assert_eq!(pattern.root.children.len(), 1);
        assert_eq!(pattern.root.children[0].quantifier, Quantifier::ZeroOrMore);
    }

    /// `pair(word, word)` over `source`, whose words are separated by a space.
    fn word_pair(source: &str) -> (Grammar, Subtree) {
        let mut grammar = Grammar::new("words".to_string());
        grammar.rule_names.insert(SymbolId(1), "pair".to_string());
        grammar.rule_names.insert(SymbolId(2), "word".to_string());
        let node = |symbol, start_byte, end_byte, children| Subtree {
            symbol: SymbolId(symbol),
            children,
            start_byte,
            end_byte,
        };
        let space = source.find(' ').unwrap();
        let words = vec![
            node(2, 0, space, vec![]),
            node(2, space + 1, source.len(), vec![]),
        ];
        (grammar, node(1, 0, source.len(), words))
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "each regex takes minutes to compile under Miri, and query code has no unsafe"
    )]
    fn abandoned_branches_leave_no_captures() {
        let mut grammar = Grammar::new("groups".to_string());
        for (id, name) in [(1, "pair"), (2, "grp"), (3, "word"), (4, "sep")] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        let node = |symbol, start_byte, end_byte, children| Subtree {
            symbol: SymbolId(symbol),
            children,
            start_byte,
            end_byte,
        };
        let source = "one two;";
        // The first group has no separator, so only the second one matches.
        let root = node(
            1,
            0,
            8,
            vec![
                node(2, 0, 3, vec![node(3, 0, 3, vec![])]),
                node(2, 4, 8, vec![node(3, 4, 7, vec![]), node(4, 7, 8, vec![])]),
            ],
        );
        for text in [
            "(pair (grp (word) @a (sep))) (#match? @a \"t.*\")",
            "(pair (grp (word) @a (sep)))",
            "(pair (grp (word) @a (sep))?) (#match? @a \"t.*\")",
            "(pair (grp (word) @a? (sep))) (#match? @a \"t.*\")",
        ] {
            let query = QueryParser::new(&grammar, text).parse().unwrap();
            let found: Vec<Vec<_>> = QueryCursor::new()
                .matches_with_source(&query, &root, source)
                .map(|found| {
                    let nodes = found.captures.iter().map(|capture| &capture.subtree);
                    nodes.map(|n| &source[n.start_byte..n.end_byte]).collect()
                })
                .collect();
            assert_eq!(found, [["two"]], "{text}");
        }
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "each regex takes minutes to compile under Miri, and query code has no unsafe"
    )]
    fn predicates_compare_captured_source_text() {
        let holds = |predicate: &str, source: &str| {
            let (grammar, root) = word_pair(source);
            let text = format!("(pair (word) @a (word) @b) ({predicate})");
            let query = QueryParser::new(&grammar, &text).parse().unwrap();
            QueryCursor::new()
                .matches_with_source(&query, &root, source)
                .count()
                == 1
        };

        // Both words have the same symbol, so only the text can differ.
        for (predicate, source, expected) in [
            ("#eq? @a @b", "one one", true),
            ("#eq? @a @b", "one two", false),
            ("#not-eq? @a @b", "one two", true),
            ("#not-eq? @a @b", "one one", false),
            ("#match? @b \"t.*\"", "one two", true),
            ("#match? @b \"t.*\"", "one one", false),
            ("#not-match? @b \"t.*\"", "one one", true),
            ("#not-match? @b \"t.*\"", "one two", false),
            // A regex can match anywhere in the text.
            ("#match? @b \"tw|two\"", "one two", true),
            ("#match? @b \"w\"", "one two", true),
            ("#match? @b \"^w\"", "one two", false),
            ("#not-match? @b \"w\"", "one two", false),
            // Predicate text can hold any characters, also before another one.
            ("#any-of? @b \"你好界\"", "one 你好界", true),
            (
                "#any-of? @b \"你好界\") (#match? @a \"o.*\"",
                "one 你好界",
                true,
            ),
            ("#any-of? @b \"one\" \"two\"", "é two", true),
            ("#any-of? @b \"one\" \"two\"", "two é", false),
        ] {
            assert_eq!(
                holds(predicate, source),
                expected,
                "{predicate} on {source}"
            );
        }
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "each regex takes minutes to compile under Miri, and query code has no unsafe"
    )]
    fn repeated_capture_must_satisfy_a_predicate_every_time() {
        let count_for = |predicate: &str, source: &str| {
            let (grammar, root) = word_pair(source);
            let text = format!("(pair (word) @w (word) @w) ({predicate})");
            let query = QueryParser::new(&grammar, &text).parse().unwrap();
            QueryCursor::new()
                .matches_with_source(&query, &root, source)
                .count()
        };
        let count = |source| count_for("#match? @w \"t.*\"", source);
        assert_eq!(count("two ten"), 1);
        assert_eq!(count("two one"), 0);
        assert_eq!(count("one two"), 0);
        // The negated forms must hold every time too, as in Tree-sitter.
        assert_eq!(count_for("#not-match? @w \"t.*\"", "one one"), 1);
        assert_eq!(count_for("#not-match? @w \"t.*\"", "one two"), 0);
        assert_eq!(count_for("#not-match? @w \"t.*\"", "two ten"), 0);
        // A capture never differs from itself.
        assert_eq!(count_for("#not-eq? @w @w", "one two"), 0);
        assert_eq!(count_for("#not-eq? @w @w", "one one"), 0);
    }

    #[test]
    fn predicates_without_source_text_fail_closed() {
        let (grammar, root) = word_pair("one two");
        for predicate in ["#eq? @a @a", "#not-eq? @a @b", "#not-match? @a \"x\""] {
            let text = format!("(pair (word) @a (word) @b) ({predicate})");
            let query = QueryParser::new(&grammar, &text).parse().unwrap();
            let cursor = QueryCursor::new();
            assert_eq!(cursor.matches(&query, &root).count(), 0, "{predicate}");
            // The captured ranges lie outside this source.
            let short = cursor.matches_with_source(&query, &root, "o");
            assert_eq!(short.count(), 0, "{predicate}");
        }
    }

    #[test]
    fn missing_predicates_fail_closed() {
        let source = "one two";
        let (grammar, root) = word_pair(source);
        for predicate in ["#eq? @a @a", "#not-eq? @a @b", "#not-match? @a \"x\""] {
            let text = format!("(pair (word) @a (word) @b) ({predicate})");
            let mut query = QueryParser::new(&grammar, &text).parse().unwrap();
            let cursor = QueryCursor::new();
            let count = |query: &Query| cursor.matches_with_source(query, &root, source).count();
            assert_eq!(count(&query), 1, "{predicate}");
            query.predicates.clear();
            assert_eq!(count(&query), 0, "{predicate}");
            assert_eq!(cursor.matches(&query, &root).count(), 0, "{predicate}");
        }
    }

    #[test]
    fn comparisons_with_one_operand_never_hold() {
        // `@w` is captured twice, with different texts.
        let source = "one two";
        let (grammar, root) = word_pair(source);
        let mut query = QueryParser::new(&grammar, "(pair (word) @w (word) @w)")
            .parse()
            .unwrap();
        query.patterns[0].predicate_indices = vec![0];
        let capture = query.capture_names["w"];
        for predicate in [
            Predicate::Equal(vec![capture]),
            Predicate::NotEqual(vec![capture]),
            Predicate::Equal(vec![]),
            Predicate::NotEqual(vec![]),
        ] {
            query.predicates = vec![predicate];
            let cursor = QueryCursor::new();
            let found = cursor.matches_with_source(&query, &root, source).count();
            assert_eq!(found, 0, "{:?}", query.predicates);
        }
        // A capture never differs from itself.
        query.predicates = vec![Predicate::NotEqual(vec![capture, capture])];
        let cursor = QueryCursor::new();
        assert_eq!(cursor.matches_with_source(&query, &root, source).count(), 0);
        // A negated pattern must hold for both occurrences.
        for (pattern, matches) in [("one", 0), ("two", 0), ("three", 1)] {
            query.predicates = vec![Predicate::NotMatch(capture, pattern.into())];
            let cursor = QueryCursor::new();
            let found = cursor.matches_with_source(&query, &root, source).count();
            assert_eq!(found, matches, "{pattern}");
        }
    }

    #[test]
    fn malformed_text_predicates_are_refused() {
        let (grammar, _) = word_pair("one two");
        let parse = |predicate: &str| {
            QueryParser::new(&grammar, &format!("(word) @a ({predicate})"))
                .parse()
                .unwrap_err()
        };
        assert!(matches!(
            parse("#not-match? @a \"(\""),
            QueryError::InvalidPredicate(_)
        ));
        assert!(matches!(
            parse("#any-of? @a"),
            QueryError::ExpectedString(_)
        ));
        assert!(matches!(
            parse("#not-eq? @a"),
            QueryError::InvalidPredicate(_)
        ));
    }

    #[test]
    fn test_pairs_are_independent_across_page_boundaries() {
        let mut failed = FailedCursors::default();
        assert!(!failed.contains(3, 64));
        for cursor in [600, 0, 63, 256, 64, 255] {
            failed.insert(3, cursor);
        }
        let found: Vec<_> = (0..700)
            .filter(|&cursor| failed.contains(3, cursor))
            .collect();
        assert_eq!(found, [0, 63, 64, 255, 256, 600]);
        assert!((0..700).all(|cursor| !failed.contains(2, cursor) && !failed.contains(4, cursor)));
    }
}
