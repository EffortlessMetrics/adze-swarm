//! Syntax highlighting of documents, with local names and nested languages.
//!
//! This reads the three query files that published Tree-sitter grammars have,
//! `highlights.scm`, `injections.scm` and `locals.scm`, and gives them the
//! meaning that the `tree-sitter-highlight` crate gives them.

use super::ast::{
    NodeTest, Pattern, PatternChild, PatternNode, Predicate, PredicateArg, Quantifier, Query,
};
use super::matcher_v2::{DocumentQueryCapture, DocumentQueryMatch, QueryMatcher, shown_children};
use super::predicate_eval::{SharedRegexes, compile_regexes};
use super::{DocumentQueryError, QuerySchemaError, compile_query_for_document};
use crate::document::{AdzeDocument, LanguageMetadata, NodeId};
use crate::errors::ParseError;
use adze_ir::SymbolId;
use std::collections::HashMap;
use std::ops::Range;

/// The `parse_document` function of a generated grammar.
pub type DocumentParser = fn(&str) -> Result<AdzeDocument, Vec<ParseError>>;

/// Most languages inside each other. An injection can contain itself, and this
/// ends it.
const DEPTH_LIMIT: usize = 64;

/// Why a [`HighlightLanguage`] could not be made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HighlightLanguageError {
    /// The parser did not give a document for an empty text. The queries are
    /// checked against the language of that document.
    #[error("the parser gives no document to check the queries with: {0:?}")]
    Parser(Vec<ParseError>),
    /// The highlight query has a mistake or doesn't fit the language.
    #[error("highlight query: {0}")]
    Highlights(#[source] DocumentQueryError),
    /// The injection query has a mistake or doesn't fit the language.
    #[error("injection query: {0}")]
    Injections(#[source] DocumentQueryError),
    /// The query for local names has a mistake or doesn't fit the language.
    #[error("locals query: {0}")]
    Locals(#[source] DocumentQueryError),
}

/// One step in writing out a highlighted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HighlightEvent<'a> {
    /// The next part of the text, as a byte range. These parts cover the whole
    /// text in order.
    Source(Range<usize>),
    /// A highlight with this name begins. It can lie inside another one.
    Start(&'a str),
    /// The highlight that began last ends.
    End,
}

/// A parser with its queries for highlighting.
///
/// This writes a settings file as HTML, with the sums in it colored too:
///
/// ```
/// use adze::query::{HighlightEvent, HighlightLanguage};
/// # use adze_example::{
/// #     fielded_precedence_typed_cst_contract::grammar as sum, ini_file::grammar as ini,
/// # };
///
/// let sum = HighlightLanguage::new(
///     "sum",
///     sum::parse_document,
///     r#"(Expr_Add operator: _ @operator)"#,
///     "",
///     "",
/// )?;
/// let ini = HighlightLanguage::new(
///     "ini",
///     ini::parse_document,
///     r#"(Pair key: _ @property)"#,
///     r#"((Pair value: _ @injection.content) (#set! injection.language "sum"))"#,
///     "",
/// )?;
///
/// let source = "size=1+2";
/// let document = ini::parse_document(source).map_err(|errors| format!("{errors:?}"))?;
/// let mut html = String::new();
/// for event in ini.highlight(&document, |name| (name == "sum").then_some(&sum))? {
///     match event {
///         HighlightEvent::Source(range) => {
///             let text = source[range].replace('&', "&amp;").replace('<', "&lt;");
///             html.push_str(&text);
///         }
///         HighlightEvent::Start(name) => html.push_str(&format!("<span class=\"{name}\">")),
///         HighlightEvent::End => html.push_str("</span>"),
///     }
/// }
/// assert_eq!(
///     html,
///     r#"<span class="property">size</span>=1<span class="operator">+</span>2"#
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct HighlightLanguage {
    name: String,
    parser: DocumentParser,
    highlights: LayerQuery,
    injections: LayerQuery,
    locals: LayerQuery,
    /// The highlight for each capture of `highlights`.
    names: HashMap<u32, String>,
}

/// A query with its [`waiting_captures`] and its compiled regexes.
#[derive(Debug, Clone)]
struct LayerQuery {
    query: Query,
    waiting: Vec<Vec<Waiting>>,
    regexes: SharedRegexes,
}

impl LayerQuery {
    /// The schema of the document has been checked, or the document comes from
    /// the parser that the query was compiled for.
    fn matches(
        &self,
        document: &AdzeDocument,
    ) -> Result<Vec<DocumentQueryMatch>, QuerySchemaError> {
        QueryMatcher::new(&self.query, document.source_text(), &[])
            .with_regexes(self.regexes.clone())
            .matches_verified(document, None, None, false)
    }

    fn waits(
        &self,
        document: &AdzeDocument,
        pattern: usize,
        capture: &DocumentQueryCapture,
    ) -> bool {
        let waiting = self.waiting.get(pattern).into_iter().flatten();
        let mut kinds = waiting
            .filter(|(index, _)| *index == capture.index)
            .map(|(_, kind)| *kind)
            .peekable();
        if kinds.peek().is_none() {
            return false;
        }
        let node = document.tree().node(capture.node_id);
        let shown = node.map(|node| node.identity().visible_id());
        kinds.any(|kind| {
            kind.is_none()
                || kind == shown
                || kind
                    .and_then(|kind| self.query.subtype_targets.get(&kind))
                    .zip(shown)
                    .is_some_and(|(kinds, shown)| kinds.contains(&shown))
        })
    }
}

impl HighlightLanguage {
    /// Combine a parser with the texts of `highlights.scm`, `injections.scm`
    /// and `locals.scm`. The last two can be empty.
    ///
    /// `name` is the language that an injection with `injection.self` or
    /// `injection.parent` asks for. Every capture of the highlight query gives
    /// a highlight with its own name, unless it starts with `_`. Use
    /// [`recognize`](Self::recognize) to choose the names.
    pub fn new(
        name: impl Into<String>,
        parser: DocumentParser,
        highlights: &str,
        injections: &str,
        locals: &str,
    ) -> Result<Self, HighlightLanguageError> {
        let document = parser("").map_err(HighlightLanguageError::Parser)?;
        let compile = |source| {
            compile_query_for_document(source, &document).map(|query| LayerQuery {
                waiting: waiting_captures(&query, document.language()),
                regexes: compile_regexes(&query),
                query,
            })
        };
        let highlights = compile(highlights).map_err(HighlightLanguageError::Highlights)?;
        let names = highlights
            .query
            .capture_names
            .iter()
            .filter(|(name, _)| !name.starts_with('_'))
            .map(|(name, &index)| (index, name.clone()))
            .collect();
        Ok(Self {
            name: name.into(),
            parser,
            highlights,
            injections: compile(injections).map_err(HighlightLanguageError::Injections)?,
            locals: compile(locals).map_err(HighlightLanguageError::Locals)?,
            names,
        })
    }

    /// Use only these names for highlights, such as those that a theme has.
    ///
    /// A capture gets the name that has the most parts in common with it. All
    /// parts of the name must be in the capture, so `function.builtin` stands
    /// for `@function.method.builtin`, but not for `@function.method`. A
    /// capture that no name fits gives no highlight.
    #[must_use]
    pub fn recognize<S: AsRef<str>>(mut self, names: &[S]) -> Self {
        self.names = self
            .highlights
            .query
            .capture_names
            .iter()
            .filter_map(|(capture, &index)| {
                let parts: Vec<&str> = capture.split('.').collect();
                let mut best: Option<(usize, &str)> = None;
                for name in names.iter().map(AsRef::as_ref) {
                    let fits = name.split('.').all(|part| parts.contains(&part));
                    let count = name.split('.').count();
                    if fits && best.is_none_or(|(most, _)| count > most) {
                        best = Some((count, name));
                    }
                }
                best.map(|(_, name)| (index, name.to_owned()))
            })
            .collect();
        self
    }

    /// The name given to [`new`](Self::new).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Highlight a document of this language.
    ///
    /// `languages` finds the language that an injection names, such as
    /// `javascript` for a script in HTML or the word behind the fence of a code
    /// block in Markdown. Text in a language that it does not know, or that its
    /// parser refuses, keeps the highlights of the language around it.
    ///
    /// Where several patterns match a node, the last one in the query wins. An
    /// inner node's highlight lies inside that of an outer node, and a nested
    /// language wins over the language around it.
    ///
    /// Returns an error if the document is not one of this language, or if a
    /// pattern has too many ways to match.
    pub fn highlight<'a>(
        &'a self,
        document: &AdzeDocument,
        languages: impl Fn(&str) -> Option<&'a HighlightLanguage>,
    ) -> Result<Vec<HighlightEvent<'a>>, QuerySchemaError> {
        let source = document.source_text();
        for LayerQuery { query, .. } in [&self.highlights, &self.injections, &self.locals] {
            QueryMatcher::new(query, source, &[]).verify_document_schema(document)?;
        }
        let mut run = Run {
            source,
            languages: &languages,
            layers: Vec::new(),
            events: Vec::new(),
            position: 0,
            last: None,
        };
        let whole = Ranges::new(std::iter::once(0..source.len()).collect());
        run.add_layers(self, Some(document), None, 0, whole)?;
        run.finish()
    }
}

/// The parts of the whole text that one language reads as if they were one text.
#[derive(Debug, Clone)]
struct Ranges {
    /// Each part, with where it starts in the joined text. The parts are in
    /// order, are not empty and do not touch each other's text.
    parts: Vec<(usize, Range<usize>)>,
}

impl Ranges {
    fn new(mut ranges: Vec<Range<usize>>) -> Self {
        ranges.sort_by_key(|range| range.start);
        let mut parts: Vec<(usize, Range<usize>)> = Vec::new();
        let mut length = 0;
        for mut range in ranges {
            if let Some((_, last)) = parts.last() {
                range.start = range.start.max(last.end);
            }
            if range.start < range.end {
                let start = length;
                length += range.len();
                parts.push((start, range));
            }
        }
        Self { parts }
    }

    /// The joined text, or `None` if there is none.
    fn text(&self, source: &str) -> Option<String> {
        if self.parts.is_empty() {
            return None;
        }
        self.parts
            .iter()
            .map(|(_, range)| source.get(range.clone()))
            .collect()
    }

    /// Where a range of the joined text lies in the whole text. Between two
    /// parts, a start belongs to the later one and an end to the earlier one.
    fn locate(&self, range: Range<usize>) -> Range<usize> {
        let place = |offset: usize, count: usize| {
            self.parts
                .get(count.saturating_sub(1))
                .map_or(0, |(start, part)| {
                    (part.start + offset.saturating_sub(*start)).min(part.end)
                })
        };
        let first = self
            .parts
            .partition_point(|(start, _)| *start <= range.start);
        let last = self.parts.partition_point(|(start, _)| *start < range.end);
        let start = place(range.start, first);
        start..place(range.end, last).max(start)
    }

    /// The pieces of `range` that lie in these parts.
    fn overlap(&self, range: &Range<usize>, pieces: &mut Vec<Range<usize>>) {
        let first = self
            .parts
            .partition_point(|(_, part)| part.end <= range.start);
        pieces.extend(
            self.parts
                .iter()
                .skip(first)
                .map(|(_, part)| part.start.max(range.start)..part.end.min(range.end))
                .take_while(|piece| piece.start < piece.end),
        );
    }
}

/// What the match of a captured node is for.
#[derive(Debug)]
enum Use<'a> {
    Injection,
    /// The query for local names, with its pattern and where the node with
    /// `local.definition-value` ends.
    Local {
        role: LocalRole,
        inherits: bool,
        value_end: usize,
    },
    Highlight {
        name: Option<&'a str>,
        /// The pattern has `(#is-not? local)`.
        not_local: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalRole {
    Scope,
    Definition,
    Reference,
    Other,
}

#[derive(Debug)]
struct Captured<'a> {
    node: NodeId,
    range: Range<usize>,
    pattern: usize,
    /// The number of its match in this layer.
    of_match: usize,
    /// The pattern goes on behind this capture.
    waits: bool,
    used_for: Use<'a>,
}

impl Captured<'_> {
    /// Injections come first and highlights last, each in written order.
    fn place(&self) -> (u8, usize) {
        let first = match self.used_for {
            Use::Injection => 0,
            Use::Local { .. } => 1,
            Use::Highlight { .. } => 2,
        };
        (first, self.pattern)
    }
}

/// Put the captures in the order in which Tree-sitter hands them out.
///
/// That is the order of the text. Where several nodes start at one place, a
/// capture comes up when its whole pattern has been found. A pattern that goes
/// on inside the node, as in `(pair (key)) @property`, is found only after the
/// inner nodes, and then the order of the patterns decides.
fn in_order(mut captures: Vec<Captured<'_>>) -> Vec<Captured<'_>> {
    // Node ids go from the outer node to the inner one and from left to right.
    captures.sort_by_key(|capture| (capture.node, capture.place()));
    let mut ordered = Vec::with_capacity(captures.len());
    let mut waiting: Vec<Captured<'_>> = Vec::new();
    let mut captures = captures.into_iter().peekable();
    while let Some(capture) = captures.next() {
        let (node, start) = (capture.node, capture.range.start);
        // Most places have one capture, so the list is nearly always short.
        let at = waiting.partition_point(|other| other.place() <= capture.place());
        waiting.insert(at, capture);
        let next = captures.peek();
        if next.is_some_and(|next| next.node == node) {
            continue;
        }
        let ready = if next.is_some_and(|next| next.range.start == start) {
            let blocked = waiting.iter().position(|capture| capture.waits);
            blocked.unwrap_or(waiting.len())
        } else {
            waiting.len()
        };
        ordered.extend(waiting.drain(..ready));
    }
    ordered
}

/// A capture, with the kind of its node if the pattern names one.
type Waiting = (u32, Option<SymbolId>);

/// For each pattern, the captures whose match is not certain yet when they come
/// up, because the rest of the pattern can still fail.
fn waiting_captures(query: &Query, language: &LanguageMetadata) -> Vec<Vec<Waiting>> {
    let patterns = query.patterns.iter();
    patterns
        .map(|pattern| {
            let certainty = Certainty {
                query,
                language,
                tested: tested_captures(pattern),
            };
            let mut waiting = Vec::new();
            certainty.visit(&pattern.root, true, &mut waiting);
            waiting
        })
        .collect()
}

/// The captures that a predicate reads.
fn tested_captures(pattern: &Pattern) -> Vec<u32> {
    let mut tested = Vec::new();
    for predicate in &pattern.predicates {
        match predicate {
            Predicate::Eq {
                capture1, capture2, ..
            }
            | Predicate::NotEq {
                capture1, capture2, ..
            } => tested.extend([*capture1].into_iter().chain(*capture2)),
            Predicate::Match { capture, .. }
            | Predicate::NotMatch { capture, .. }
            | Predicate::AnyOf { capture, .. } => tested.push(*capture),
            Predicate::Custom { args, .. } => tested.extend(args.iter().filter_map(|arg| {
                let PredicateArg::Capture(capture) = arg else {
                    return None;
                };
                Some(*capture)
            })),
            Predicate::Set { .. } | Predicate::Is { .. } | Predicate::IsNot { .. } => {}
        }
    }
    tested
}

/// Finds the parts of a pattern that always match where the parts before them
/// do, as far as the facts about the language show it.
struct Certainty<'a> {
    query: &'a Query,
    language: &'a LanguageMetadata,
    tested: Vec<u32>,
}

impl Certainty<'_> {
    /// Collect the captures of a node and below it that wait. `rest` tells
    /// whether what follows the node is certain.
    fn visit(&self, node: &PatternNode, rest: bool, waiting: &mut Vec<Waiting>) {
        let mut inside = true;
        // From the last child to the first, each with what follows it.
        for child in node.children.iter().rev() {
            if let Some(pattern) = child_pattern(child) {
                self.visit(pattern, rest && inside, waiting);
            }
            inside = inside && self.is_certain(node, child);
        }
        let mut branches = true;
        if let NodeTest::OneOf(patterns) = &node.test {
            for branch in patterns.iter().filter_map(child_pattern) {
                self.visit(branch, rest, waiting);
                branches = branches && self.children_are_certain(branch);
            }
        }
        if !(rest && inside && branches) {
            let kind = matches!(node.test, NodeTest::Kind).then_some(node.symbol);
            let captures = node.capture.iter().chain(&node.more_captures);
            waiting.extend(captures.map(|&capture| (capture, kind)));
        }
    }

    fn children_are_certain(&self, node: &PatternNode) -> bool {
        let mut children = node.children.iter();
        children.all(|child| self.is_certain(node, child))
    }

    /// Whether each node that `owner` matches has a child for this pattern.
    fn is_certain(&self, owner: &PatternNode, child: &PatternChild) -> bool {
        let (field, pattern) = match child {
            PatternChild::Anchor => return false,
            // The facts don't list tokens.
            PatternChild::Token(_) => return true,
            PatternChild::Node(node) => (None, node),
            PatternChild::Field { name, node } => (Some(name.as_str()), &**node),
        };
        let mut captures = pattern.capture.iter().chain(&pattern.more_captures);
        if captures.any(|capture| self.tested.contains(capture)) {
            return false;
        }
        if matches!(pattern.test, NodeTest::Token(_))
            || matches!(pattern.quantifier, Quantifier::Optional | Quantifier::Star)
        {
            return true;
        }
        if !matches!(owner.test, NodeTest::Kind) {
            return false;
        }
        let mut kinds = self
            .language
            .supertypes_with_fields_for(owner.symbol)
            .into_iter()
            .chain([owner.symbol])
            .flat_map(|kind| self.language.query_owner_fields(kind))
            .map(|(name, facts)| (Some(name), facts))
            .chain(
                self.language
                    .child_semantics(owner.symbol)
                    .map(|facts| (None, facts)),
            );
        kinds.any(|(name, facts)| {
            // A token that an alias shows as a node counts as no child in the
            // facts, so a child of such a kind can be there without exception.
            let aliased = || {
                facts
                    .target_kinds
                    .iter()
                    .any(|&kind| self.language.is_alias_kind(kind))
            };
            (field.is_none() || field == name)
                && (facts.required || aliased())
                && facts
                    .target_kinds
                    .iter()
                    .all(|&kind| self.fits(pattern, kind, 0))
        })
    }

    /// Whether the pattern matches every node that the grammar calls `kind`.
    fn fits(&self, pattern: &PatternNode, kind: SymbolId, depth: usize) -> bool {
        let matches = match &pattern.test {
            NodeTest::AnyNamed | NodeTest::Any => true,
            NodeTest::Kind => {
                pattern.symbol == kind
                    || self
                        .query
                        .subtype_targets
                        .get(&pattern.symbol)
                        .is_some_and(|kinds| kinds.contains(&kind))
            }
            NodeTest::OneOf(branches) => branches
                .iter()
                .filter_map(child_pattern)
                .any(|branch| self.fits(branch, kind, depth)),
            _ => false,
        };
        let subtypes = self.language.subtypes(kind);
        (matches && pattern.supertype.is_none() && self.children_are_certain(pattern))
            || (depth < DEPTH_LIMIT
                && !subtypes.is_empty()
                && subtypes
                    .iter()
                    .all(|&kind| self.fits(pattern, kind, depth + 1)))
    }
}

fn child_pattern(child: &PatternChild) -> Option<&PatternNode> {
    match child {
        PatternChild::Node(node) => Some(node),
        PatternChild::Field { node, .. } => Some(node),
        PatternChild::Token(_) | PatternChild::Anchor => None,
    }
}

/// A text to read in another language.
#[derive(Debug)]
struct Injection {
    language: String,
    ranges: Ranges,
}

#[derive(Debug)]
struct Definition<'s, 'a> {
    name: &'s str,
    value_end: usize,
    highlight: Option<&'a str>,
}

#[derive(Debug)]
struct Scope<'s, 'a> {
    inherits: bool,
    end: usize,
    definitions: Vec<Definition<'s, 'a>>,
}

/// One language and the parts of the text it reads.
struct Layer<'s, 'a> {
    language: &'a HighlightLanguage,
    depth: usize,
    /// The captures still to come, with the next one last.
    captures: Vec<Captured<'a>>,
    /// The injection of a match.
    injections: HashMap<usize, Injection>,
    /// Matches whose other captures no longer count.
    dropped: Vec<bool>,
    /// Where the open highlights end, with the one that began last at the end.
    ends: Vec<usize>,
    /// The scopes around the current position. The first is the whole text.
    scopes: Vec<Scope<'s, 'a>>,
}

impl<'a> Layer<'_, 'a> {
    fn peek(&mut self) -> Option<&Captured<'a>> {
        while let Some(capture) = self.captures.last() {
            if !self.dropped.get(capture.of_match).is_some_and(|&it| it) {
                break;
            }
            self.captures.pop();
        }
        self.captures.last()
    }

    /// The next capture, if it is of this node.
    fn next_of(&mut self, node: NodeId) -> Option<Captured<'a>> {
        if self.peek()?.node != node {
            return None;
        }
        self.captures.pop()
    }

    fn drop_match(&mut self, number: usize) {
        if let Some(dropped) = self.dropped.get_mut(number) {
            *dropped = true;
        }
    }

    /// Where the next highlight of this layer begins or ends. Ends come before
    /// starts, and inner languages before outer ones.
    fn next_step(&mut self) -> Option<(usize, bool, std::cmp::Reverse<usize>)> {
        let depth = std::cmp::Reverse(self.depth);
        let end = self.ends.last().copied();
        let start = self.peek().map(|capture| capture.range.start);
        match (start, end) {
            (Some(start), Some(end)) if start >= end => Some((end, false, depth)),
            (Some(start), _) => Some((start, true, depth)),
            (None, end) => end.map(|end| (end, false, depth)),
        }
    }

    /// The highlight of the definition that a name refers to.
    fn resolve(&self, name: &str, start: usize) -> Option<&'a str> {
        for scope in self.scopes.iter().rev() {
            let found = scope
                .definitions
                .iter()
                .rev()
                .find(|definition| definition.name == name && start >= definition.value_end);
            if let Some(definition) = found {
                return definition.highlight;
            }
            if !scope.inherits {
                break;
            }
        }
        None
    }
}

struct Run<'s, 'a, 'f> {
    source: &'s str,
    languages: &'f dyn Fn(&str) -> Option<&'a HighlightLanguage>,
    layers: Vec<Layer<'s, 'a>>,
    events: Vec<HighlightEvent<'a>>,
    /// The text up to here is in `events`.
    position: usize,
    /// The range and depth of the highlight that began last.
    last: Option<(Range<usize>, usize)>,
}

impl<'s, 'a> Run<'s, 'a, '_> {
    /// Add a layer for a language, and one for each injection that joins the
    /// text of several matches.
    fn add_layers(
        &mut self,
        language: &'a HighlightLanguage,
        document: Option<&AdzeDocument>,
        parent: Option<&str>,
        depth: usize,
        ranges: Ranges,
    ) -> Result<(), QuerySchemaError> {
        let parsed;
        let document = match document {
            Some(document) => document,
            None => {
                let Some(text) = ranges.text(self.source) else {
                    return Ok(());
                };
                let Ok(document) = (language.parser)(&text) else {
                    return Ok(());
                };
                parsed = document;
                &parsed
            }
        };
        let mut captures = Vec::new();
        let mut matches = 0;
        let (injections, joined) =
            language.find_injections(document, parent, &ranges, &mut captures, &mut matches)?;
        language.find_locals(document, &ranges, &mut captures, &mut matches)?;
        language.find_highlights(document, &ranges, &mut captures, &mut matches)?;
        let mut captures = in_order(captures);
        captures.reverse();
        self.layers.push(Layer {
            language,
            depth,
            captures,
            injections,
            dropped: vec![false; matches],
            ends: Vec::new(),
            scopes: vec![Scope {
                inherits: false,
                end: usize::MAX,
                definitions: Vec::new(),
            }],
        });
        for injection in joined {
            self.inject(language, injection, depth)?;
        }
        Ok(())
    }

    fn inject(
        &mut self,
        parent: &'a HighlightLanguage,
        injection: Injection,
        depth: usize,
    ) -> Result<(), QuerySchemaError> {
        if depth >= DEPTH_LIMIT {
            return Ok(());
        }
        match (self.languages)(&injection.language) {
            Some(language) => self.add_layers(
                language,
                None,
                Some(&parent.name),
                depth + 1,
                injection.ranges,
            ),
            None => Ok(()),
        }
    }

    fn write_to(&mut self, position: usize) {
        if self.position < position {
            self.events
                .push(HighlightEvent::Source(self.position..position));
            self.position = position;
        }
    }

    fn finish(mut self) -> Result<Vec<HighlightEvent<'a>>, QuerySchemaError> {
        loop {
            self.layers.retain_mut(|layer| layer.next_step().is_some());
            let next = self
                .layers
                .iter_mut()
                .enumerate()
                .filter_map(|(index, layer)| Some((layer.next_step()?, index)))
                .min();
            let Some(((position, is_start, _), index)) = next else {
                break;
            };
            if is_start {
                self.start(index)?;
            } else if let Some(layer) = self.layers.get_mut(index) {
                layer.ends.pop();
                self.write_to(position);
                self.events.push(HighlightEvent::End);
            }
        }
        self.write_to(self.source.len());
        Ok(self.events)
    }

    /// Handle the next capture of a layer, with the others of the same node.
    fn start(&mut self, index: usize) -> Result<(), QuerySchemaError> {
        let source = self.source;
        let Some(layer) = self.layers.get_mut(index) else {
            return Ok(());
        };
        let Some(mut capture) = layer.captures.pop() else {
            return Ok(());
        };
        let (node, range) = (capture.node, capture.range.clone());

        if matches!(capture.used_for, Use::Injection) {
            layer.drop_match(capture.of_match);
            let (language, depth) = (layer.language, layer.depth);
            return match layer.injections.remove(&capture.of_match) {
                Some(injection) => self.inject(language, injection, depth),
                None => Ok(()),
            };
        }

        while layer.scopes.len() > 1
            && layer
                .scopes
                .last()
                .is_some_and(|scope| range.start > scope.end)
        {
            layer.scopes.pop();
        }

        // What the query for local names says about this node.
        let mut reference = None;
        let mut defines = false;
        while let Use::Local {
            role,
            inherits,
            value_end,
        } = capture.used_for
        {
            let name = source.get(range.clone());
            match (role, name) {
                (LocalRole::Scope, _) => {
                    defines = false;
                    layer.scopes.push(Scope {
                        inherits,
                        end: range.end,
                        definitions: Vec::new(),
                    });
                }
                (LocalRole::Definition, Some(name)) => {
                    reference = None;
                    defines = true;
                    if let Some(scope) = layer.scopes.last_mut() {
                        scope.definitions.push(Definition {
                            name,
                            value_end,
                            highlight: None,
                        });
                    }
                }
                (LocalRole::Reference, Some(name)) if !defines => {
                    reference = layer.resolve(name, range.start).or(reference);
                }
                _ => {}
            }
            match layer.next_of(node) {
                Some(next) => capture = next,
                None => return Ok(()),
            }
        }

        // An inner language has already given this range a highlight.
        if self
            .last
            .as_ref()
            .is_some_and(|(last, depth)| *last == range && layer.depth < *depth)
        {
            return Ok(());
        }

        // The last pattern for this node wins.
        let is_local = defines || reference.is_some();
        while let Some(next) = layer.next_of(node) {
            if is_local
                && matches!(
                    next.used_for,
                    Use::Highlight {
                        not_local: true,
                        ..
                    }
                )
            {
                continue;
            }
            layer.drop_match(capture.of_match);
            capture = next;
        }
        let current = match capture.used_for {
            Use::Highlight { name, .. } => name,
            _ => None,
        };
        if defines
            && let Some(definition) = layer
                .scopes
                .last_mut()
                .and_then(|scope| scope.definitions.last_mut())
        {
            definition.highlight = current;
        }
        if let Some(name) = reference.or(current)
            && !range.is_empty()
        {
            layer.ends.push(range.end);
            let depth = layer.depth;
            self.write_to(range.start);
            self.events.push(HighlightEvent::Start(name));
            self.last = Some((range, depth));
        }
        Ok(())
    }
}

/// The value of a `#set!` in a pattern, or `Some(None)` if it has no value.
fn setting<'q>(query: &'q Query, pattern: usize, key: &str) -> Option<Option<&'q str>> {
    query
        .property_settings
        .iter()
        .find(|setting| setting.pattern_index == pattern && setting.key == key)
        .map(|setting| setting.value.as_deref())
}

impl HighlightLanguage {
    /// Find the texts in other languages. The second list has those that join
    /// all matches of a pattern.
    fn find_injections<'a>(
        &self,
        document: &AdzeDocument,
        parent: Option<&str>,
        ranges: &Ranges,
        captures: &mut Vec<Captured<'a>>,
        matches: &mut usize,
    ) -> Result<(HashMap<usize, Injection>, Vec<Injection>), QuerySchemaError> {
        let queries = &self.injections;
        let query = &queries.query;
        let content = query.capture_index("injection.content");
        let language = query.capture_index("injection.language");
        let mut single = HashMap::new();
        let mut joined: Vec<(Option<String>, Vec<Range<usize>>)> =
            vec![(None, Vec::new()); query.patterns.len()];
        for found in queries.matches(document)? {
            let pattern = found.pattern_index;
            let set = |key| setting(query, pattern, key);
            let last = |wanted: Option<u32>| {
                let wanted = wanted?;
                let mut nodes = found.captures.iter().rev();
                nodes
                    .find(|capture| capture.index == wanted)
                    .map(|capture| capture.node_id)
            };
            let name = last(language)
                .and_then(|node| document.source_slice(node_range(document, node)))
                .or_else(|| set("injection.language").flatten())
                .or_else(|| set("injection.self").map(|_| self.name.as_str()))
                .or_else(|| set("injection.parent").and(parent));
            let mut pieces = Vec::new();
            if let Some(node) = last(content) {
                let whole = set("injection.include-children").is_some();
                own_text(document, node, whole, ranges, &mut pieces);
            }
            if set("injection.combined").is_some() {
                if let Some((language, all)) = joined.get_mut(pattern) {
                    if let Some(name) = name {
                        *language = Some(name.to_owned());
                    }
                    all.append(&mut pieces);
                }
                continue;
            }
            let number = *matches;
            *matches += 1;
            captures.extend(found.captures.iter().map(|capture| Captured {
                node: capture.node_id,
                range: ranges.locate(node_range(document, capture.node_id)),
                pattern,
                of_match: number,
                waits: queries.waits(document, pattern, capture),
                used_for: Use::Injection,
            }));
            if let Some(name) = name {
                let injection = Injection {
                    language: name.to_owned(),
                    ranges: Ranges::new(pieces),
                };
                single.insert(number, injection);
            }
        }
        let joined = joined
            .into_iter()
            .filter_map(|(language, pieces)| {
                Some(Injection {
                    language: language?,
                    ranges: Ranges::new(pieces),
                })
            })
            .collect();
        Ok((single, joined))
    }

    fn find_locals<'a>(
        &self,
        document: &AdzeDocument,
        ranges: &Ranges,
        captures: &mut Vec<Captured<'a>>,
        matches: &mut usize,
    ) -> Result<(), QuerySchemaError> {
        let queries = &self.locals;
        let query = &queries.query;
        let scope = query.capture_index("local.scope");
        let definition = query.capture_index("local.definition");
        let reference = query.capture_index("local.reference");
        let value = query.capture_index("local.definition-value");
        for found in queries.matches(document)? {
            let locate = |node| ranges.locate(node_range(document, node));
            let inherits = setting(query, found.pattern_index, "local.scope-inherits")
                .is_none_or(|value| value.is_none_or(|value| value == "true"));
            let value_end = found
                .captures
                .iter()
                .rfind(|capture| Some(capture.index) == value)
                .map_or(0, |capture| locate(capture.node_id).end);
            captures.extend(found.captures.iter().map(|capture| {
                let index = Some(capture.index);
                let role = if index == scope {
                    LocalRole::Scope
                } else if index == definition {
                    LocalRole::Definition
                } else if index == reference {
                    LocalRole::Reference
                } else {
                    LocalRole::Other
                };
                Captured {
                    node: capture.node_id,
                    range: locate(capture.node_id),
                    pattern: found.pattern_index,
                    of_match: *matches,
                    waits: queries.waits(document, found.pattern_index, capture),
                    used_for: Use::Local {
                        role,
                        inherits,
                        value_end,
                    },
                }
            }));
            *matches += 1;
        }
        Ok(())
    }

    fn find_highlights<'a>(
        &'a self,
        document: &AdzeDocument,
        ranges: &Ranges,
        captures: &mut Vec<Captured<'a>>,
        matches: &mut usize,
    ) -> Result<(), QuerySchemaError> {
        let queries = &self.highlights;
        let query = &queries.query;
        for found in queries.matches(document)? {
            let not_local = query.property_predicates.iter().any(|asked| {
                asked.pattern_index == found.pattern_index
                    && asked.key == "local"
                    && !asked.is_positive
            });
            captures.extend(found.captures.iter().map(|capture| Captured {
                node: capture.node_id,
                range: ranges.locate(node_range(document, capture.node_id)),
                pattern: found.pattern_index,
                of_match: *matches,
                waits: queries.waits(document, found.pattern_index, capture),
                used_for: Use::Highlight {
                    name: self.names.get(&capture.index).map(String::as_str),
                    not_local,
                },
            }));
            *matches += 1;
        }
        Ok(())
    }
}

fn node_range(document: &AdzeDocument, node: NodeId) -> Range<usize> {
    document
        .tree()
        .node(node)
        .map_or(0..0, |node| node.byte_range())
}

/// Collect the text of a node, without that of its children unless `whole`.
fn own_text(
    document: &AdzeDocument,
    node: NodeId,
    whole: bool,
    ranges: &Ranges,
    pieces: &mut Vec<Range<usize>>,
) {
    let range = ranges.locate(node_range(document, node));
    let mut position = range.start;
    if !whole {
        for child in shown_children(document, node) {
            let child = ranges.locate(node_range(document, child));
            ranges.overlap(&(position..child.start), pieces);
            position = child.end;
        }
    }
    ranges.overlap(&(position..range.end), pieces);
}
