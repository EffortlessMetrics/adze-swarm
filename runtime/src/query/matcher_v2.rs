// Enhanced query pattern matching with predicate evaluation
use super::ast::*;
#[cfg(feature = "query")]
use super::engine_search::{self, Captures, Hits};
use super::predicate_eval::{PredicateContext, SharedRegexes};
#[cfg(feature = "query")]
use super::predicate_eval::{compile_regexes, known_regexes};
#[cfg(feature = "query")]
use super::schema_identity;
#[cfg(feature = "query")]
use super::schema_identity::QuerySchemaError;
#[cfg(feature = "query")]
use crate::document::{AdzeDocument, NodeId};
use crate::glr_query::FailedCursors;
use crate::parser_v4::ParseNode;
#[cfg(feature = "query")]
use adze_engine::view::Node;
use adze_glr_core::SymbolMetadata;
use adze_ir::SymbolId;
use regex::Regex;
use std::cell::Cell;
#[cfg(feature = "query")]
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

mod candidates;
use candidates::Candidates;

/// A match of a query pattern
#[derive(Debug, Clone)]
pub struct QueryMatch {
    /// Pattern index that matched
    pub pattern_index: usize,
    /// Captured nodes
    pub captures: Vec<QueryCapture>,
}

/// A captured node in a query match
#[derive(Debug, Clone)]
pub struct QueryCapture {
    /// Capture index
    pub index: u32,
    /// The captured node
    pub node: ParseNode,
}

/// A match of a query pattern against a document's flat records.
///
/// Only available with the `query` feature: this is the document-backed
/// matcher entry.
#[cfg(feature = "query")]
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DocumentQueryMatch {
    /// Pattern index that matched
    pub pattern_index: usize,
    /// Captured document-local node ids, in (capture ID, occurrence) order
    pub captures: Vec<DocumentQueryCapture>,
}

/// A captured document node in a query match.
///
/// Only available with the `query` feature, alongside
/// [`DocumentQueryMatch`].
#[cfg(feature = "query")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentQueryCapture {
    /// Capture index
    pub index: u32,
    /// The captured document-local node id
    pub node_id: NodeId,
}

#[cfg(feature = "query")]
impl Query {
    /// Match the selected tree using this document's source, after checking
    /// the schema the query was compiled against. Resolve captured node IDs
    /// on this same document. A valid pattern with no matches returns an
    /// empty vector, while an incompatible schema returns an error.
    ///
    /// For a subtree or byte range, use
    /// [`QueryMatcher::matches_document_with_options_checked`].
    pub fn matches_document(
        &self,
        document: &AdzeDocument,
    ) -> Result<Vec<DocumentQueryMatch>, QuerySchemaError> {
        QueryMatcher::new(self, document.source_text(), &[]).matches_document_checked(document)
    }
}

/// A node view for the single shared matching engine.
///
/// The engine traverses, captures, and backtracks through this interface;
/// [`ParsedView`] borrows a recursive tree and [`FlatView`] resolves
/// document-local flat records. Both visit preorder identically, so capture
/// order agrees across backends. All views are cheap to copy, so traversal
/// never moves out of a borrowed handle.
trait ViewNode<'s>: Clone + Copy {
    /// Grammar symbol id used for pattern-symbol comparison
    fn symbol(self) -> SymbolId;
    /// Byte range covered by this node
    fn byte_range(self) -> Range<usize>;
    /// Field name attached to the edge from this node's parent, if any
    fn field_name(self) -> Option<&'s str>;
    /// Number of direct children
    fn child_count(self) -> usize;
    /// Child node by child index
    fn child(self, index: usize) -> Option<Self>;
    /// Physical children, verified occurrences, or an incomplete projection.
    fn field_sequence(self, _pattern: &PatternNode) -> Result<Option<Vec<Self>>, ()> {
        Ok(None)
    }
    /// The [`Self::field_sequence`] for a pattern that may have no field. `None`
    /// means that the pattern can't match here.
    fn fields_for(self, pattern: &PatternNode) -> Option<Option<Vec<Self>>> {
        if requested_fields(pattern).is_empty() {
            return Some(None);
        }
        self.field_sequence(pattern).ok()
    }
    /// Whether the children of this node stand in its place among its siblings.
    fn is_hidden(self) -> bool;
    /// The same node under another field name.
    fn with_field(self, field: Option<&'s str>) -> Self;
    /// The kind that the tree shows: the alias, or else the grammar symbol.
    fn shown_symbol(self) -> SymbolId;
    /// Whether the shown kind is named, if that is known.
    fn shown_named(self) -> Option<bool>;
    /// Whether this is the anonymous token written `"text"`. A token can have
    /// that name whatever text it covers.
    fn is_token(self, text: &str) -> bool {
        self.token_texts().contains(&Some(text))
    }
    /// The texts that [`Self::is_token`] accepts: the name of an anonymous
    /// token and the text that it covers.
    fn token_texts(self) -> [Option<&'s str>; 2];
    /// Whether this node is extra (skipped while sequencing)
    fn is_extra(self) -> bool;
    /// Whether this is a token that Tree-sitter leaves out of the tree, for
    /// example the text of a pattern inside a rule. Such a token stays when it
    /// has a field, because no other node carries that field.
    fn is_hidden_token(self) -> bool;
    /// Whether Tree-sitter shows this node to wildcards. Skipped white space
    /// and text that the parser could not read are not shown.
    fn fits_wildcard(self) -> bool;
    /// Whether this is text that the parser could not read.
    fn is_error(self) -> bool;
    /// Whether the node stands for this supertype in its place: a name can be
    /// a type in one place and an expression in another. `None` if the view
    /// can't tell.
    fn stands_for(self, _supertype: SymbolId) -> Option<bool> {
        None
    }
    /// Whether the grammar declares this kind as a supertype, so that
    /// [`Self::stands_for`] can tell.
    fn is_supertype(self, _kind: SymbolId) -> bool {
        false
    }
    /// Source text covered by this node, if available and well-formed
    fn text(self) -> Option<&'s str>;
    /// Tells two nodes of one tree apart, also when they cover the same text.
    fn identity(self) -> usize;
}

/// A local sibling sequence for a single pattern. Traversal always uses the
/// physical children of the original node. Only checked field predicates can
/// ask a generated document to substitute its verified occurrence targets.
#[derive(Clone, Copy)]
struct Siblings<'a, V> {
    owner: V,
    sequence: Option<&'a [V]>,
}

impl<V: Copy> Siblings<'_, V> {
    fn child_count<'s>(self) -> usize
    where
        V: ViewNode<'s>,
    {
        self.sequence
            .map_or_else(|| self.owner.child_count(), <[V]>::len)
    }

    fn child<'s>(self, index: usize) -> Option<V>
    where
        V: ViewNode<'s>,
    {
        match self.sequence {
            Some(nodes) => nodes.get(index).copied(),
            None => self.owner.child(index),
        }
    }
}

/// One way to fill a place among the children: the field that the pattern names
/// there, and the kind that it accepts. `None` stands for no field or any kind.
type FieldChoice<'a> = (Option<&'a str>, Option<SymbolId>);

/// The places where a pattern names a field, each with its alternatives. A
/// field that must be absent counts too.
fn requested_fields(pattern: &PatternNode) -> Vec<Vec<FieldChoice<'_>>> {
    let absent = pattern.absent_fields.iter();
    let fields = pattern.fields.iter();
    let fields = fields.map(|(name, node)| (Some(name.as_str()), node));
    let children = pattern.children.iter().filter_map(|child| match child {
        PatternChild::Field { name, node } => Some((Some(name.as_str()), node.as_ref())),
        PatternChild::Node(node) => Some((None, node)),
        PatternChild::Token(_) | PatternChild::Anchor => None,
    });
    fields
        .chain(children)
        .map(|(outer, node)| {
            let choices = node.branches().into_iter().map(|branch| match branch {
                Branch::Node(field, node) => {
                    let kind = matches!(node.test, NodeTest::Kind).then_some(node.symbol);
                    (field.or(outer), kind)
                }
                Branch::Token(field) => (field.or(outer), None),
            });
            choices.collect::<Vec<_>>()
        })
        .filter(|choices| choices.iter().any(|(field, _)| field.is_some()))
        .chain(absent.map(|name| vec![(Some(name.as_str()), None)]))
        .collect()
}

/// Put the children of each hidden rule in its place, as Tree-sitter does. They
/// take over its field unless they are extras or have their own. `None` means that no sibling
/// is hidden.
fn without_hidden<'s, V: ViewNode<'s>>(siblings: Siblings<'_, V>) -> Option<Vec<V>> {
    let children = || (0..siblings.child_count()).rev();
    if !children()
        .filter_map(|index| siblings.child(index))
        .any(|child| child.is_hidden() || child.is_hidden_token())
    {
        return None;
    }
    // A repetition can nest one helper per element, so keep them on the heap.
    let mut pending: Vec<V> = children()
        .filter_map(|index| siblings.child(index))
        .collect();
    let mut shown = Vec::new();
    while let Some(child) = pending.pop() {
        if child.is_hidden_token() {
            continue;
        }
        if !child.is_hidden() {
            shown.push(child);
            continue;
        }
        pending.extend(
            (0..child.child_count())
                .rev()
                .filter_map(|index| child.child(index))
                .map(|inner| {
                    let outer = child.field_name().filter(|_| !inner.is_extra());
                    inner.with_field(inner.field_name().or(outer))
                }),
        );
    }
    Some(shown)
}

// A generated automaton may list tokens, rules and externals in declaration
// order, with gaps between public IDs. Preserve the dense fast path while
// resolving sparse and permuted metadata once per matcher.
enum SymbolLookup<'a> {
    Dense(&'a [SymbolMetadata]),
    ById(HashMap<SymbolId, &'a SymbolMetadata>),
}

impl<'a> SymbolLookup<'a> {
    fn new(rows: &'a [SymbolMetadata]) -> Self {
        if rows
            .iter()
            .enumerate()
            .all(|(index, row)| index == usize::from(row.symbol_id.0))
        {
            Self::Dense(rows)
        } else {
            Self::ById(rows.iter().map(|row| (row.symbol_id, row)).collect())
        }
    }

    fn get(&self, symbol: SymbolId) -> Option<&'a SymbolMetadata> {
        match self {
            Self::Dense(rows) => rows.get(usize::from(symbol.0)),
            Self::ById(rows) => rows.get(&symbol).copied(),
        }
    }
}

/// Recursive-tree backend (compatibility entry points).
#[derive(Clone, Copy)]
struct ParsedView<'s> {
    node: &'s ParseNode,
    field: Option<&'s str>,
    source: Option<&'s str>,
    symbol_metadata: &'s SymbolLookup<'s>,
}

impl<'s> ParsedView<'s> {
    fn visible(self) -> Option<&'s SymbolMetadata> {
        self.node
            .alias_symbol_id
            .and_then(|id| self.symbol_metadata.get(id))
            .or_else(|| self.symbol_metadata.get(self.node.symbol))
    }
}

impl<'s> ViewNode<'s> for ParsedView<'s> {
    fn symbol(self) -> SymbolId {
        self.node.symbol
    }

    fn byte_range(self) -> Range<usize> {
        self.node.start_byte..self.node.end_byte
    }

    fn field_name(self) -> Option<&'s str> {
        self.field
    }

    fn child_count(self) -> usize {
        self.node.children.len()
    }

    fn child(self, index: usize) -> Option<Self> {
        self.node.children.get(index).map(|node| ParsedView {
            node,
            field: node.field_name.as_deref(),
            ..self
        })
    }

    fn is_hidden(self) -> bool {
        self.visible()
            .is_some_and(|metadata| !metadata.is_visible && !metadata.is_terminal)
    }

    fn is_hidden_token(self) -> bool {
        self.field.is_none()
            && self.visible().is_some_and(|metadata| {
                !metadata.is_visible && metadata.is_terminal && !metadata.is_extra
            })
    }

    fn with_field(self, field: Option<&'s str>) -> Self {
        Self { field, ..self }
    }

    fn shown_symbol(self) -> SymbolId {
        self.visible()
            .map_or(self.node.symbol, |metadata| metadata.symbol_id)
    }

    fn shown_named(self) -> Option<bool> {
        self.source
            .map(|_| self.visible().is_none_or(|metadata| metadata.is_named))
    }

    fn token_texts(self) -> [Option<&'s str>; 2] {
        match self.visible() {
            Some(metadata) if !metadata.is_named && self.source.is_some() => {
                let name = Some(metadata.name.as_str());
                if self.node.alias_symbol_id == Some(metadata.symbol_id) {
                    [name, None]
                } else if metadata.is_terminal {
                    [name, self.text()]
                } else {
                    [None, None]
                }
            }
            _ => [None, None],
        }
    }

    fn is_extra(self) -> bool {
        self.visible().is_some_and(|metadata| metadata.is_extra)
    }

    fn fits_wildcard(self) -> bool {
        self.visible()
            .is_none_or(|metadata| metadata.is_visible || !metadata.is_extra)
    }

    fn is_error(self) -> bool {
        let name = self.visible().map(|metadata| metadata.name.as_str());
        name == Some("ERROR")
    }

    fn text(self) -> Option<&'s str> {
        let range = self.byte_range();
        self.source?.get(range)
    }

    fn identity(self) -> usize {
        std::ptr::from_ref(self.node).addr()
    }
}

/// Flat-record backend (document entry points, `query` feature only).
#[cfg(feature = "query")]
#[derive(Clone, Copy)]
struct FlatView<'s> {
    document: &'s AdzeDocument,
    checked: bool,
    field: Option<&'s str>,
    id: NodeId,
}

#[cfg(feature = "query")]
impl<'s> FlatView<'s> {
    fn record(self) -> Option<&'s crate::document::NodeRecord> {
        self.document.syntax().node_record(self.id)
    }

    fn visible(self) -> Option<&'s crate::document::NodeKind> {
        let record = self.record()?;
        self.document
            .language()
            .display_kind(record.grammar_id(), record.alias_symbol_id())
    }
}

#[cfg(feature = "query")]
impl<'s> ViewNode<'s> for FlatView<'s> {
    fn symbol(self) -> SymbolId {
        // Traversal only visits validated ids; the fallback never matches a
        // real pattern symbol in a well-formed tree.
        self.record()
            .map(|record| record.grammar_id())
            .unwrap_or(SymbolId(0))
    }

    fn byte_range(self) -> Range<usize> {
        // Unlike a record, this needs no tables.
        (self.document.tree().node(self.id)).map_or(0..0, |node| node.byte_range())
    }

    fn field_name(self) -> Option<&'s str> {
        self.field
    }

    fn child_count(self) -> usize {
        self.record()
            .map(|record| record.edge_range().len())
            .unwrap_or(0)
    }

    fn child(self, index: usize) -> Option<Self> {
        let edge = self.document.syntax().child_edge_record(self.id, index)?;
        Some(FlatView {
            field: edge
                .field_id()
                .and_then(|field_id| self.document.language().field_name_for_id(field_id.get())),
            id: edge.child_id(),
            ..self
        })
    }

    fn is_hidden(self) -> bool {
        self.record()
            .is_some_and(|record| self.document.language().hides(record))
    }

    fn is_hidden_token(self) -> bool {
        // Tree-sitter shows no such token, whatever its field is.
        (self.field.is_none() || self.document.is_imported())
            && self
                .record()
                .is_some_and(|record| !record.flags().is_error() && !record.flags().is_missing())
            && self
                .visible()
                .is_some_and(|kind| !kind.is_visible() && kind.is_terminal() && !kind.is_extra())
    }

    fn with_field(self, field: Option<&'s str>) -> Self {
        Self { field, ..self }
    }

    fn field_sequence(self, pattern: &PatternNode) -> Result<Option<Vec<Self>>, ()> {
        if !self.checked {
            return Ok(None);
        }
        self.document
            .query_field_children(self.id, &requested_fields(pattern), |id, field| Self {
                id,
                field,
                ..self
            })
    }

    fn shown_symbol(self) -> SymbolId {
        self.visible()
            .map_or_else(|| self.symbol(), |kind| kind.symbol_id())
    }

    fn shown_named(self) -> Option<bool> {
        Some(self.visible().is_none_or(|kind| kind.is_named()))
    }

    fn token_texts(self) -> [Option<&'s str>; 2] {
        match self.visible() {
            Some(kind) if !kind.is_named() => {
                let alias = self.record().and_then(|record| record.alias_symbol_id());
                if alias == Some(kind.symbol_id()) {
                    [Some(kind.name()), None]
                } else if kind.is_terminal() {
                    // A token can always go by the name of an alias.
                    [Some(kind.name()), self.text()]
                } else {
                    [None, None]
                }
            }
            _ => [None, None],
        }
    }

    fn is_extra(self) -> bool {
        self.visible().is_some_and(|kind| kind.is_extra())
    }

    fn fits_wildcard(self) -> bool {
        self.record()
            .is_some_and(|record| !record.flags().is_error())
            && self
                .visible()
                .is_none_or(|kind| kind.is_visible() || !kind.is_extra())
    }

    fn is_error(self) -> bool {
        // A missing node carries the error flag too, but it covers no text.
        self.record()
            .is_some_and(|record| record.flags().is_error() && !record.flags().is_missing())
    }

    fn stands_for(self, supertype: SymbolId) -> Option<bool> {
        self.document.stands_for(self.id, supertype)
    }

    fn is_supertype(self, kind: SymbolId) -> bool {
        let kind = self.document.language().symbol(kind);
        kind.is_some_and(|kind| kind.is_supertype())
    }

    fn text(self) -> Option<&'s str> {
        let range = self.byte_range();
        self.document.source_text().get(range)
    }

    fn identity(self) -> usize {
        self.id.as_usize()
    }
}

/// The children of a node as Tree-sitter shows them: without hidden rules, whose
/// children take their place, hidden tokens and skipped white space.
#[cfg(feature = "query")]
pub(super) fn shown_children(document: &AdzeDocument, node: NodeId) -> Vec<NodeId> {
    if let Some(children) = document.engine_children(node) {
        return children;
    }
    let view = |id| FlatView {
        document,
        id,
        field: None,
        checked: false,
    };
    let children = |id| {
        let node = view(id);
        (0..node.child_count())
            .rev()
            .filter_map(move |index| node.child(index))
    };
    let mut pending: Vec<FlatView<'_>> = children(node).collect();
    let mut shown = Vec::new();
    while let Some(child) = pending.pop() {
        if child.is_hidden() {
            let inner = children(child.id).map(|inner| {
                let outer = child.field_name().filter(|_| !inner.is_extra());
                inner.with_field(inner.field_name().or(outer))
            });
            pending.extend(inner);
        } else if child.is_error() || (child.fits_wildcard() && !child.is_hidden_token()) {
            shown.push(child.id);
        }
    }
    shown
}

/// State for matching a pattern
///
/// A capture ID identifies a capture slot, not one node: every occurrence a
/// supported pattern selects is pushed in visit order. Predicates evaluate
/// all occurrences under universal semantics (documented at
/// [`PredicateContext::evaluate_texts`]); output preserves occurrence order
/// within each ID via a stable index sort.
#[derive(Clone, Debug)]
struct MatchState<N> {
    /// One entry per captured occurrence, in match order.
    captures: Vec<(u32, N)>,
}

impl<N> MatchState<N> {
    fn empty() -> Self {
        Self {
            captures: Vec::new(),
        }
    }

    fn append(&mut self, mut other: Self) {
        self.captures.append(&mut other.captures);
    }
}

/// Most captured nodes that second and later matches may hold. The first
/// match of each pattern and node is free, so this stops only a pattern with
/// very many ways to match, such as every pair of a long row.
const MATCH_LIMIT: usize = 1 << 22;

/// Most captured nodes in dropped choices, beyond a share for each child.
/// Optional and repeated patterns can fit in very many ways that all shrink
/// to one match, and each way takes time.
const DROPPED_LIMIT: usize = 1 << 24;

/// Most visits to siblings, beyond a share for each child. A search can visit
/// very many siblings and collect nothing, so time needs a limit of its own.
const VISIT_LIMIT: usize = 1 << 26;

/// Captured nodes a list may gain before it is first shortened.
const FIRST_PRUNE: usize = 1 << 10;

/// Matches, and whether they are all there.
struct Found<T> {
    matches: T,
    /// [`MATCH_LIMIT`], [`DROPPED_LIMIT`] or [`VISIT_LIMIT`], if the search
    /// stopped at it.
    stopped_at: Option<usize>,
}

impl<T> Found<T> {
    /// For the calls that cannot return an error.
    fn or_warn(self) -> T {
        if self.stopped_at.is_some() {
            log::warn!(
                "a query pattern has too many ways to match, so some of its \
                 matches are missing; use fields, anchors or fewer children"
            );
        }
        self.matches
    }
}

/// What one run may still collect, and what its patterns share.
struct MatchLimit {
    room: Cell<usize>,
    /// What is left of [`DROPPED_LIMIT`].
    dropped_room: Cell<usize>,
    /// What is left of [`VISIT_LIMIT`].
    visits_left: Cell<usize>,
    /// Captured nodes in the lists that open searches hold for a child. They
    /// are not matches yet, but take as much memory.
    waiting: Cell<usize>,
    exceeded: Cell<Option<usize>>,
    /// The first value of `room`.
    match_limit: usize,
    /// Keeps each predicate's compiled regex for the whole run.
    predicates: PredicateContext<'static>,
}

impl MatchLimit {
    fn new(room: usize) -> Self {
        Self {
            room: Cell::new(room),
            dropped_room: Cell::new(DROPPED_LIMIT),
            visits_left: Cell::new(VISIT_LIMIT),
            waiting: Cell::new(0),
            exceeded: Cell::new(None),
            match_limit: room,
            predicates: PredicateContext::for_resolved_texts(),
        }
    }

    /// Let the next pattern run after one that reached a limit. The matches
    /// that are already listed still count.
    fn resume(&self) {
        self.dropped_room.set(DROPPED_LIMIT);
        self.visits_left.set(VISIT_LIMIT);
        self.exceeded.set(None);
    }

    fn count_visit(&self) {
        match self.visits_left.get().checked_sub(1) {
            Some(left) => self.visits_left.set(left),
            None => self.exceeded.set(Some(VISIT_LIMIT)),
        }
    }

    /// What a match after the first counts for.
    fn cost<N>(state: &MatchState<N>) -> usize {
        state.captures.len().max(1)
    }

    /// Record choices that led to no match of their own.
    fn drop_choices(&self, count: usize) {
        match self.dropped_room.get().checked_sub(count) {
            Some(room) => self.dropped_room.set(room),
            None => self.exceeded.set(Some(DROPPED_LIMIT)),
        }
    }
}

/// The ways to match one child that a search has not used yet. Their captures
/// count as waiting until the search is done with the child.
struct Ways<'l, N> {
    states: std::vec::IntoIter<MatchState<N>>,
    captured: usize,
    limit: &'l MatchLimit,
}

impl<'l, N> Ways<'l, N> {
    fn new(states: Vec<MatchState<N>>, limit: &'l MatchLimit) -> Self {
        // One way is part of the search itself. Only a choice waits.
        let captured = states
            .iter()
            .skip(1)
            .map(|state| state.captures.len())
            .sum();
        let waiting = limit.waiting.get() + captured;
        limit.waiting.set(waiting);
        if waiting > limit.match_limit {
            limit.exceeded.set(Some(limit.match_limit));
        }
        Self {
            states: states.into_iter(),
            captured,
            limit,
        }
    }

    fn none(limit: &'l MatchLimit) -> Self {
        Self::new(Vec::new(), limit)
    }
}

impl<N> Drop for Ways<'_, N> {
    fn drop(&mut self) {
        let waiting = self.limit.waiting.get();
        self.limit.waiting.set(waiting - self.captured);
    }
}

/// Node children in ranges that neither touch nor overlap: start to end.
#[derive(Default)]
struct ChildRanges(BTreeMap<usize, usize>);

impl ChildRanges {
    /// Add to one pattern's ranges. Most searches are short and add none.
    fn insert_for(all: &mut Vec<Self>, pattern_idx: usize, range: Range<usize>) {
        if all.len() <= pattern_idx {
            all.resize_with(pattern_idx + 1, Self::default);
        }
        if let Some(ranges) = all.get_mut(pattern_idx) {
            ranges.insert(range);
        }
    }

    /// The end of the range that holds this child.
    fn end_of(&self, index: usize) -> Option<usize> {
        let (_, &end) = self.0.range(..=index).next_back()?;
        (index < end).then_some(end)
    }

    fn insert(&mut self, mut range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        if let Some((&start, end)) = self.0.range_mut(..=range.start).next_back()
            && *end >= range.start
        {
            if *end >= range.end {
                return;
            }
            range.start = start;
        }
        while let Some((&start, &end)) = self.0.range(range.start..=range.end).next() {
            self.0.remove(&start);
            range.end = range.end.max(end);
        }
        self.0.insert(range.start, range.end);
    }
}

/// One captured node: the capture ID and [`ViewNode::identity`].
type CaptureKey = (u32, usize);

impl<'s, V: ViewNode<'s>> MatchState<V> {
    /// Captured nodes with their capture IDs, in a comparable order.
    fn keys(&self) -> Vec<CaptureKey> {
        let mut keys: Vec<_> = self
            .captures
            .iter()
            .map(|(id, node)| (*id, node.identity()))
            .collect();
        keys.sort_unstable();
        keys
    }
}

/// Drop a match whose captures all appear in another match of the same node.
///
/// Optional and repeated children can be left out, so a search also finds the
/// shorter forms of a match. Tree-sitter reports only the longest ones.
fn keep_longest<'s, V: ViewNode<'s>>(found: &mut Vec<MatchState<V>>) {
    let keys: Vec<_> = found.iter().map(MatchState::keys).collect();
    let mut seen = HashSet::new();
    let first: Vec<_> = keys.iter().map(|keys| seen.insert(keys)).collect();
    let longest = keys.iter().map(Vec::len).max().unwrap_or(0);
    let mut holders: HashMap<CaptureKey, Vec<&[CaptureKey]>> = HashMap::new();
    for keys in &keys {
        for key in keys {
            holders.entry(*key).or_default().push(keys);
        }
    }
    let covers = |larger: &[CaptureKey], smaller: &[CaptureKey]| {
        let mut rest = larger.iter();
        larger.len() > smaller.len() && smaller.iter().all(|key| rest.any(|held| held == key))
    };
    let mut candidates = keys.iter().zip(first);
    found.retain(|_| {
        let Some((own, first)) = candidates.next() else {
            return true;
        };
        if !first || own.len() == longest {
            return first;
        }
        // Every match that covers this one holds its rarest capture. A match
        // without captures is covered by any other.
        own.iter()
            .filter_map(|key| holders.get(key))
            .min_by_key(|holders| holders.len())
            .is_some_and(|holders| !holders.iter().any(|larger| covers(larger, own)))
    });
}

/// One structural search on a single parent. Fields consumed before the
/// sequence, the parent and the pattern are fixed for the entire search.
/// Captures affect only the final predicate and range checks.
struct ChildSearch<'a> {
    consumed: &'a [usize],
    child_count: usize,
    /// The kinds that the child patterns name. See `passes_over`.
    named: Vec<SymbolId>,
    // A failed suffix at this cursor cannot succeed with different captures.
    failed: FailedCursors,
    failed_anchored: FailedCursors,
    // After backtracking past an occurrence, every nonempty continuation
    // from it in the same run has failed. This includes anchored runs that
    // cannot mark the entire remaining child sequence as exhausted.
    failed_occurrences: FailedCursors,
    // A failed unanchored search has exhausted every nonempty start from
    // its cursor to the end. Empty choices must still use their own cursor.
    exhausted_from: Vec<usize>,
    // Whether a later cursor only has fewer choices from each pattern on.
    // `exhausted_from` then covers the empty choice too.
    later_has_fewer: Vec<bool>,
    // From this pattern on no anchor remains.
    anchor_free_from: usize,
    // Whether each pattern can capture a node.
    captures: Vec<bool>,
    // From this pattern on nothing is captured, so one way to finish the
    // sequence stands for all of them.
    capture_free_from: usize,
    // From each pattern on, whether a run can depend on where the search
    // starts. Only the first run that matches counts, and a later start can
    // have another first run.
    first_run_varies: Vec<bool>,
    // For each repeated capture, where a search for its first run started and
    // the children it found. Every start between them finds the same run.
    first_runs: Vec<Option<(usize, Range<usize>)>>,
    // What already led to matches, for the captures now in place. Later
    // prefixes come last.
    finished: Vec<Finished>,
    // Node children that each pattern cannot take, whatever was captured:
    // they do not fit it, or the patterns after it fail behind them.
    misses: Vec<ChildRanges>,
    // Cursors from which each pattern without later captures is known to
    // match to the end.
    matched_from: Vec<ChildRanges>,
    // Visits that cost nothing against the limit of the run.
    free_visits: Cell<usize>,
    limit: &'a MatchLimit,
    /// Only the first match is needed.
    first_only: bool,
}

/// What already led to matches after the same earlier captures.
struct Finished {
    prefix: usize,
    /// Only a pattern without captures can reach one of these twice.
    continuations: HashSet<Continuation>,
    /// The earliest such node child for each later pattern without anchors
    /// or first runs that vary. Starting after it finds nothing new.
    from: HashMap<usize, usize>,
    /// The end of each first run that matched, by its pattern and start. A
    /// start inside one only shortens it.
    runs: BTreeMap<(usize, usize), usize>,
}

impl ChildSearch<'_> {
    /// Count one more look at a node child. Returns whether to go on.
    fn visit(&self) -> bool {
        match self.free_visits.get().checked_sub(1) {
            Some(free) => self.free_visits.set(free),
            None => self.limit.count_visit(),
        }
        self.limit.exceeded.get().is_none()
    }

    fn later_has_fewer(&self, pattern_idx: usize) -> bool {
        self.later_has_fewer
            .get(pattern_idx)
            .copied()
            .unwrap_or(true)
    }

    fn record_misses(&mut self, pattern_idx: usize, range: Range<usize>) {
        ChildRanges::insert_for(&mut self.misses, pattern_idx, range);
    }

    /// Whether the patterns from here on are known to match. They capture
    /// nothing, so how they match makes no difference.
    fn has_matched(&self, at: Continuation) -> bool {
        !at.anchored_next
            && !at.takes_next
            && self
                .matched_from
                .get(at.pattern_idx)
                .is_some_and(|cursors| cursors.end_of(at.node_idx).is_some())
    }

    fn has_failed(&self, at: Continuation) -> bool {
        if self.is_monotonic(at) {
            self.exhausted_from
                .get(at.pattern_idx)
                .is_some_and(|&limit| at.node_idx >= limit)
        } else if at.anchored_next {
            self.failed_anchored.contains(at.pattern_idx, at.node_idx)
        } else {
            self.failed.contains(at.pattern_idx, at.node_idx)
        }
    }

    /// Whether the patterns after `pattern_idx` failed past this occurrence.
    fn occurrence_has_failed(&self, pattern_idx: usize, index: usize) -> bool {
        if !self.later_has_fewer(pattern_idx + 1) {
            return self.failed_occurrences.contains(pattern_idx, index);
        }
        // Before any failure the limit is the child count. The patterns
        // left over may all be absent there, so it does not count as one.
        self.exhausted_from
            .get(pattern_idx + 1)
            .is_some_and(|&limit| limit < self.child_count && index + 1 >= limit)
    }

    fn record_failed_occurrence(&mut self, pattern_idx: usize, index: usize) {
        if !self.later_has_fewer(pattern_idx + 1) {
            self.failed_occurrences.insert(pattern_idx, index);
        }
    }

    fn has_capture(&self, pattern_idx: usize) -> bool {
        self.captures.get(pattern_idx).copied().unwrap_or(true)
    }

    fn first_run_varies(&self, pattern_idx: usize) -> bool {
        self.first_run_varies
            .get(pattern_idx)
            .copied()
            .unwrap_or(false)
    }

    /// What finished with these captures. Prefixes are numbered in the order
    /// they appear, so a later one belongs to choices that were taken back.
    fn finished(&mut self, prefix: usize) -> Option<&mut Finished> {
        while self
            .finished
            .last()
            .is_some_and(|last| last.prefix > prefix)
        {
            self.finished.pop();
        }
        self.finished
            .last_mut()
            .filter(|last| last.prefix == prefix)
    }

    fn finished_or_new(&mut self, prefix: usize) -> &mut Finished {
        if self.finished(prefix).is_none() {
            self.finished.push(Finished {
                prefix,
                continuations: HashSet::new(),
                from: HashMap::new(),
                runs: BTreeMap::new(),
            });
        }
        let last = self.finished.len() - 1;
        &mut self.finished[last]
    }

    /// Whether a run from `start` is the end of one that already matched.
    fn run_has_matched(&mut self, prefix: usize, pattern_idx: usize, start: usize) -> bool {
        self.finished(prefix).is_some_and(|finished| {
            finished
                .runs
                .range((pattern_idx, 0)..=(pattern_idx, start))
                .next_back()
                .is_some_and(|(_, &end)| start < end)
        })
    }

    fn record_matched_run(&mut self, prefix: usize, pattern_idx: usize, run: Range<usize>) {
        let finished = self.finished_or_new(prefix);
        finished.runs.insert((pattern_idx, run.start), run.end);
    }

    /// Whether a later start only has fewer matches.
    fn covers_later_starts(&self, at: Continuation) -> bool {
        self.is_monotonic(at) && !self.first_run_varies(at.pattern_idx)
    }

    /// Whether the matches from here on were already found with these captures.
    fn has_finished(&mut self, prefix: usize, at: Continuation) -> bool {
        let covered = self.covers_later_starts(at);
        self.finished(prefix).is_some_and(|finished| {
            finished.continuations.contains(&at)
                || covered
                    && finished
                        .from
                        .get(&at.pattern_idx)
                        .is_some_and(|&start| start <= at.node_idx)
        })
    }

    fn record_finished(&mut self, prefix: usize, at: Continuation) {
        let covers = self.covers_later_starts(at) && !at.takes_next;
        let finished = self.finished_or_new(prefix);
        if covers {
            finished
                .from
                .entry(at.pattern_idx)
                .and_modify(|start| *start = at.node_idx.min(*start))
                .or_insert(at.node_idx);
        } else {
            finished.continuations.insert(at);
        }
    }

    /// One limit per pattern records these failures.
    fn is_monotonic(&self, at: Continuation) -> bool {
        !at.anchored_next && self.later_has_fewer(at.pattern_idx)
    }

    fn record_failure(&mut self, at: Continuation) {
        if at.takes_next {
            // Only one child was tried. Another search may skip it.
            return;
        }
        if !self.is_monotonic(at) {
            let failed = if at.anchored_next {
                &mut self.failed_anchored
            } else {
                &mut self.failed
            };
            failed.insert(at.pattern_idx, at.node_idx);
        }
        if !at.anchored_next
            && let Some(limit) = self.exhausted_from.get_mut(at.pattern_idx)
        {
            *limit = (*limit).min(at.node_idx);
        }
    }
}

/// Where the rest of a child sequence is matched from.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Continuation {
    pattern_idx: usize,
    node_idx: usize,
    /// The next match must follow without skipping a named sibling.
    anchored_next: bool,
    /// The next match must take the node child at `node_idx`. A repetition
    /// gave that child back, and any other match would leave out a capture.
    takes_next: bool,
}

/// One pattern child whose later siblings are still being matched.
struct SequenceFrame<'p, 'l, V> {
    at: Continuation,
    choice: Choice<'p>,
    /// Node children not yet tried as the match or the start of a run.
    candidates: Range<usize>,
    /// Where the search for the current candidate began. The children between
    /// the two are not available to any pattern.
    searched_from: usize,
    /// The current repeated run, before any child was given back.
    run: Option<Range<usize>>,
    /// End of the searched node children, also after the candidates run out.
    limit: usize,
    /// The anchor before this pattern allows no punctuation either.
    strict: bool,
    /// The choice that consumes no node is still available.
    may_skip: bool,
    /// Accepted node children: the index after each, and its captures.
    occurrences: Vec<(usize, MatchState<V>)>,
    /// Other ways to match the accepted node child, with other captures.
    ways: Ways<'l, V>,
    /// Names the captures made before this pattern.
    prefix: usize,
    /// The patterns after this one matched since its last choice.
    tail_matched: bool,
    /// They matched after any choice.
    matched: bool,
    /// They matched after a choice within the current repeated run.
    run_matched: bool,
}

#[derive(Clone, Copy)]
enum Choice<'p> {
    Anchor,
    Token(&'p str),
    Node {
        node: &'p PatternNode,
        field: Option<&'p str>,
    },
}

enum Opened<'p, 'l, V> {
    Matched,
    Failed,
    Frame(SequenceFrame<'p, 'l, V>),
}

/// The node pattern at this child, if it has one.
fn child_node(child: &PatternChild) -> Option<&PatternNode> {
    match child {
        PatternChild::Node(node) => Some(node),
        PatternChild::Field { node, .. } => Some(node),
        PatternChild::Token(_) | PatternChild::Anchor => None,
    }
}

/// Whether matching this child can capture a node.
pub(super) fn has_capture(child: &PatternChild) -> bool {
    let mut pending = vec![child];
    while let Some(child) = pending.pop() {
        if let Some(node) = child_node(child)
            && node_captures(node, &mut pending)
        {
            return true;
        }
    }
    false
}

/// For each pattern, whether a search from it on that starts at a later child
/// only has fewer choices.
///
/// A pattern that must take a child can take the same one from an earlier
/// start. An anchor instead depends on the start, unless such a pattern comes
/// before it.
fn later_has_fewer(patterns: &[PatternChild]) -> Vec<bool> {
    let mut fewer = true;
    let mut from: Vec<_> = patterns
        .iter()
        .rev()
        .map(|pattern| {
            fewer = match child_node(pattern) {
                Some(node) => fewer || !may_be_absent(node),
                None => !matches!(pattern, PatternChild::Anchor),
            };
            fewer
        })
        .collect();
    from.reverse();
    from
}

/// For each pattern, whether the search from it on can reach a run that
/// depends on where it starts, before a capture that settles on one child.
///
/// That is a repeated capture. Before an anchor it is any repeated child,
/// because the end of its run decides what the anchor ties the next one to.
fn first_run_varies(patterns: &[PatternChild]) -> Vec<bool> {
    let mut varies = false;
    let mut before_anchor = false;
    let mut from: Vec<_> = patterns
        .iter()
        .rev()
        .map(|pattern| {
            before_anchor |= matches!(pattern, PatternChild::Anchor);
            let captures = has_capture(pattern);
            match child_node(pattern).map(|node| node.quantifier) {
                Some(Quantifier::Plus | Quantifier::Star) => varies |= captures || before_anchor,
                // One branch can capture the child and another not.
                Some(Quantifier::One) => varies &= !captures || captures_in_some_branches(pattern),
                // The optional child may be absent.
                Some(Quantifier::Optional) | None => {}
            }
            varies
        })
        .collect();
    from.reverse();
    from
}

/// Whether matches of this child can capture different numbers of nodes.
fn varies(child: &PatternChild) -> bool {
    let mut pending = vec![child];
    while let Some(child) = pending.pop() {
        if let Some(node) = child_node(child) {
            if node.quantifier != Quantifier::One {
                return true;
            }
            // One branch can capture more than another.
            if matches!(&node.test, NodeTest::OneOf(branches) if branches.iter().any(has_capture)) {
                return true;
            }
            pending.extend(&node.children);
        }
    }
    false
}

/// Whether this is a `[...]` whose captures depend on the branch.
fn captures_in_some_branches(child: &PatternChild) -> bool {
    child_node(child).is_some_and(|node| {
        node.capture.is_none()
            && matches!(&node.test, NodeTest::OneOf(branches) if !branches.iter().all(has_capture))
    })
}

/// Whether this node is captured. Its children are left in `pending`.
fn node_captures<'p>(node: &'p PatternNode, pending: &mut Vec<&'p PatternChild>) -> bool {
    pending.extend(&node.children);
    if let NodeTest::OneOf(branches) = &node.test {
        pending.extend(branches);
    }
    // A field that is only asserted has no place among the children.
    node.capture.is_some() || node.fields.values().any(|field| field.capture.is_some())
}

/// Whether the anchor before this pattern follows `_`. Tree-sitter then looks
/// at the very next sibling and not at the next named one.
fn follows_any(patterns: &[PatternChild], pattern_idx: usize) -> bool {
    pattern_idx
        .checked_sub(2)
        .and_then(|index| child_node(patterns.get(index)?))
        .is_some_and(|node| matches!(node.test, NodeTest::Any))
}

fn may_be_absent(node: &PatternNode) -> bool {
    matches!(node.quantifier, Quantifier::Optional | Quantifier::Star)
}

/// One pattern's accepted captures in a backend-neutral shape.
struct GenericMatch<N> {
    pattern_index: usize,
    /// Capture IDs with their nodes, sorted by ID and then in visit order.
    captures: Vec<(u32, N)>,
}

#[cfg(feature = "query")]
impl GenericMatch<FlatView<'_>> {
    fn of_document(self) -> DocumentQueryMatch {
        let captures = self.captures.into_iter();
        DocumentQueryMatch {
            pattern_index: self.pattern_index,
            captures: captures
                .map(|(index, node)| DocumentQueryCapture {
                    index,
                    node_id: node.id,
                })
                .collect(),
        }
    }
}

/// Cursor restrictions are shared by every backend, with legacy overlap policy.
#[derive(Clone, Copy, Debug, Default)]
struct MatchOptions<'a> {
    byte_range: Option<&'a Range<usize>>,
    root_only: bool,
}

fn ranges_overlap(left: &Range<usize>, right: &Range<usize>) -> bool {
    // Both the selected bytes and the node span are half-open. Require a
    // nonempty intersection even when one range is empty or reversed.
    left.start.max(right.start) < left.end.min(right.end)
}

/// Query pattern matcher with source text
pub struct QueryMatcher<'a> {
    query: &'a Query,
    source: Option<&'a str>,
    symbol_metadata: SymbolLookup<'a>,
    /// [`MATCH_LIMIT`], except in tests.
    match_limit: usize,
    /// Regexes that the caller compiled before.
    regexes: SharedRegexes,
}

impl<'a> QueryMatcher<'a> {
    /// Create a new query matcher with source text
    pub fn new(query: &'a Query, source: &'a str, symbol_metadata: &'a [SymbolMetadata]) -> Self {
        QueryMatcher {
            query,
            source: Some(source),
            symbol_metadata: SymbolLookup::new(symbol_metadata),
            match_limit: MATCH_LIMIT,
            regexes: SharedRegexes::default(),
        }
    }

    /// Use these compiled regexes instead of compiling them in every run.
    #[cfg(feature = "query")]
    pub(super) fn with_regexes(mut self, regexes: SharedRegexes) -> Self {
        self.regexes = regexes;
        self
    }

    /// Compatibility construction with explicitly unavailable source/metadata.
    pub(crate) fn source_free(query: &'a Query) -> Self {
        Self {
            query,
            source: None,
            symbol_metadata: SymbolLookup::Dense(&[]),
            match_limit: MATCH_LIMIT,
            regexes: SharedRegexes::default(),
        }
    }

    /// Match all patterns in the query against a parse tree.
    ///
    /// A pattern with too many ways to match logs a warning and loses some of
    /// its matches. The other patterns keep theirs.
    ///
    /// Each capture is a copy of its node with everything below it. Capturing
    /// large nodes can therefore take far more memory than the tree itself.
    /// The document calls return node IDs instead.
    pub fn matches(&self, root: &ParseNode) -> Vec<QueryMatch> {
        self.matches_with_options(root, None, false)
    }

    /// Shared compatibility options, also used by the public source-free cursor.
    pub(crate) fn matches_with_options(
        &self,
        root: &ParseNode,
        byte_range: Option<&Range<usize>>,
        root_only: bool,
    ) -> Vec<QueryMatch> {
        self.tree_matches(root, byte_range, root_only)
            .into_iter()
            .map(|generic| QueryMatch {
                pattern_index: generic.pattern_index,
                captures: generic
                    .captures
                    .into_iter()
                    .map(|(index, view)| QueryCapture {
                        index,
                        node: view.node.clone(),
                    })
                    .collect(),
            })
            .collect()
    }

    /// The capture IDs and byte ranges of every match, by pattern. Unlike
    /// [`matches`](Self::matches) this copies no nodes.
    pub(crate) fn capture_ranges(&self, root: &ParseNode) -> Vec<(u32, Range<usize>)> {
        self.tree_matches(root, None, false)
            .into_iter()
            .flat_map(|generic| generic.captures)
            .map(|(index, view)| (index, view.byte_range()))
            .collect()
    }

    fn tree_matches<'t>(
        &'t self,
        root: &'t ParseNode,
        byte_range: Option<&Range<usize>>,
        root_only: bool,
    ) -> Vec<GenericMatch<ParsedView<'t>>> {
        let view = ParsedView {
            node: root,
            field: root.field_name.as_deref(),
            source: self.source,
            symbol_metadata: &self.symbol_metadata,
        };
        self.match_all_with_options(
            view,
            MatchOptions {
                byte_range,
                root_only,
            },
            false,
        )
        .or_warn()
    }

    /// Match all patterns in the query against a native parse document.
    ///
    /// This is the unchecked document entry: traversal, ranges, and flags
    /// resolve from canonical flat records, and captures are document-local
    /// node ids.
    /// It does **not** verify that the query was compiled against this
    /// document's schema. Mismatched symbol IDs can silently miss matches
    /// or select unrelated nodes. A pattern with too many ways to match logs
    /// a warning and loses some of its matches. Use
    /// [`matches_document_checked`](Self::matches_document_checked) when either
    /// matters.
    #[cfg(feature = "query")]
    pub fn matches_document(&self, document: &AdzeDocument) -> Vec<DocumentQueryMatch> {
        self.matches_document_with_options(document, None, None, false)
    }

    /// Verify that this matcher's query was compiled against the document's
    /// schema before any matching happens.
    ///
    /// A query records its schema binding at compile time
    /// ([`Query::schema_identity`]); this compares it with the identity the
    /// document's language reports and with the document's own id-to-kind
    /// mapping. Every failure is a structured [`QuerySchemaError`], so a caller
    /// can tell "this pair was never valid" apart from "the pattern did not
    /// match".
    ///
    /// Checks run from the most specific to the broadest, so the reported
    /// error names the smallest disagreement: the language name, then each
    /// pattern's recorded kind binding, then the canonical facts digest.
    ///
    /// The kind check is not stricter than matching itself: those symbol ids
    /// are exactly what the matcher compares, so a mismatch there means
    /// matching could not have been correct. The digest check is deliberately
    /// stricter than a bare structural match: it enforces the schema the query
    /// was validated against, not just the ids that happen to line up.
    #[cfg(feature = "query")]
    pub fn verify_document_schema(&self, document: &AdzeDocument) -> Result<(), QuerySchemaError> {
        let recorded = self
            .query
            .schema_identity
            .as_ref()
            .ok_or(QuerySchemaError::UnboundQuery)?;
        let language = document.language();
        if language.name() != recorded.language() {
            return Err(QuerySchemaError::LanguageMismatch {
                query: recorded.language().to_string(),
                document: language.name().to_string(),
            });
        }
        // The digest is name-keyed, so it cannot see an id-space change on its
        // own; the recorded kind names can.
        for (symbol, expected) in &self.query.kind_names {
            match language.symbol_name(*symbol) {
                Some(actual) if actual == expected => {}
                Some(actual) => {
                    return Err(QuerySchemaError::KindMismatch {
                        symbol: *symbol,
                        expected: expected.clone(),
                        actual: actual.to_string(),
                    });
                }
                None => {
                    return Err(QuerySchemaError::UnknownKind {
                        name: expected.clone(),
                    });
                }
            }
        }
        let actual =
            schema_identity::QuerySchemaIdentity::of_language(language).ok_or_else(|| {
                QuerySchemaError::SchemaUnavailable {
                    language: language.name().to_string(),
                }
            })?;
        if actual != *recorded {
            return Err(QuerySchemaError::SchemaMismatch {
                language: language.name().to_string(),
            });
        }
        Ok(())
    }

    /// Match all patterns against a document after verifying the schema
    /// binding the query was compiled with.
    ///
    /// This is the fail-closed document entry for #1464: a query compiled
    /// against another schema returns [`QuerySchemaError`] instead of an empty
    /// capture list. A verified query that genuinely does not match still
    /// returns `Ok(vec![])`.
    #[cfg(feature = "query")]
    pub fn matches_document_checked(
        &self,
        document: &AdzeDocument,
    ) -> Result<Vec<DocumentQueryMatch>, QuerySchemaError> {
        self.matches_document_with_options_checked(document, None, None, false)
    }

    /// Match all patterns against a document, starting at `root_id` when given,
    /// after verifying the schema binding.
    ///
    /// Applies the same cursor restrictions as
    /// [`matches_document_with_options`](Self::matches_document_with_options),
    /// but refuses an unbound or mismatched query/document pair first.
    #[cfg(feature = "query")]
    pub fn matches_document_with_options_checked(
        &self,
        document: &AdzeDocument,
        root_id: Option<NodeId>,
        byte_range: Option<&Range<usize>>,
        root_only: bool,
    ) -> Result<Vec<DocumentQueryMatch>, QuerySchemaError> {
        self.verify_document_schema(document)?;
        self.matches_verified(document, root_id, byte_range, root_only)
    }

    /// Match a document whose schema is known to be the one of this query.
    #[cfg(feature = "query")]
    pub(super) fn matches_verified(
        &self,
        document: &AdzeDocument,
        root_id: Option<NodeId>,
        byte_range: Option<&Range<usize>>,
        root_only: bool,
    ) -> Result<Vec<DocumentQueryMatch>, QuerySchemaError> {
        let found = self.document_matches(document, root_id, byte_range, root_only, true);
        match found.stopped_at {
            None => Ok(found.matches),
            Some(limit) => Err(QuerySchemaError::TooManyMatches { limit }),
        }
    }

    /// Match all patterns against a document, starting at `root_id` when given.
    ///
    /// When `root_id` is `None`, matching starts at the document root. An
    /// invalid `root_id` returns no matches. `byte_range` and `root_only`
    /// apply the same cursor restrictions as the recursive-tree entry.
    /// A supplied range must share a byte with the candidate node and, for
    /// a match with captures, at least one capture. Empty ranges match nothing.
    #[cfg(feature = "query")]
    pub fn matches_document_with_options(
        &self,
        document: &AdzeDocument,
        root_id: Option<NodeId>,
        byte_range: Option<&Range<usize>>,
        root_only: bool,
    ) -> Vec<DocumentQueryMatch> {
        self.document_matches(document, root_id, byte_range, root_only, false)
            .or_warn()
    }

    #[cfg(feature = "query")]
    fn document_matches(
        &self,
        document: &AdzeDocument,
        root_id: Option<NodeId>,
        byte_range: Option<&Range<usize>>,
        root_only: bool,
        checked: bool,
    ) -> Found<Vec<DocumentQueryMatch>> {
        let root = document.tree().root();
        let selected_root = root_id.unwrap_or_else(|| root.node_id());
        if document.tree().node(selected_root).is_none() {
            return Found {
                matches: Vec::new(),
                stopped_at: None,
            };
        }
        let view = FlatView {
            document,
            checked,
            field: None,
            id: selected_root,
        };
        let options = MatchOptions {
            byte_range,
            root_only,
        };
        // Without a caller who did it, compile them for this run.
        let regexes = if self.regexes.is_empty() {
            compile_regexes(self.query)
        } else {
            self.regexes.clone()
        };
        let context = PredicateContext::with_regexes(regexes.clone());
        let known: Vec<_> = (self.query.patterns.iter())
            .map(|pattern| known_regexes(&pattern.predicates, &regexes))
            .collect();
        let source = document.source_text();
        let holds = |index: usize, captures: &[(u32, Node<'_>)]| {
            let text = |node: &Node<'_>| source.get(node.start_byte()..node.end_byte());
            let known = known.get(index).map(Vec::as_slice).unwrap_or_default();
            (self.query.patterns.get(index)).is_some_and(|pattern| {
                self.predicates_hold(pattern, known, captures, text, &context)
            })
        };
        let searched = engine_search::find(
            self.query,
            &holds,
            document,
            selected_root,
            byte_range,
            root_only,
        );
        // The list of nodes is for the patterns that the engine did not run.
        let nodes = OnceCell::new();
        let mut generic = Vec::new();
        self.match_all(
            checked,
            regexes.clone(),
            |index, pattern, matches, limit| {
                if let Some(Some(hits)) = searched.get(index) {
                    self.take_hits(index, pattern, view, options, hits, matches, limit);
                } else {
                    let nodes = nodes.get_or_init(|| Candidates::new(view, options));
                    self.match_pattern(index, pattern, nodes, options, &mut generic, limit);
                    matches.extend(generic.drain(..).map(GenericMatch::of_document));
                }
            },
        )
    }

    /// Like [`Self::match_pattern`], but the engine has already found the
    /// matches.
    #[cfg(feature = "query")]
    #[allow(clippy::too_many_arguments, reason = "the same as for a pattern")]
    fn take_hits<'s>(
        &self,
        pattern_index: usize,
        pattern: &Pattern,
        root: FlatView<'s>,
        options: MatchOptions<'_>,
        hits: &Hits,
        matches: &mut Vec<DocumentQueryMatch>,
        limit: &MatchLimit,
    ) {
        let at = |id| FlatView { id, ..root };
        let own = |&(index, node): &(u32, u32)| (index, NodeId::new(node as usize));
        let state = |(captures, _): (Captures<'_>, bool)| MatchState {
            captures: (captures.iter().map(own))
                .map(|(index, id)| (index, at(id)))
                .collect(),
        };
        matches.reserve(hits.len());
        for (top, mut found) in hits.groups() {
            let is_in_range = (options.byte_range)
                .is_none_or(|range| ranges_overlap(&at(top).byte_range(), range));
            if !is_in_range {
                continue;
            }
            let (first, second) = (found.next(), found.next());
            if let (Some((captures, holds)), None, None) = (first, second, options.byte_range) {
                if holds {
                    let captures = (captures.iter().map(own))
                        .map(|(index, node_id)| DocumentQueryCapture { index, node_id });
                    let mut captures: Vec<_> = captures.collect();
                    captures.sort_by_key(|capture| capture.index);
                    matches.push(DocumentQueryMatch {
                        pattern_index,
                        captures,
                    });
                }
                continue;
            }
            let all = first.into_iter().chain(second).chain(found);
            let mut found: Vec<_> = all.map(state).collect();
            if found.len() > 1 {
                keep_longest(&mut found);
            }
            let mut kept = Vec::new();
            self.record_matches(pattern_index, pattern, options, found, &mut kept, limit);
            matches.extend(kept.into_iter().map(GenericMatch::of_document));
            if limit.exceeded.get().is_some() {
                return;
            }
        }
    }

    /// Run every pattern against one root view using shared cursor restrictions.
    ///
    /// With `stop_at_limit` nothing runs after a pattern that reached a limit.
    /// Otherwise the other patterns still find their matches.
    fn match_all_with_options<'s, V>(
        &self,
        root: V,
        options: MatchOptions<'_>,
        stop_at_limit: bool,
    ) -> Found<Vec<GenericMatch<V>>>
    where
        V: ViewNode<'s>,
    {
        let nodes = Candidates::new(root, options);
        self.match_all(
            stop_at_limit,
            self.regexes.clone(),
            |index, pattern, matches, limit| {
                self.match_pattern(index, pattern, &nodes, options, matches, limit);
            },
        )
    }

    fn match_all<T>(
        &self,
        stop_at_limit: bool,
        regexes: SharedRegexes,
        mut run: impl FnMut(usize, &Pattern, &mut Vec<T>, &MatchLimit),
    ) -> Found<Vec<T>> {
        let mut matches = Vec::new();
        // A highlighter without injections or locals has empty queries.
        if self.query.patterns.is_empty() {
            return Found {
                matches,
                stopped_at: None,
            };
        }
        let limit = MatchLimit {
            predicates: PredicateContext::with_regexes(regexes),
            ..MatchLimit::new(self.match_limit)
        };
        let mut stopped_at = None;

        // Try each pattern
        for (pattern_index, pattern) in self.query.patterns.iter().enumerate() {
            run(pattern_index, pattern, &mut matches, &limit);
            if let Some(exceeded) = limit.exceeded.get() {
                stopped_at = stopped_at.or(Some(exceeded));
                if stop_at_limit {
                    break;
                }
                limit.resume();
            }
        }

        Found {
            matches,
            stopped_at,
        }
    }

    /// Match a single pattern against the tree
    fn match_pattern<'s, V>(
        &self,
        pattern_index: usize,
        pattern: &Pattern,
        nodes: &Candidates<'s, V>,
        options: MatchOptions<'_>,
        matches: &mut Vec<GenericMatch<V>>,
        limit: &MatchLimit,
    ) where
        V: ViewNode<'s>,
    {
        let siblings = matches!(pattern.root.test, NodeTest::Siblings);
        for (is_root, node) in nodes.of_pattern(self.query, &pattern.root, options) {
            if limit.exceeded.get().is_some() {
                return;
            }
            if is_root && siblings {
                // No parent lists the root, so it is a row of its own.
                let row = Siblings {
                    owner: node,
                    sequence: Some(&[node]),
                };
                let found = self.row_matches(&pattern.root.children, row, limit);
                self.record_matches(pattern_index, pattern, options, found, matches, limit);
            }
            let found = if !siblings {
                self.node_matches(&pattern.root, pattern.root.quantifier, node, limit, false)
            } else if options.root_only {
                Vec::new()
            } else {
                self.siblings_matches(&pattern.root, node, limit)
            };
            self.record_matches(pattern_index, pattern, options, found, matches, limit);
        }
    }

    /// Keep the matches at one node that are in range and pass the predicates.
    fn record_matches<'s, V>(
        &self,
        pattern_index: usize,
        pattern: &Pattern,
        options: MatchOptions<'_>,
        found: Vec<MatchState<V>>,
        matches: &mut Vec<GenericMatch<V>>,
        limit: &MatchLimit,
    ) where
        V: ViewNode<'s>,
    {
        let mut first = true;
        for state in found {
            let in_range = options.byte_range.is_none_or(|range| {
                state.captures.is_empty()
                    || state
                        .captures
                        .iter()
                        .any(|(_, capture)| ranges_overlap(&capture.byte_range(), range))
            });
            if !in_range
                || !self.predicates_hold(
                    pattern,
                    &[],
                    &state.captures,
                    |node| node.text(),
                    &limit.predicates,
                )
            {
                continue;
            }
            if !std::mem::take(&mut first) {
                let Some(room) = limit.room.get().checked_sub(MatchLimit::cost(&state)) else {
                    limit.exceeded.set(Some(limit.match_limit));
                    return;
                };
                limit.room.set(room);
            }
            // One entry per occurrence, sorted by capture ID with
            // occurrence order preserved (stable sort).
            let mut captures = state.captures;
            captures.sort_by_key(|(index, _)| *index);

            matches.push(GenericMatch {
                pattern_index,
                captures,
            });
        }
    }

    /// Check predicates against every occurrence's text. A constraint holds
    /// only when all occurrences in this one match satisfy it. `text` reads a
    /// captured node. `known` has the regexes of the predicates, or nothing.
    fn predicates_hold<'t, N>(
        &self,
        pattern: &Pattern,
        known: &[Option<&Regex>],
        captures: &[(u32, N)],
        text: impl Fn(&N) -> Option<&'t str>,
        predicates: &PredicateContext<'_>,
    ) -> bool {
        let text = &text;
        pattern.predicates.iter().enumerate().all(|(index, pred)| {
            let known = known.get(index).copied().flatten();
            // Unsupported source-free property/custom predicates stay
            // unavailable. Text predicates use the same evaluator,
            // whose missing occurrence texts fail closed.
            let unavailable = self.source.is_none()
                && matches!(
                    pred,
                    Predicate::Is { .. } | Predicate::IsNot { .. } | Predicate::Custom { .. }
                );
            !unavailable
                && predicates.evaluate_each(pred, known, |id| {
                    let captures = captures.iter().filter(move |(other, _)| *other == id);
                    captures.map(move |(_, node)| text(node))
                })
        })
    }

    /// List every way a pattern node matches a tree node, by its captures.
    ///
    /// An empty list means no match. A match without captures is one empty
    /// state. `quantifier` replaces the pattern's own: a sibling search
    /// applies repetition itself and matches one child at a time. With
    /// `first_only` the search stops at the first way, so that ways nobody
    /// reads cost nothing.
    fn node_matches<'s, V>(
        &self,
        pattern: &PatternNode,
        quantifier: Quantifier,
        node: V,
        limit: &MatchLimit,
        first_only: bool,
    ) -> Vec<MatchState<V>>
    where
        V: ViewNode<'s>,
    {
        let mut found = if let NodeTest::OneOf(branches) = &pattern.test {
            self.branch_matches(branches, node, limit, first_only)
        } else if self.test_holds(pattern, node) {
            self.children_matches(pattern, node, limit, first_only)
        } else {
            return Vec::new();
        };
        if found.is_empty() {
            match quantifier {
                Quantifier::One | Quantifier::Plus => return found,
                // Only the node itself may be absent, so nothing is captured.
                Quantifier::Optional => return vec![MatchState::empty()],
                Quantifier::Star => found.push(MatchState::empty()),
            }
        }
        if let Some(capture_id) = pattern.capture {
            let ids = std::iter::once(capture_id).chain(pattern.more_captures.iter().copied());
            for state in &mut found {
                state
                    .captures
                    .splice(0..0, ids.clone().map(|id| (id, node)));
            }
        }
        found
    }

    /// Whether the node itself is what the pattern asks for.
    fn test_holds<'s, V>(&self, pattern: &PatternNode, node: V) -> bool
    where
        V: ViewNode<'s>,
    {
        match &pattern.test {
            NodeTest::Kind => {
                // An exact kind, or a subtype of the pattern's supertype kind
                // (canonical node-types `subtypes`).
                let shown = node.shown_symbol();
                (pattern.symbol == shown || self.fits_supertype(pattern.symbol, node))
                    && pattern
                        .supertype
                        .is_none_or(|supertype| self.fits_supertype(supertype, node))
                    && node
                        .shown_named()
                        .is_none_or(|named| named == pattern.is_named)
            }
            // Without metadata nothing tells names from tokens, so nothing matches.
            NodeTest::AnyNamed => node.fits_wildcard() && node.shown_named() == Some(true),
            NodeTest::Any => !node.is_hidden_token() && node.fits_wildcard(),
            NodeTest::Token(text) => !node.is_hidden_token() && node.is_token(text),
            NodeTest::Error => node.is_error(),
            // Its branches or children are matched instead.
            NodeTest::OneOf(_) | NodeTest::Siblings => false,
        }
    }

    /// Whether the node is one of the kinds listed for `kind`: a subtype in a
    /// place for that supertype, or another kind with the same name.
    fn fits_supertype<'s, V>(&self, kind: SymbolId, node: V) -> bool
    where
        V: ViewNode<'s>,
    {
        let kinds = self.query.subtype_targets.get(&kind);
        kinds.is_some_and(|kinds| {
            node.stands_for(kind).unwrap_or_else(|| {
                kinds.contains(&node.shown_symbol()) || kinds.contains(&node.symbol())
            })
        })
    }

    /// List every way that any branch of a `[...]` matches a node.
    fn branch_matches<'s, V>(
        &self,
        branches: &[PatternChild],
        node: V,
        limit: &MatchLimit,
        first_only: bool,
    ) -> Vec<MatchState<V>>
    where
        V: ViewNode<'s>,
    {
        let mut found = Vec::new();
        for branch in branches {
            match branch {
                PatternChild::Token(text) if !node.is_hidden_token() && node.is_token(text) => {
                    found.push(MatchState::empty());
                }
                PatternChild::Field { name, .. } if node.field_name() != Some(name) => {}
                PatternChild::Node(pattern) => {
                    found.extend(self.node_matches(
                        pattern,
                        Quantifier::One,
                        node,
                        limit,
                        first_only,
                    ));
                }
                PatternChild::Field { node: pattern, .. } => {
                    found.extend(self.node_matches(
                        pattern,
                        Quantifier::One,
                        node,
                        limit,
                        first_only,
                    ));
                }
                PatternChild::Token(_) | PatternChild::Anchor => {}
            }
            if first_only && !found.is_empty() {
                return found;
            }
        }
        if found.len() > 1 {
            keep_longest(&mut found);
        }
        found
    }

    /// List every way the pattern's fields and children match below a node.
    fn children_matches<'s, V>(
        &self,
        pattern: &PatternNode,
        node: V,
        limit: &MatchLimit,
        first_only: bool,
    ) -> Vec<MatchState<V>>
    where
        V: ViewNode<'s>,
    {
        if pattern.fields.is_empty()
            && pattern.children.is_empty()
            && pattern.absent_fields.is_empty()
        {
            return vec![MatchState::empty()];
        }
        let Some(fields) = node.fields_for(pattern) else {
            return Vec::new();
        };
        let node = Siblings {
            owner: node,
            sequence: fields.as_deref(),
        };
        let shown = without_hidden(node);
        let node = Siblings {
            sequence: shown.as_deref().or(node.sequence),
            ..node
        };
        let has_field = |name: &String| {
            (0..node.child_count())
                .filter_map(|index| node.child(index))
                .any(|child| child.field_name() == Some(name))
        };
        if pattern.absent_fields.iter().any(has_field) {
            return Vec::new();
        }
        // Check field assertions. A field-matched child is consumed: the
        // positional child sequence below must not reuse it for a second
        // pattern (Tree-sitter matches each tree child at most once in a
        // pattern). `?`/`*` field patterns may be absent; `One`/`+` may not.
        // The parser puts every field in the child sequence. Only a query
        // built by hand has one without a position, and that takes the first
        // child that fits.
        let mut asserted = MatchState::empty();
        let mut consumed: Vec<usize> = Vec::new();
        for (field_name, field_pattern) in &pattern.fields {
            if pattern.children.iter().any(
                |child| matches!(child, PatternChild::Field { name, .. } if name == field_name),
            ) {
                continue;
            }
            let candidates: Vec<usize> = (0..node.child_count())
                .filter(|index| !consumed.contains(index))
                .filter(|index| {
                    node.child(*index)
                        .is_some_and(|child| child.field_name() == Some(field_name.as_str()))
                })
                .collect();
            // `+`/`*` field patterns match every same-field child that
            // satisfies the pattern (each consumed once, in child order);
            // `One`/`Optional` match at most one. `One`/`+` require at
            // least one match; `Optional`/`*` may be absent or unmatched.
            let multi = matches!(
                field_pattern.quantifier,
                Quantifier::Plus | Quantifier::Star
            );
            let mut matched_count = 0usize;
            for candidate in candidates {
                if !multi && matched_count == 1 {
                    break;
                }
                let Some(field_node) = node.child(candidate) else {
                    continue;
                };
                let found = self.node_matches(
                    field_pattern,
                    field_pattern.quantifier,
                    field_node,
                    limit,
                    true,
                );
                if let Some(captures) = found.into_iter().next() {
                    asserted.append(captures);
                    consumed.push(candidate);
                    matched_count += 1;
                }
            }
            if matched_count == 0
                && matches!(field_pattern.quantifier, Quantifier::One | Quantifier::Plus)
            {
                return Vec::new(); // Required field not found or not matching
            }
        }

        // If pattern has explicit children, match them
        if pattern.children.is_empty() {
            return vec![asserted];
        }
        let start = Continuation::default();
        let mut found =
            self.sequence_matches(&pattern.children, node, &consumed, limit, first_only, start);
        if !asserted.captures.is_empty() {
            for state in &mut found {
                let children = std::mem::replace(state, asserted.clone());
                state.append(children);
            }
        }
        found
    }

    /// List every way a group at the top of a query matches among the children
    /// of a node. As in Tree-sitter, it can start at each child, and a match
    /// whose captures all appear in another one is left out.
    fn siblings_matches<'s, V>(
        &self,
        group: &PatternNode,
        owner: V,
        limit: &MatchLimit,
    ) -> Vec<MatchState<V>>
    where
        V: ViewNode<'s>,
    {
        let Some(fields) = owner.fields_for(group) else {
            return Vec::new();
        };
        let parent = Siblings {
            owner,
            sequence: fields.as_deref(),
        };
        let shown = without_hidden(parent);
        let parent = Siblings {
            sequence: shown.as_deref().or(parent.sequence),
            ..parent
        };
        self.row_matches(&group.children, parent, limit)
    }

    /// The matches of a group at the top of a query in one row of nodes.
    fn row_matches<'s, V>(
        &self,
        patterns: &[PatternChild],
        parent: Siblings<'_, V>,
        limit: &MatchLimit,
    ) -> Vec<MatchState<V>>
    where
        V: ViewNode<'s>,
    {
        let named = named_kinds(patterns);
        // A match that starts inside a run of the first pattern is part of
        // one that starts with the run.
        let run = patterns.first().filter(|first| {
            let node = match first {
                PatternChild::Node(node) => node,
                PatternChild::Field { node, .. } => node.as_ref(),
                PatternChild::Token(_) | PatternChild::Anchor => return false,
            };
            matches!(node.quantifier, Quantifier::Plus | Quantifier::Star)
        });
        let mut in_run = false;
        let mut found: Vec<MatchState<V>> = Vec::new();
        let mut held = 0;
        let mut prune_at = FIRST_PRUNE;
        for index in 0..parent.child_count() {
            let Some(child) = parent.child(index) else {
                continue;
            };
            if self.passes_over(child, &named) {
                continue;
            }
            let fits = run.is_some_and(|first| self.fits(first, child, limit));
            if std::mem::replace(&mut in_run, fits) && fits {
                continue;
            }
            if !fits && !self.can_start(patterns, child, limit) {
                continue;
            }
            let start = Continuation {
                node_idx: index,
                takes_next: true,
                ..Continuation::default()
            };
            let more = self.sequence_matches(patterns, parent, &[], limit, false, start);
            if limit.exceeded.get().is_some() {
                return Vec::new();
            }
            held += more.iter().map(MatchLimit::cost).sum::<usize>();
            found.extend(more);
            if held > prune_at || held > limit.room.get() {
                keep_longest(&mut found);
                held = found.iter().map(MatchLimit::cost).sum();
                prune_at = FIRST_PRUNE.max(2 * held);
                if held > limit.room.get() {
                    limit.exceeded.set(Some(limit.match_limit));
                    return Vec::new();
                }
            }
        }
        keep_longest(&mut found);
        found
    }

    /// Whether a match of these patterns can take `child` first.
    fn can_start<'s, V>(&self, patterns: &[PatternChild], child: V, limit: &MatchLimit) -> bool
    where
        V: ViewNode<'s>,
    {
        for pattern in patterns {
            if self.fits(pattern, child, limit) {
                return true;
            }
            let absent = match pattern {
                PatternChild::Anchor => true,
                PatternChild::Token(_) => false,
                PatternChild::Node(node) => may_be_absent(node),
                PatternChild::Field { node, .. } => may_be_absent(node),
            };
            if !absent {
                return false;
            }
        }
        false
    }

    /// Whether this one part of a list fits `child`.
    fn fits<'s, V>(&self, pattern: &PatternChild, child: V, limit: &MatchLimit) -> bool
    where
        V: ViewNode<'s>,
    {
        let (field, node) = match pattern {
            PatternChild::Anchor => return false,
            PatternChild::Token(text) => {
                return !child.is_hidden_token() && child.is_token(text);
            }
            PatternChild::Node(node) => (None, node),
            PatternChild::Field { name, node } => (Some(name.as_str()), node.as_ref()),
        };
        (field.is_none() || field == child.field_name())
            && !self
                .node_matches(node, Quantifier::One, child, limit, true)
                .is_empty()
    }

    /// Whether a list of child patterns passes over this node. A list that
    /// names an extra, such as `(comment)`, sees it like any other child.
    fn passes_over<'s, V>(&self, node: V, named: &[SymbolId]) -> bool
    where
        V: ViewNode<'s>,
    {
        node.is_extra() && !named.contains(&node.shown_symbol())
    }

    /// List every way a sequence of pattern children matches node children.
    ///
    /// Every open frame waits for the patterns after it, so a long row of
    /// siblings takes heap space rather than call stack. A frame keeps only
    /// its own captures, because the search never inspects earlier ones.
    ///
    /// The search continues after a match, because another child can fit the
    /// same pattern. Choices that would capture the same nodes again are
    /// skipped, so patterns without captures still take linear space.
    ///
    /// The search begins at `start`: the first child, or one child that the
    /// first pattern has to take.
    fn sequence_matches<'s, V>(
        &self,
        pattern_children: &[PatternChild],
        parent: Siblings<'_, V>,
        consumed: &[usize],
        limit: &MatchLimit,
        first_only: bool,
        start: Continuation,
    ) -> Vec<MatchState<V>>
    where
        V: ViewNode<'s>,
    {
        let captures: Vec<_> = pattern_children.iter().map(has_capture).collect();
        let after_last = |found: Option<usize>| found.map_or(0, |index| index + 1);
        let mut search = ChildSearch {
            consumed,
            child_count: parent.child_count(),
            named: named_kinds(pattern_children),
            failed: FailedCursors::default(),
            failed_anchored: FailedCursors::default(),
            failed_occurrences: FailedCursors::default(),
            exhausted_from: vec![parent.child_count(); pattern_children.len()],
            later_has_fewer: later_has_fewer(pattern_children),
            anchor_free_from: after_last(
                pattern_children
                    .iter()
                    .rposition(|pattern| matches!(pattern, PatternChild::Anchor)),
            ),
            capture_free_from: after_last(captures.iter().rposition(|captures| *captures)),
            captures,
            first_run_varies: first_run_varies(pattern_children),
            first_runs: vec![None; pattern_children.len()],
            finished: Vec::new(),
            misses: Vec::new(),
            matched_from: Vec::new(),
            free_visits: Cell::new(if start.node_idx == 0 {
                8 * parent.child_count() * pattern_children.len()
            } else {
                // One of many searches in the same row.
                8 * pattern_children.len()
            }),
            limit,
            first_only,
        };
        let mut found = Vec::new();
        let mut open: Vec<SequenceFrame<'_, '_, V>> = Vec::new();
        let mut next = Some(start);
        let mut prefix = 0;
        let mut prefixes = 0;
        // Without a pattern that may be absent or repeat, all matches capture
        // equally many nodes. They can still coincide around an anchor.
        let varies = pattern_children
            .iter()
            .any(|pattern| matches!(pattern, PatternChild::Anchor) || varies(pattern));
        let mut held = 0;
        let mut prune_at = FIRST_PRUNE;
        // Each child may cost a few choices without counting as excess.
        let mut free = 8 * (parent.child_count() + pattern_children.len());
        // Drop the shorter forms while searching, so that they take up
        // neither memory nor the match limit.
        let mut prune = |found: &mut Vec<MatchState<V>>, held: &mut usize| {
            let first = found.first().map_or(0, MatchLimit::cost);
            let before = first + *held;
            keep_longest(found);
            let after: usize = found.iter().map(MatchLimit::cost).sum();
            *held = after - found.first().map_or(0, MatchLimit::cost);
            let dropped = before.saturating_sub(after);
            limit.drop_choices(dropped.saturating_sub(free));
            free = free.saturating_sub(dropped);
        };
        loop {
            // This list, or one below it, grew too large.
            if limit.exceeded.get().is_some() {
                return Vec::new();
            }
            if let Some(at) = next {
                let opened = if search.has_finished(prefix, at) {
                    None
                } else {
                    match self.open_sequence(pattern_children, parent, at, prefix, &search) {
                        Opened::Matched => {
                            let parts = || open.iter().flat_map(|frame| &frame.occurrences);
                            // Many matches can be held at once, so leave no
                            // spare capacity in each.
                            let size = parts().map(|(_, part)| part.captures.len()).sum();
                            let mut state = MatchState {
                                captures: Vec::with_capacity(size),
                            };
                            for (_, part) in parts() {
                                state.captures.extend_from_slice(&part.captures);
                            }
                            if !found.is_empty() {
                                held += MatchLimit::cost(&state);
                            }
                            found.push(state);
                            if first_only {
                                return found;
                            }
                            if varies && (held > prune_at || held > limit.room.get()) {
                                prune(&mut found, &mut held);
                                prune_at = FIRST_PRUNE.max(2 * held);
                            }
                            if held > limit.room.get() {
                                limit.exceeded.set(Some(limit.match_limit));
                            }
                            None
                        }
                        opened => Some(opened),
                    }
                };
                match opened {
                    Some(Opened::Frame(frame)) => open.push(frame),
                    Some(_) => {}
                    None => {
                        if let Some(frame) = open.last_mut() {
                            frame.tail_matched = true;
                        }
                    }
                }
            }
            let Some(frame) = open.last_mut() else {
                break;
            };
            next = self.next_choice(frame, pattern_children, parent, &mut search);
            if next.is_some() {
                prefix = frame.prefix;
                if frame
                    .occurrences
                    .iter()
                    .any(|(_, captures)| !captures.captures.is_empty())
                {
                    prefixes += 1;
                    prefix = prefixes;
                }
                continue;
            }
            let (at, prefix, matched) = (frame.at, frame.prefix, frame.matched);
            open.pop();
            if !matched {
                search.record_failure(at);
                continue;
            }
            if let Some(frame) = open.last_mut() {
                frame.tail_matched = true;
                if frame.prefix == prefix {
                    search.record_finished(prefix, at);
                }
            }
        }
        if varies && found.len() > 1 {
            prune(&mut found, &mut held);
        }
        found
    }

    /// Start matching the pattern at `at`, or settle it without a search.
    fn open_sequence<'p, 'l, 's, V>(
        &self,
        pattern_children: &'p [PatternChild],
        parent: Siblings<'_, V>,
        mut at: Continuation,
        prefix: usize,
        search: &ChildSearch<'l>,
    ) -> Opened<'p, 'l, V>
    where
        V: ViewNode<'s>,
    {
        // Base case: all patterns matched
        let Some(pattern) = pattern_children.get(at.pattern_idx) else {
            return if at.takes_next {
                Opened::Failed
            } else {
                Opened::Matched
            };
        };

        // Skip extra and field-consumed nodes before attempting to match
        while at.node_idx < parent.child_count()
            && (search.consumed.contains(&at.node_idx)
                || parent
                    .child(at.node_idx)
                    .is_some_and(|child| self.passes_over(child, &search.named)))
        {
            at.node_idx += 1;
        }

        // Base case: no more nodes but patterns remain
        if at.node_idx >= parent.child_count() {
            // Check if remaining patterns are all optional
            let optional =
                pattern_children
                    .iter()
                    .skip(at.pattern_idx)
                    .all(|pattern| match pattern {
                        PatternChild::Anchor => true,
                        PatternChild::Token(_) => false,
                        PatternChild::Node(node) => may_be_absent(node),
                        PatternChild::Field { node, .. } => may_be_absent(node),
                    });
            return if optional {
                Opened::Matched
            } else {
                Opened::Failed
            };
        }

        if search.has_failed(at) {
            return Opened::Failed;
        }
        if search.has_matched(at) {
            return Opened::Matched;
        }
        let (choice, may_skip) = match pattern {
            PatternChild::Anchor => (Choice::Anchor, true),
            PatternChild::Token(token) => (Choice::Token(token), false),
            PatternChild::Node(node) => (Choice::Node { node, field: None }, may_be_absent(node)),
            PatternChild::Field { name, node } => (
                Choice::Node {
                    node,
                    field: Some(name),
                },
                may_be_absent(node),
            ),
        };
        let limit = search
            .exhausted_from
            .get(at.pattern_idx)
            .copied()
            .unwrap_or(at.node_idx);
        // Leaving out a child that captures nothing allows every later match,
        // except a run that is the first one only after that child.
        let absent = may_skip
            && !search.first_run_varies(at.pattern_idx + 1)
            && !matches!(choice, Choice::Anchor)
            && search.is_monotonic(at)
            && !search.has_capture(at.pattern_idx);
        let end = if absent {
            at.node_idx
        } else if at.takes_next {
            limit.min(at.node_idx + 1)
        } else {
            limit
        };
        Opened::Frame(SequenceFrame {
            at,
            choice,
            candidates: at.node_idx..end,
            searched_from: at.node_idx,
            run: None,
            limit,
            strict: at.anchored_next && follows_any(pattern_children, at.pattern_idx),
            may_skip,
            occurrences: Vec::new(),
            ways: Ways::none(search.limit),
            prefix,
            tail_matched: false,
            matched: false,
            run_matched: false,
        })
    }

    /// Match the frame's pattern in the next way it allows. Returns where
    /// the patterns after it continue, or `None` when no choice is left.
    fn next_choice<'l, 's, V>(
        &self,
        frame: &mut SequenceFrame<'_, 'l, V>,
        pattern_children: &[PatternChild],
        parent: Siblings<'_, V>,
        search: &mut ChildSearch<'l>,
    ) -> Option<Continuation>
    where
        V: ViewNode<'s>,
    {
        let pattern_idx = frame.at.pattern_idx + 1;
        let after = |node_idx, anchored_next| Continuation {
            pattern_idx,
            node_idx,
            anchored_next,
            takes_next: false,
        };
        let tail_matched = std::mem::take(&mut frame.tail_matched);
        frame.matched |= tail_matched;
        // An earlier child leaves the later patterns every choice that a
        // later child does, unless an anchor ties them to this one. Before an
        // anchor, a later child can also lead to another first run.
        let first_is_best = !search.has_capture(frame.at.pattern_idx)
            && search.later_has_fewer(pattern_idx)
            && (pattern_idx >= search.anchor_free_from || !search.first_run_varies(pattern_idx));
        if tail_matched && frame.at.pattern_idx >= search.capture_free_from {
            // Every cursor up to the child that was taken could take it too.
            let taken = match frame.choice {
                Choice::Token(_) => Some(frame.candidates.start),
                _ => frame.occurrences.last().map(|&(end, _)| end),
            };
            let end = taken.unwrap_or(frame.at.node_idx + 1);
            ChildRanges::insert_for(
                &mut search.matched_from,
                frame.at.pattern_idx,
                frame.at.node_idx..end,
            );
            return None;
        }
        if tail_matched && first_is_best {
            frame.candidates.start = frame.candidates.end;
            frame.ways = Ways::none(search.limit);
        }
        match frame.choice {
            Choice::Anchor => {
                let satisfied = std::mem::take(&mut frame.may_skip)
                    && self.anchor_satisfied(
                        pattern_children,
                        frame.at.pattern_idx,
                        parent,
                        frame.at.node_idx,
                        search,
                    );
                return satisfied.then(|| Continuation {
                    takes_next: frame.at.takes_next,
                    ..after(frame.at.node_idx, true)
                });
            }
            Choice::Token(token) => {
                while let Some((index, child)) = self.next_candidate(frame, parent, search) {
                    if child.is_token(token) {
                        return Some(after(index + 1, false));
                    }
                    search.record_misses(frame.at.pattern_idx, frame.searched_from..index + 1);
                }
                return None;
            }
            Choice::Node { node, field }
                if first_is_best
                    || matches!(node.quantifier, Quantifier::One | Quantifier::Optional) =>
            {
                let accepted = frame.occurrences.pop();
                if let Some((end, _)) = accepted {
                    if !tail_matched {
                        search.record_misses(frame.at.pattern_idx, frame.searched_from..end);
                    } else if let Some(captures) = frame.ways.states.next() {
                        frame.occurrences.push((end, captures));
                        return Some(after(end, false));
                    }
                }
                // The other ways to match this child are no longer needed. Drop
                // them before the next child's are listed and counted.
                frame.ways = Ways::none(search.limit);
                while let Some((index, child)) = self.next_candidate(frame, parent, search) {
                    let passed = frame.searched_from..index + 1;
                    if field.is_some_and(|name| child.field_name() != Some(name)) {
                        search.record_misses(frame.at.pattern_idx, passed);
                        continue;
                    }
                    let ways = self.node_matches(
                        node,
                        Quantifier::One,
                        child,
                        search.limit,
                        search.first_only,
                    );
                    frame.ways = Ways::new(ways, search.limit);
                    if let Some(captures) = frame.ways.states.next() {
                        if first_is_best
                            && frame.may_skip
                            && self
                                .first_captured_run(
                                    pattern_children,
                                    pattern_idx,
                                    parent,
                                    // One match is wanted, and the earliest
                                    // run is it. Ask about this child alone.
                                    if search.first_only {
                                        index..index + 1
                                    } else {
                                        frame.at.node_idx..parent.child_count()
                                    },
                                    search,
                                )
                                .contains(&index)
                        {
                            // Tree-sitter leaves this child to the run.
                            break;
                        }
                        frame.occurrences.push((index + 1, captures));
                        return Some(after(index + 1, false));
                    }
                    search.record_misses(frame.at.pattern_idx, passed);
                }
            }
            Choice::Node { node, field } => {
                // Give back the last occurrence of the run. Once the later
                // patterns have matched, a shorter run captures something new
                // only when they take the child that it gives back.
                frame.run_matched |= tail_matched;
                if tail_matched && let Some(run) = frame.run.take() {
                    search.record_matched_run(frame.prefix, frame.at.pattern_idx, run);
                }
                if let Some((end, _)) = frame.occurrences.pop() {
                    if !frame.run_matched {
                        search.record_failed_occurrence(frame.at.pattern_idx, end - 1);
                    }
                    if frame.run_matched && pattern_idx >= search.capture_free_from {
                        frame.occurrences.clear();
                    }
                    // Many terms can each start with a long run and settle
                    // on a short one. Do not keep all of that storage.
                    let kept = frame.occurrences.len();
                    if kept <= frame.occurrences.capacity() / 4 {
                        frame.occurrences.shrink_to(kept * 2);
                    }
                    if !frame.occurrences.is_empty() {
                        return Some(Continuation {
                            takes_next: frame.run_matched,
                            ..after(end - 1, false)
                        });
                    }
                }
                if !frame.run_matched
                    && let Some(run) = frame.run.take()
                {
                    // So does every start inside the run.
                    search.record_misses(frame.at.pattern_idx, frame.searched_from..run.end);
                }
                frame.run_matched = false;
                // Tree-sitter keeps the first run that matches. A later run
                // starts only if every earlier one fails.
                while frame.occurrences.is_empty() && !frame.matched {
                    // Later starts inside the same contiguous run have a subset
                    // of these endpoints. The tail does not inspect prior captures.
                    // Likewise, an endpoint beyond the unanchored search limit was
                    // already tried by starting at its final occurrence.
                    let Some((start, _)) = self.next_candidate(frame, parent, search) else {
                        break;
                    };
                    if search.run_has_matched(frame.prefix, frame.at.pattern_idx, start) {
                        // Everything this run leads to was already found.
                        frame.matched = true;
                        break;
                    }
                    frame.occurrences = self.repeated_run(
                        node,
                        field,
                        parent,
                        start..frame.limit,
                        frame.at.pattern_idx,
                        search,
                    );
                    if let Some(&(end, _)) = frame.occurrences.last() {
                        frame.run = Some(start..end);
                    } else {
                        let passed = frame.searched_from..start + 1;
                        search.record_misses(frame.at.pattern_idx, passed);
                    }
                }
                if let Some(&(end, _)) = frame.occurrences.last() {
                    return Some(after(end, false));
                }
            }
        }
        if frame.matched && pattern_idx >= search.capture_free_from {
            // Without this child the match only captures less.
            return None;
        }
        // Try every nonempty start before taking the empty branch at the
        // original position. Otherwise a leading delimiter wins immediately
        // and can even move an anchor past a sibling.
        std::mem::take(&mut frame.may_skip).then(|| {
            frame.occurrences.clear();
            Continuation {
                takes_next: frame.at.takes_next,
                ..after(frame.at.node_idx, frame.at.anchored_next)
            }
        })
    }

    /// The children that the repeated capture at `pattern_idx` takes first when
    /// it searches `among`. Empty when the pattern there is something else.
    fn first_captured_run<'s, V>(
        &self,
        pattern_children: &[PatternChild],
        pattern_idx: usize,
        parent: Siblings<'_, V>,
        among: Range<usize>,
        search: &mut ChildSearch<'_>,
    ) -> Range<usize>
    where
        V: ViewNode<'s>,
    {
        let next = pattern_children.get(pattern_idx);
        let Some((next, node)) = next.and_then(|next| Some((next, child_node(next)?))) else {
            return 0..0;
        };
        if !search.has_capture(pattern_idx)
            || !matches!(node.quantifier, Quantifier::Plus | Quantifier::Star)
        {
            return 0..0;
        }
        // Many earlier captures can lead to the same run. Search each gap once.
        let Range { start: from, end } = among;
        if let Some(Some((searched_from, run))) = search.first_runs.get(pattern_idx)
            && (*searched_from..run.end).contains(&from)
        {
            return run.start.max(from)..run.end;
        }
        let mut run: Option<Range<usize>> = None;
        for index in from..end {
            if !search.visit() {
                return 0..0;
            }
            let Some(child) = parent.child(index) else {
                break;
            };
            if search.consumed.contains(&index) || self.passes_over(child, &search.named) {
                continue;
            }
            let field_fits = match next {
                PatternChild::Field { name, .. } => child.field_name() == Some(name.as_str()),
                _ => true,
            };
            let fits = field_fits
                && !self
                    .node_matches(node, Quantifier::One, child, search.limit, true)
                    .is_empty();
            match &mut run {
                Some(run) if fits => run.end = index + 1,
                Some(_) => break,
                None if fits => run = Some(index..index + 1),
                None => {}
            }
        }
        let run = run.unwrap_or(end..end);
        if !search.first_only
            && let Some(known) = search.first_runs.get_mut(pattern_idx)
        {
            *known = Some((from, run.clone()));
        }
        run
    }

    fn anchor_satisfied<'s, V>(
        &self,
        pattern_children: &[PatternChild],
        pattern_idx: usize,
        parent: Siblings<'_, V>,
        node_idx: usize,
        search: &ChildSearch<'_>,
    ) -> bool
    where
        V: ViewNode<'s>,
    {
        let ignorable = |index: usize| {
            search.consumed.contains(&index)
                || parent.child(index).is_some_and(|child| {
                    self.passes_over(child, &search.named) || child.shown_named() == Some(false)
                })
        };
        if pattern_idx == 0 {
            (0..node_idx).all(ignorable)
        } else if pattern_idx + 1 == pattern_children.len() {
            (node_idx..parent.child_count()).all(ignorable)
        } else {
            true
        }
    }

    /// Take the frame's next node child that its pattern may use.
    ///
    /// Open frames can number as many as the siblings, so each one keeps a
    /// cursor rather than a list of the children it has left.
    fn next_candidate<'s, V>(
        &self,
        frame: &mut SequenceFrame<'_, '_, V>,
        parent: Siblings<'_, V>,
        search: &ChildSearch<'_>,
    ) -> Option<(usize, V)>
    where
        V: ViewNode<'s>,
    {
        if !frame.at.anchored_next
            && let Some(misses) = search.misses.get(frame.at.pattern_idx)
            && let Some(end) = misses.end_of(frame.candidates.start)
        {
            frame.candidates.start = end.min(frame.candidates.end);
        }
        frame.searched_from = frame.candidates.start;
        while let Some(index) = frame.candidates.next() {
            if !search.visit() {
                return None;
            }
            let Some(child) = parent.child(index) else {
                continue;
            };
            if search.consumed.contains(&index) || self.passes_over(child, &search.named) {
                continue;
            }
            // Anchors constrain named siblings. Keep punctuation available
            // for explicit literals, but never search past a named sibling.
            // A legacy view without metadata retains strict adjacency.
            if frame.strict || frame.at.anchored_next && child.shown_named() != Some(false) {
                frame.candidates.end = frame.candidates.start;
            }
            return Some((index, child));
        }
        None
    }

    fn repeated_run<'s, V>(
        &self,
        pattern: &PatternNode,
        field_name: Option<&str>,
        parent: Siblings<'_, V>,
        range: Range<usize>,
        pattern_idx: usize,
        search: &ChildSearch<'_>,
    ) -> Vec<(usize, MatchState<V>)>
    where
        V: ViewNode<'s>,
    {
        // Keep one delta per occurrence, never a copy of the whole prefix.
        let mut run = Vec::new();
        for index in range {
            if !search.visit() {
                break;
            }
            if search.occurrence_has_failed(pattern_idx, index) {
                break;
            }
            let Some(child) = parent.child(index) else {
                break;
            };
            if search.consumed.contains(&index) || self.passes_over(child, &search.named) {
                continue;
            }
            if field_name.is_some_and(|name| child.field_name() != Some(name)) {
                break;
            }
            // Combining every way of every occurrence would grow
            // exponentially, so each one keeps the first.
            let ways = self.node_matches(pattern, Quantifier::One, child, search.limit, true);
            let Some(delta) = ways.into_iter().next() else {
                break;
            };
            run.push((index + 1, delta));
        }
        run
    }
}

/// The kinds that a list of child patterns names, also in `[...]`.
pub(super) fn named_kinds(patterns: &[PatternChild]) -> Vec<SymbolId> {
    patterns
        .iter()
        .filter_map(child_node)
        .flat_map(PatternNode::branches)
        .filter_map(|branch| match branch {
            Branch::Node(_, node) if matches!(node.test, NodeTest::Kind) => Some(node.symbol),
            _ => None,
        })
        .collect()
}

/// Iterator over query matches
pub struct QueryMatches<'a> {
    #[allow(dead_code)]
    matcher: QueryMatcher<'a>,
    #[allow(dead_code)]
    root: &'a ParseNode,
    #[allow(dead_code)]
    pattern_index: usize,
    matches: std::vec::IntoIter<QueryMatch>,
}

impl<'a> QueryMatches<'a> {
    /// Create a new query matches iterator
    pub fn new(
        query: &'a Query,
        root: &'a ParseNode,
        source: &'a str,
        symbol_metadata: &'a [SymbolMetadata],
    ) -> Self {
        let matcher = QueryMatcher::new(query, source, symbol_metadata);
        let matches = matcher.matches(root);
        QueryMatches {
            matcher,
            root,
            pattern_index: 0,
            matches: matches.into_iter(),
        }
    }
}

impl<'a> Iterator for QueryMatches<'a> {
    type Item = QueryMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.matches.next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::compile_query;
    use adze_glr_core::SymbolMetadata;
    use adze_ir::{Grammar, SymbolId, Token, TokenPattern};

    fn make_node(symbol: u16, start: usize, end: usize) -> ParseNode {
        let symbol_id = SymbolId(symbol);
        ParseNode {
            symbol: symbol_id,
            symbol_id,
            children: vec![],
            start_byte: start,
            end_byte: end,
            field_name: None,
            alias_symbol_id: None,
        }
    }

    fn make_field_node(symbol: u16, start: usize, end: usize, field_name: &str) -> ParseNode {
        let mut node = make_node(symbol, start, end);
        node.field_name = Some(field_name.to_string());
        node
    }

    fn make_root(children: Vec<ParseNode>, end_byte: usize) -> ParseNode {
        ParseNode {
            symbol: SymbolId(0),
            symbol_id: SymbolId(0),
            children,
            start_byte: 0,
            end_byte,
            field_name: None,
            alias_symbol_id: None,
        }
    }

    fn create_test_grammar() -> Grammar {
        let mut grammar = Grammar::new("test".to_string());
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
        grammar.tokens.insert(
            SymbolId(3),
            Token {
                name: "operator".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar
    }

    fn test_symbol_metadata() -> Vec<SymbolMetadata> {
        vec![
            SymbolMetadata {
                name: "root".to_string(),
                is_visible: true,
                is_named: true,
                is_supertype: false,
                is_terminal: false,
                is_extra: false,
                is_fragile: false,
                symbol_id: SymbolId(0),
            },
            SymbolMetadata {
                name: "identifier".to_string(),
                is_visible: true,
                is_named: true,
                is_supertype: false,
                is_terminal: true,
                is_extra: false,
                is_fragile: false,
                symbol_id: SymbolId(1),
            },
            SymbolMetadata {
                name: "number".to_string(),
                is_visible: true,
                is_named: true,
                is_supertype: false,
                is_terminal: true,
                is_extra: false,
                is_fragile: false,
                symbol_id: SymbolId(2),
            },
            SymbolMetadata {
                name: "operator".to_string(),
                is_visible: true,
                is_named: true,
                is_supertype: false,
                is_terminal: true,
                is_extra: false,
                is_fragile: false,
                symbol_id: SymbolId(3),
            },
        ]
    }

    fn query_with_root(root: PatternNode) -> Query {
        let mut capture_names = HashMap::new();
        capture_names.insert("node".to_string(), 0);

        Query {
            source: String::new(),
            patterns: vec![Pattern {
                root,
                predicates: Vec::new(),
                start_byte: 0,
            }],
            capture_names,
            property_settings: Vec::new(),
            property_predicates: Vec::new(),
            subtype_targets: HashMap::new(),
            schema_identity: None,
            kind_names: std::collections::BTreeMap::new(),
        }
    }

    fn literal_child_query(literal: &str) -> Query {
        let mut root = PatternNode::new(SymbolId(0), true);
        root.add_child(PatternChild::Token(literal.to_string()));

        Query {
            source: String::new(),
            patterns: vec![Pattern {
                root,
                predicates: Vec::new(),
                start_byte: 0,
            }],
            capture_names: HashMap::new(),
            property_settings: Vec::new(),
            property_predicates: Vec::new(),
            subtype_targets: HashMap::new(),
            schema_identity: None,
            kind_names: std::collections::BTreeMap::new(),
        }
    }

    fn repeated_child_query(
        repeated_symbol: u16,
        quantifier: Quantifier,
        tail_symbol: u16,
    ) -> Query {
        let mut root = PatternNode::new(SymbolId(0), true);
        root.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(repeated_symbol), true).with_quantifier(quantifier),
        ));
        root.add_child(PatternChild::Node(PatternNode::new(
            SymbolId(tail_symbol),
            true,
        )));

        Query {
            source: String::new(),
            patterns: vec![Pattern {
                root,
                predicates: Vec::new(),
                start_byte: 0,
            }],
            capture_names: HashMap::new(),
            property_settings: Vec::new(),
            property_predicates: Vec::new(),
            subtype_targets: HashMap::new(),
            schema_identity: None,
            kind_names: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn test_predicate_matching() {
        // Create a simple query with predicates
        let query_str = r#"
            (identifier @name)
            (#eq? @name "test")
        "#;

        let grammar = create_test_grammar();
        let query = compile_query(query_str, &grammar).unwrap();

        // Create test tree
        let source = "test other test";
        let symbol_id = SymbolId(0);
        let root = ParseNode {
            symbol: symbol_id,
            symbol_id,
            children: vec![
                make_node(1, 0, 4),   // "test"
                make_node(1, 5, 10),  // "other"
                make_node(1, 11, 15), // "test"
            ],
            start_byte: 0,
            end_byte: 15,
            field_name: None,
            alias_symbol_id: None,
        };

        // Match with predicates
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        // Should match only the "test" identifiers
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[1].captures[0].node.start_byte, 11);
    }

    #[test]
    fn test_query_without_predicates() {
        // Test that queries work without predicates as well
        let query_str = "(identifier @name)";

        let grammar = create_test_grammar();
        let query = compile_query(query_str, &grammar).unwrap();

        // Create test tree with three identifiers
        let source = "foo bar baz";
        let root = ParseNode {
            symbol: SymbolId(0),
            symbol_id: SymbolId(0),
            children: vec![
                make_node(1, 0, 3),  // "foo"
                make_node(1, 4, 7),  // "bar"
                make_node(1, 8, 11), // "baz"
            ],
            start_byte: 0,
            end_byte: 11,
            field_name: None,
            alias_symbol_id: None,
        };

        // Match without predicates - should match all identifiers
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[1].captures[0].node.start_byte, 4);
        assert_eq!(matches[2].captures[0].node.start_byte, 8);
    }

    #[test]
    fn test_empty_query_result() {
        // Test a query that doesn't match anything
        let query_str = r#"
            (identifier @name)
            (#eq? @name "nonexistent")
        "#;

        let grammar = create_test_grammar();
        let query = compile_query(query_str, &grammar).unwrap();

        let source = "test other test";
        let root = ParseNode {
            symbol: SymbolId(0),
            symbol_id: SymbolId(0),
            children: vec![
                make_node(1, 0, 4),   // "test"
                make_node(1, 5, 10),  // "other"
                make_node(1, 11, 15), // "test"
            ],
            start_byte: 0,
            end_byte: 15,
            field_name: None,
            alias_symbol_id: None,
        };

        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        // Should not match anything
        assert_eq!(matches.len(), 0);
    }

    #[test]
    fn test_public_matcher_not_eq_invalid_range_fails_closed() {
        let grammar = create_test_grammar();
        let query = compile_query(
            r#"(identifier) @name (#not-eq? @name "different")"#,
            &grammar,
        )
        .unwrap();
        let metadata = test_symbol_metadata();

        // Out-of-bounds range 0..2 on source "a" must not become a match.
        let root = make_node(1, 0, 2);
        let matcher = QueryMatcher::new(&query, "a", &metadata);
        assert!(matcher.matches(&root).is_empty());

        // The same predicate on a valid range is a positive match.
        let root = make_node(1, 0, 2);
        let matcher = QueryMatcher::new(&query, "ab", &metadata);
        let matches = matcher.matches(&root);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[0].captures[0].node.end_byte, 2);

        // A regex through the public matcher: `a|ab` on "ab".
        let query =
            compile_query(r#"(identifier) @name (#match? @name "a|ab")"#, &grammar).unwrap();
        let matcher = QueryMatcher::new(&query, "ab", &metadata);
        assert_eq!(matcher.matches(&make_node(1, 0, 2)).len(), 1);
    }

    #[test]
    fn test_public_matcher_invalid_ranges_and_regex_fail_closed() {
        let grammar = create_test_grammar();
        let metadata = test_symbol_metadata();
        let not_eq = compile_query(
            r#"(identifier) @name (#not-eq? @name "different")"#,
            &grammar,
        )
        .unwrap();

        // Reversed range 2..1 on "ab" must not become a match.
        let matcher = QueryMatcher::new(&not_eq, "ab", &metadata);
        assert!(matcher.matches(&make_node(1, 2, 1)).is_empty());

        // Non-UTF-8-boundary range 0..1 on "λ" (2 bytes) must not match.
        let matcher = QueryMatcher::new(&not_eq, "λ", &metadata);
        assert!(matcher.matches(&make_node(1, 0, 1)).is_empty());

        // #not-match? on an invalid range also fails closed.
        let not_match =
            compile_query(r#"(identifier) @name (#not-match? @name "z+")"#, &grammar).unwrap();
        let matcher = QueryMatcher::new(&not_match, "ab", &metadata);
        assert!(matcher.matches(&make_node(1, 0, 3)).is_empty());
        // ...while a valid non-matching range still matches.
        let matcher = QueryMatcher::new(&not_match, "ab", &metadata);
        assert_eq!(matcher.matches(&make_node(1, 0, 2)).len(), 1);

        // Manually constructed invalid regex cannot produce a match.
        let root = PatternNode::new(SymbolId(1), true).with_capture(0);
        let mut capture_names = HashMap::new();
        capture_names.insert("name".to_string(), 0);
        let query = Query {
            source: String::new(),
            patterns: vec![Pattern {
                root,
                predicates: vec![Predicate::Match {
                    capture: 0,
                    regex: "[".to_string(),
                }],
                start_byte: 0,
            }],
            capture_names,
            property_settings: Vec::new(),
            property_predicates: Vec::new(),
            subtype_targets: HashMap::new(),
            schema_identity: None,
            kind_names: std::collections::BTreeMap::new(),
        };
        let matcher = QueryMatcher::new(&query, "ab", &metadata);
        assert!(matcher.matches(&make_node(1, 0, 2)).is_empty());
    }

    #[test]
    fn test_matches_with_options_byte_range_keeps_overlapping_capture() {
        let query = query_with_root(PatternNode::new(SymbolId(2), true).with_capture(0));
        let root = make_root(
            vec![make_node(2, 0, 1), make_node(3, 1, 2), make_node(2, 3, 5)],
            5,
        );
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, "a+bcd", &metadata);

        let in_range = 3..5;
        let matches = matcher.matches_with_options(&root, Some(&in_range), false);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 3);
        assert_eq!(matches[0].captures[0].node.end_byte, 5);

        // A range disjoint from every node prunes the whole subtree.
        let disjoint = 10..20;
        assert!(
            matcher
                .matches_with_options(&root, Some(&disjoint), false)
                .is_empty()
        );
    }

    #[test]
    fn test_matches_with_options_byte_range_parent_root_outside_range_keeps_capture_match() {
        let mut root_pattern = PatternNode::new(SymbolId(0), true);
        root_pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(root_pattern);
        let root = make_root(vec![make_node(1, 3, 5)], 5);
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, "abcde", &metadata);

        // Parent root 0..5 extends outside the range, but the capture
        // overlaps it, so the match is kept (legacy overlap rule).
        let overlapping = 3..5;
        let matches = matcher.matches_with_options(&root, Some(&overlapping), false);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 3);
        assert_eq!(matches[0].captures[0].node.end_byte, 5);

        // Control: a range overlapping only the parent root drops the match
        // because no capture overlaps it.
        let root_only_range = 0..1;
        assert!(
            matcher
                .matches_with_options(&root, Some(&root_only_range), false)
                .is_empty()
        );
    }

    #[test]
    fn test_matches_with_options_root_only_matches_only_at_root() {
        let tree = make_root(
            vec![make_node(2, 0, 1), make_node(3, 1, 2), make_node(2, 3, 5)],
            5,
        );
        let metadata = test_symbol_metadata();

        // A pattern matching only children is suppressed under root-only.
        let child_query = query_with_root(PatternNode::new(SymbolId(2), true).with_capture(0));
        let child_matcher = QueryMatcher::new(&child_query, "a+bcd", &metadata);
        assert!(
            child_matcher
                .matches_with_options(&tree, None, true)
                .is_empty()
        );
        // Teeth: without root-only the same query matches twice.
        assert_eq!(
            child_matcher.matches_with_options(&tree, None, false).len(),
            2
        );

        // A pattern matching the root itself still matches under root-only.
        let root_query = query_with_root(PatternNode::new(SymbolId(0), true).with_capture(0));
        let root_matcher = QueryMatcher::new(&root_query, "a+bcd", &metadata);
        let matches = root_matcher.matches_with_options(&tree, None, true);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[0].captures[0].node.end_byte, 5);
    }

    #[test]
    fn test_source_free_named_wildcard_returns_no_match() {
        let root = make_root(vec![make_node(1, 0, 1)], 1);
        let query = |test| query_with_root(PatternNode::matching(test));
        let named = query(NodeTest::AnyNamed);
        let any = query(NodeTest::Any);

        assert!(QueryMatcher::source_free(&named).matches(&root).is_empty());
        assert_eq!(QueryMatcher::source_free(&any).matches(&root).len(), 2);

        // Positive control: metadata tells the named root from its token.
        let mut metadata = test_symbol_metadata();
        metadata[1].is_named = false;
        let matcher = QueryMatcher::new(&named, "+", &metadata);
        assert_eq!(matcher.matches(&root).len(), 1);
    }

    #[test]
    fn test_source_free_literal_token_returns_no_match() {
        let query = literal_child_query("+");
        let root = make_root(vec![make_node(1, 0, 1)], 1);

        assert!(
            QueryMatcher::source_free(&query).matches(&root).is_empty(),
            "literal text is unavailable without source"
        );

        // Positive control: the same shape matches once source is attached.
        let mut metadata = test_symbol_metadata();
        metadata[1].is_named = false;
        let matcher = QueryMatcher::new(&query, "+", &metadata);
        assert_eq!(matcher.matches(&root).len(), 1);
    }

    #[test]
    fn test_source_free_text_predicates_fail_closed_including_negation() {
        let leaf = make_node(1, 0, 2);
        let cases: Vec<(&str, Predicate)> = vec![
            (
                "eq",
                Predicate::Eq {
                    capture1: 0,
                    capture2: None,
                    value: Some("ab".to_string()),
                },
            ),
            (
                "not-eq",
                Predicate::NotEq {
                    capture1: 0,
                    capture2: None,
                    value: Some("different".to_string()),
                },
            ),
            (
                "match",
                Predicate::Match {
                    capture: 0,
                    regex: "a+".to_string(),
                },
            ),
            (
                "not-match",
                Predicate::NotMatch {
                    capture: 0,
                    regex: "z+".to_string(),
                },
            ),
            (
                "any-of",
                Predicate::AnyOf {
                    capture: 0,
                    values: vec!["ab".to_string(), "cd".to_string()],
                },
            ),
        ];
        for (name, predicate) in cases {
            let mut query = query_with_root(PatternNode::new(SymbolId(1), true).with_capture(0));
            query.patterns[0].predicates.push(predicate);
            assert!(
                QueryMatcher::source_free(&query).matches(&leaf).is_empty(),
                "{name} must fail closed without source text"
            );
        }

        // Capture-to-capture comparisons are unavailable without text too:
        // equal spans are not proof of equal text.
        let mut pair = PatternNode::new(SymbolId(0), true);
        pair.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pair.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(1),
        ));
        let pair_tree = make_root(vec![make_node(1, 0, 1), make_node(1, 1, 2)], 2);
        for predicate in [
            Predicate::Eq {
                capture1: 0,
                capture2: Some(1),
                value: None,
            },
            Predicate::NotEq {
                capture1: 0,
                capture2: Some(1),
                value: None,
            },
        ] {
            let mut query = query_with_root(pair.clone());
            query.patterns[0].predicates.push(predicate);
            assert!(
                QueryMatcher::source_free(&query)
                    .matches(&pair_tree)
                    .is_empty(),
                "capture-to-capture must fail closed without source text"
            );
        }

        // Positive controls: with source text the same predicates resolve.
        let metadata = test_symbol_metadata();
        let controls: Vec<(Predicate, usize)> = vec![
            (
                Predicate::Eq {
                    capture1: 0,
                    capture2: None,
                    value: Some("ab".to_string()),
                },
                1,
            ),
            (
                Predicate::NotEq {
                    capture1: 0,
                    capture2: None,
                    value: Some("different".to_string()),
                },
                1,
            ),
            (
                Predicate::NotMatch {
                    capture: 0,
                    regex: "z+".to_string(),
                },
                1,
            ),
        ];
        for (predicate, expected) in controls {
            let mut query = query_with_root(PatternNode::new(SymbolId(1), true).with_capture(0));
            query.patterns[0].predicates.push(predicate);
            let matcher = QueryMatcher::new(&query, "ab", &metadata);
            assert_eq!(matcher.matches(&leaf).len(), expected);
        }
    }

    #[test]
    fn test_field_constraint_matches_named_field_child() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_field(
            "left".to_string(),
            PatternNode::new(SymbolId(1), true).with_capture(0),
        );
        let query = query_with_root(pattern);
        let root = make_root(
            vec![
                make_field_node(2, 0, 1, "right"),
                make_field_node(1, 2, 3, "left"),
            ],
            3,
        );
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "1 a", &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 2);
    }

    #[test]
    fn test_field_constraint_rejects_missing_or_wrong_field() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_field(
            "left".to_string(),
            PatternNode::new(SymbolId(1), true).with_capture(0),
        );
        let query = query_with_root(pattern);
        let root = make_root(vec![make_field_node(1, 0, 1, "right")], 1);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "a", &metadata);
        let matches = matcher.matches(&root);

        assert!(matches.is_empty());
    }

    #[test]
    fn test_field_child_interleaving_order_is_enforced() {
        // Pattern: unfielded identifier, then field `value`, then identifier.
        // Tree has the field child before the identifiers, so the written
        // sequence cannot match in child order.
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_field(
            "value".to_string(),
            PatternNode::new(SymbolId(2), true).with_capture(0),
        );
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);
        let root = make_root(
            vec![
                make_field_node(2, 0, 1, "value"),
                make_node(1, 2, 3),
                make_node(1, 4, 5),
            ],
            5,
        );
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, "1 a b", &metadata);
        assert!(matcher.matches(&root).is_empty());
    }

    #[test]
    fn test_field_child_interleaving_in_order_matches_in_sequence() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_field(
            "value".to_string(),
            PatternNode::new(SymbolId(2), true).with_capture(0),
        );
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);
        let root = make_root(
            vec![
                make_node(1, 0, 1),
                make_field_node(2, 2, 3, "value"),
                make_node(1, 4, 5),
            ],
            5,
        );
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, "a 1 b", &metadata);
        let matches = matcher.matches(&root);
        assert_eq!(matches.len(), 1);
        let starts: Vec<usize> = matches[0]
            .captures
            .iter()
            .map(|capture| capture.node.start_byte)
            .collect();
        assert_eq!(starts, [0, 2, 4]);
    }

    #[test]
    fn test_optional_field_child_can_be_skipped_in_sequence() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_field(
            "value".to_string(),
            PatternNode::new(SymbolId(2), true)
                .with_capture(0)
                .with_quantifier(Quantifier::Optional),
        );
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);
        let root = make_root(vec![make_node(1, 0, 1), make_node(1, 2, 3)], 3);
        let metadata = test_symbol_metadata();
        let matcher = QueryMatcher::new(&query, "a b", &metadata);
        let matches = matcher.matches(&root);
        assert_eq!(matches.len(), 1);
        let starts: Vec<usize> = matches[0]
            .captures
            .iter()
            .map(|capture| capture.node.start_byte)
            .collect();
        assert_eq!(starts, [0, 2]);
    }

    #[test]
    fn test_child_pattern_matches_subsequence_without_anchor() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);
        let root = make_root(vec![make_node(2, 0, 1), make_node(1, 2, 3)], 3);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "1 a", &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 2);
    }

    #[test]
    fn test_first_child_anchor_requires_first_matching_child() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Anchor);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);
        let root = make_root(vec![make_node(2, 0, 1), make_node(1, 2, 3)], 3);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "1 a", &metadata);
        let matches = matcher.matches(&root);

        assert!(matches.is_empty());
    }

    #[test]
    fn test_last_child_anchor_requires_last_matching_child() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Anchor);
        let query = query_with_root(pattern);
        let root = make_root(vec![make_node(2, 0, 1), make_node(1, 2, 3)], 3);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "1 a", &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 2);
    }

    #[test]
    fn test_adjacent_anchor_requires_next_sibling_match() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Anchor);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(3), true).with_capture(1),
        ));
        let query = query_with_root(pattern);
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(2, 1, 2), make_node(3, 2, 3)],
            3,
        );
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "a1+", &metadata);
        let matches = matcher.matches(&root);

        assert!(matches.is_empty());
    }

    #[test]
    fn test_adjacent_anchor_matches_adjacent_siblings() {
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Anchor);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(3), true).with_capture(1),
        ));
        let query = query_with_root(pattern);
        let root = make_root(vec![make_node(1, 0, 1), make_node(3, 1, 2)], 2);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, "a+", &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[0].captures[1].node.start_byte, 1);
    }

    #[test]
    fn test_literal_child_when_text_matches_returns_match() {
        let source = "+";
        let root = make_root(vec![make_node(1, 0, 1)], source.len());
        let query = literal_child_query("+");
        let mut metadata = test_symbol_metadata();
        let count = |metadata: &[SymbolMetadata]| {
            let matcher = QueryMatcher::new(&query, source, metadata);
            matcher.matches(&root).len()
        };

        // `"get"` is a keyword, not a name that is spelled the same.
        assert_eq!(count(&metadata), 0);
        metadata[1].is_named = false;
        assert_eq!(count(&metadata), 1);
    }

    #[test]
    fn literal_child_requires_terminal_metadata() {
        let source = "+";
        let root = make_root(vec![make_node(1, 0, 1)], source.len());
        let query = literal_child_query("+");
        let mut metadata = test_symbol_metadata();
        metadata[1].is_named = false;
        metadata[1].is_terminal = false;
        for symbols in [metadata.as_slice(), &[]] {
            let matcher = QueryMatcher::new(&query, source, symbols);
            assert!(matcher.matches(&root).is_empty());
        }
    }

    #[test]
    fn test_literal_child_when_text_differs_returns_no_match() {
        let source = "-";
        let root = make_root(vec![make_node(1, 0, 1)], source.len());
        let query = literal_child_query("+");
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert!(matches.is_empty());
    }

    #[test]
    fn test_plus_child_quantifier_when_followed_by_tail_consumes_repeated_nodes() {
        let source = "aab";
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(1, 1, 2), make_node(2, 2, 3)],
            source.len(),
        );
        let query = repeated_child_query(1, Quantifier::Plus, 2);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
    }

    #[test]
    fn test_star_child_quantifier_when_followed_by_tail_allows_zero_matches() {
        let source = "b";
        let root = make_root(vec![make_node(2, 0, 1)], source.len());
        let query = repeated_child_query(1, Quantifier::Star, 2);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
    }

    #[test]
    fn test_repeated_capture_returns_every_occurrence_in_order() {
        // Same capture name on two siblings with identical text: occurrences
        // stay distinct by identity, not text.
        let source = "aa aa";
        let root = make_root(vec![make_node(1, 0, 2), make_node(1, 3, 5)], source.len());
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1, "one match, not one per occurrence");
        assert_eq!(matches[0].captures.len(), 2, "both occurrences retained");
        assert_eq!(matches[0].captures[0].index, 0);
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[0].captures[1].index, 0);
        assert_eq!(matches[0].captures[1].node.start_byte, 3);
    }

    #[test]
    fn test_plus_quantifier_captures_every_repetition() {
        let source = "aab";
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(1, 1, 2), make_node(2, 2, 3)],
            source.len(),
        );
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true)
                .with_capture(0)
                .with_quantifier(Quantifier::Plus),
        ));
        pattern.add_child(PatternChild::Node(PatternNode::new(SymbolId(2), true)));
        let query = query_with_root(pattern);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert_eq!(
            matches[0].captures.len(),
            2,
            "Plus captures every repetition"
        );
        assert_eq!(matches[0].captures[0].node.start_byte, 0);
        assert_eq!(matches[0].captures[1].node.start_byte, 1);
    }

    #[test]
    fn test_repeated_capture_predicate_failing_first_occurrence_rejects() {
        // "cd ab": the FIRST occurrence fails (#match? @x "ab") while the
        // final occurrence passes. Universal semantics reject the match; a
        // last-occurrence-only inspection would wrongly accept it.
        let source = "cd ab";
        let mut repeated = PatternNode::new(SymbolId(0), true);
        repeated.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        repeated.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let mut query = query_with_root(repeated);
        query.patterns[0].predicates.push(Predicate::Match {
            capture: 0,
            regex: "ab".to_string(),
        });
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let root = make_root(vec![make_node(1, 0, 2), make_node(1, 3, 5)], source.len());
        assert!(
            matcher.matches(&root).is_empty(),
            "a failing nonfinal occurrence must not be hidden by a passing final one"
        );

        // Positive control: a predicate every occurrence satisfies keeps the
        // match with both occurrences in declared order.
        query.patterns[0].predicates = vec![Predicate::Match {
            capture: 0,
            regex: "ab|cd".to_string(),
        }];
        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 2);
        assert_eq!(
            matches[0]
                .captures
                .iter()
                .map(|capture| capture.node.start_byte..capture.node.end_byte)
                .collect::<Vec<_>>(),
            vec![0..2, 3..5]
        );
        assert_eq!(&source[0..2], "cd");
        assert_eq!(&source[3..5], "ab");
    }

    #[test]
    fn test_backtrack_returns_only_the_accepted_match_captures() {
        // (identifier @x) . (number): the anchor forces adjacency, so the
        // plausible first identifier fails and only the accepted second
        // attempt is captured.
        let source = "aab";
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(1, 1, 2), make_node(2, 2, 3)],
            source.len(),
        );
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Anchor);
        pattern.add_child(PatternChild::Node(PatternNode::new(SymbolId(2), true)));
        let query = query_with_root(pattern);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert_eq!(
            matches[0].captures.len(),
            1,
            "no residue from the failed attempt"
        );
        assert_eq!(matches[0].captures[0].index, 0);
        assert_eq!(matches[0].captures[0].node.start_byte, 1);
    }

    #[test]
    fn test_star_zero_occurrences_contributes_no_capture() {
        // (identifier @x)* matches zero times before the tail number: the
        // match succeeds with no speculative capture.
        let source = "b";
        let root = make_root(vec![make_node(2, 0, 1)], source.len());
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true)
                .with_capture(0)
                .with_quantifier(Quantifier::Star),
        ));
        pattern.add_child(PatternChild::Node(PatternNode::new(SymbolId(2), true)));
        let query = query_with_root(pattern);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert!(
            matches[0].captures.is_empty(),
            "zero-occurrence Star success contributes no speculative capture"
        );
    }

    #[test]
    fn test_failed_optional_leaves_no_capture_residue() {
        // Field-nested optional: (B @b ...)? matches the left child and
        // captures it, then fails its required child. The failed attempt
        // must vanish while the overall match still succeeds.
        let source = "x";
        let mut a = make_node(1, 0, 1);
        a.children = vec![make_field_node(2, 0, 1, "left")];
        let root = make_root(vec![a], source.len());
        let mut optional = PatternNode::new(SymbolId(2), true).with_capture(0);
        optional.quantifier = Quantifier::Optional;
        optional.add_child(PatternChild::Node(PatternNode::new(SymbolId(3), true)));
        let mut a_pattern = PatternNode::new(SymbolId(1), true);
        a_pattern.fields.insert("left".to_string(), optional);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(a_pattern));
        let query = query_with_root(pattern);
        let metadata = test_symbol_metadata();

        let matcher = QueryMatcher::new(&query, source, &metadata);
        let matches = matcher.matches(&root);

        assert_eq!(matches.len(), 1);
        assert!(
            matches[0].captures.is_empty(),
            "failed optional contributes no speculative capture"
        );
    }

    #[cfg(feature = "query")]
    fn doc_fixture(source: &str, root: ParseNode) -> AdzeDocument {
        doc_fixture_with_fields(source, root, &[])
    }

    #[cfg(feature = "query")]
    fn doc_fixture_with_fields(source: &str, root: ParseNode, fields: &[&str]) -> AdzeDocument {
        use adze_glr_core::ParseTable;
        use adze_ir::Grammar;

        let grammar = Grammar::new("doc-fixture".to_string());
        // Flat field names resolve through the table's field list, mirroring
        // how real parse tables carry generated field names.
        let table = ParseTable {
            field_names: fields.iter().map(ToString::to_string).collect(),
            ..ParseTable::default()
        };
        AdzeDocument::from_parse_result(source, root, 0, "doc-fixture", &grammar, &table)
    }

    #[cfg(feature = "query")]
    fn document_ranges(document: &AdzeDocument, ids: &[NodeId]) -> Vec<std::ops::Range<usize>> {
        ids.iter()
            .map(|id| {
                document
                    .syntax()
                    .node_record(*id)
                    .expect("captured id resolves")
                    .byte_range()
            })
            .collect()
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_agrees_with_recursive_matches() {
        // Same hand-built facts through both entries: (index, ranges) agree.
        let source = "aab";
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(1, 1, 2), make_node(2, 2, 3)],
            source.len(),
        );
        let document = doc_fixture(source, root.clone());
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Anchor);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(2), true).with_capture(1),
        ));
        let query = query_with_root(pattern);
        let metadata = test_symbol_metadata();

        let flat = QueryMatcher::new(&query, source, &[]).matches_document(&document);
        let recursive = QueryMatcher::new(&query, source, &metadata).matches(&root);

        assert_eq!(flat.len(), recursive.len());
        assert_eq!(flat.len(), 1, "agreement fixture must match");
        for (flat_match, recursive_match) in flat.iter().zip(recursive.iter()) {
            assert_eq!(flat_match.pattern_index, recursive_match.pattern_index);
            assert_eq!(flat_match.captures.len(), recursive_match.captures.len());
            let flat_ranges: Vec<std::ops::Range<usize>> = flat_match
                .captures
                .iter()
                .map(|capture| {
                    document
                        .syntax()
                        .node_record(capture.node_id)
                        .expect("captured id resolves")
                        .byte_range()
                })
                .collect();
            let recursive_ranges: Vec<std::ops::Range<usize>> = recursive_match
                .captures
                .iter()
                .map(|capture| capture.node.start_byte..capture.node.end_byte)
                .collect();
            // Index order is assertion order: compare per position.
            for (flat_capture, recursive_capture) in flat_match
                .captures
                .iter()
                .zip(recursive_match.captures.iter())
            {
                assert_eq!(flat_capture.index, recursive_capture.index);
            }
            assert_eq!(flat_ranges, recursive_ranges);
        }
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_returns_repeated_captures_in_order() {
        let source = "aa aa";
        let root = make_root(vec![make_node(1, 0, 2), make_node(1, 3, 5)], source.len());
        let document = doc_fixture(source, root);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let query = query_with_root(pattern);

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 2);
        assert_eq!(matches[0].captures[0].index, 0);
        assert_eq!(matches[0].captures[1].index, 0);
        let ids: Vec<NodeId> = matches[0].captures.iter().map(|c| c.node_id).collect();
        assert_eq!(document_ranges(&document, &ids), vec![0..2, 3..5]);
    }

    const LETTERS: [&str; 5] = ["r", "a", "b", "c", "x"];

    fn letter_grammar() -> Grammar {
        let mut grammar = Grammar::new("letters".to_string());
        for (id, name) in (0..).zip(LETTERS) {
            let token = Token {
                name: name.to_string(),
                pattern: TokenPattern::String(name.to_string()),
                fragile: false,
            };
            grammar.tokens.insert(SymbolId(id), token);
        }
        grammar
    }

    /// An `r` node with one child for each letter of `source`.
    fn letter_row(source: &str) -> ParseNode {
        let cells = source.char_indices().map(|(at, letter)| {
            let id = LETTERS.iter().position(|name| name.starts_with(letter));
            make_node(id.unwrap() as u16, at, at + 1)
        });
        make_root(cells.collect(), source.len())
    }

    /// Start bytes of the captures, for each match.
    fn starts(matches: &[QueryMatch]) -> Vec<Vec<usize>> {
        let starts =
            |found: &QueryMatch| found.captures.iter().map(|c| c.node.start_byte).collect();
        matches.iter().map(starts).collect()
    }

    fn run_with<'t>(
        query: &'t Query,
        source: &'t str,
        root: &'t ParseNode,
        limit: &MatchLimit,
    ) -> usize {
        let matcher = QueryMatcher::new(query, source, &[]);
        let view = ParsedView {
            node: root,
            field: None,
            source: Some(source),
            symbol_metadata: &SymbolLookup::Dense(&[]),
        };
        let mut matches = Vec::new();
        let options = MatchOptions::default();
        let nodes = Candidates::new(view, options);
        for (index, pattern) in query.patterns.iter().enumerate() {
            matcher.match_pattern(index, pattern, &nodes, options, &mut matches, limit);
        }
        matches.len()
    }

    #[test]
    fn a_long_row_is_not_searched_again_for_each_capture() {
        let grammar = letter_grammar();
        let n = if cfg!(miri) { 50 } else { 2_000 };
        let source = "a".repeat(n) + "b";
        let root = letter_row(&source);
        for (query, count) in [
            ("(r (a) @x (b))", n),
            ("(r (a) @x (b)? @y)", n),
            ("(r (a) @x (b)* @y)", n),
            ("(r (a) @x (c)? @y)", n),
            ("(r (a) @x (c)* @y)", n),
            ("(r (a) @x (c))", 0),
            ("(r (a) @x \"x\")", 0),
            ("(r (a) @x (a)* (b))", n),
            ("(r (a) @x (b)? (b)+ @y)", n),
            ("(r (a) @x (b) .)", n),
            ("(r (a) @x (a)* (b) .)", n),
            ("(r (a) (a) @x (a)* (b) .)", n - 1),
            ("(r (a) @x (a) .)", 0),
        ] {
            let compiled = compile_query(query, &grammar).unwrap();
            let limit = MatchLimit::new(MATCH_LIMIT);
            assert_eq!(
                run_with(&compiled, &source, &root, &limit),
                count,
                "{query}"
            );
            // Every visit fits in the share that grows with the row.
            assert_eq!(limit.visits_left.get(), VISIT_LIMIT, "{query}");
            assert_eq!(limit.waiting.get(), 0, "{query}");
        }
    }

    #[test]
    fn a_long_run_at_the_top_is_searched_once() {
        let grammar = letter_grammar();
        let n = if cfg!(miri) { 50 } else { 12_000 };
        let source = "a".repeat(n) + "b";
        let root = letter_row(&source);
        for (query, captures) in [("(a)+ @x", n), ("((a)* @x . (b) @y)", n + 1)] {
            let compiled = crate::query::compile_query_validated(query, &grammar).unwrap();
            let found = QueryMatcher::new(&compiled, &source, &[]).matches(&root);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].captures.len(), captures, "{query}");
        }
    }

    /// `c` ends a run, as a comma does in a list.
    #[test]
    fn an_optional_child_is_left_only_to_a_run_that_reaches_it() {
        let grammar = letter_grammar();
        for (query, source, expected) in [
            // The run from the start ends before `b`, so `b` can go first.
            ("(r (b)? [(a) (b)]+ @x)", "acbca", vec![vec![0], vec![4]]),
            ("(r (b)* [(a) (b)]+ @x)", "acbca", vec![vec![0], vec![4]]),
            // The run takes `b` itself.
            ("(r (b)? [(a) (b)]+ @x)", "abaca", vec![vec![0, 1, 2]]),
            ("(r (b)? [(a) (b)]+ @x)", "bcaca", vec![vec![0]]),
        ] {
            let compiled = compile_query(query, &grammar).unwrap();
            let root = letter_row(source);
            let found = QueryMatcher::new(&compiled, source, &[]).matches(&root);
            let mut found = starts(&found);
            found.sort();
            assert_eq!(found, expected, "{query} on {source}");
        }
        // An element of a repetition keeps one match, with the first run.
        let source = "acbca";
        let root = make_root(vec![letter_row(source)], source.len());
        let query = compile_query("(r (r (b)? [(a) (b)]+ @x)+)", &grammar).unwrap();
        let found = QueryMatcher::new(&query, source, &[]).matches(&root);
        assert_eq!(starts(&found), [[0]]);
    }

    #[test]
    fn a_later_start_can_have_another_first_run_before_an_anchor() {
        let grammar = letter_grammar();
        for (query, source, expected) in [
            ("(r (a)* (a)+ . (b) @x)", "aaabab", vec![vec![3], vec![5]]),
            ("(r (a) (a)+ . (b) @x)", "aabaaba", vec![vec![2], vec![5]]),
            (
                "(r (x) (b)? (b)+ . (a) @x)",
                "xbaaba",
                vec![vec![2], vec![5]],
            ),
        ] {
            let compiled = compile_query(query, &grammar).unwrap();
            let root = letter_row(source);
            let found = QueryMatcher::new(&compiled, source, &[]).matches(&root);
            let mut found = starts(&found);
            found.sort();
            assert_eq!(found, expected, "{query} on {source}");
        }
    }

    #[test]
    fn no_pattern_matches_at_a_node_that_is_left_out() {
        let grammar = letter_grammar();
        let source = "aabba";
        // One row inside another, with letters on both sides.
        let mut root = letter_row(source);
        let mut inner = letter_row("bb");
        for (child, at) in inner.children.iter_mut().zip(2..) {
            (child.start_byte, child.end_byte) = (at, at + 1);
        }
        (inner.start_byte, inner.end_byte) = (2, 4);
        root.children.splice(2..4, [inner]);
        let part = 1..3;
        let choices = [
            (None, false, true),
            (None, true, true),
            (Some(&part), false, false),
        ];
        let queries = [
            ("(a) @x", true),
            ("(r (b) @x) @r", true),
            ("[(a) (b)] @x", true),
            ("(a)? @x", true),
            ("(a)* @x", true),
            ("\"a\" @x", true),
            ("(ERROR) @x", true),
            ("((a) @x . (a) @y)", true),
            ("((a)? @x (b) @y)", true),
            ("((a)? @x (b)? @y)", false),
            ("[(a) (b)]? @x", false),
            ("(_) @x", false),
            ("[(a) (_)] @x", false),
        ];
        for (text, leaves_out) in queries {
            let query = compile_query(text, &grammar).unwrap();
            let matcher = QueryMatcher::new(&query, source, &[]);
            let pattern = &query.patterns[0].root;
            let view = ParsedView {
                node: &root,
                field: None,
                source: Some(source),
                symbol_metadata: &matcher.symbol_metadata,
            };
            for (byte_range, root_only, whole) in choices {
                let options = MatchOptions {
                    byte_range,
                    root_only,
                };
                let limit = MatchLimit::new(MATCH_LIMIT);
                let nodes = Candidates::new(view, options);
                let tried: Vec<_> = nodes
                    .of_pattern(&query, pattern, options)
                    .map(|(_, node)| std::ptr::from_ref(node.node))
                    .collect();
                let all = nodes.all();
                let others = all
                    .iter()
                    .filter(|it| !tried.contains(&std::ptr::from_ref(it.node)));
                for node in others {
                    let found = if matches!(pattern.test, NodeTest::Siblings) {
                        matcher.siblings_matches(pattern, *node, &limit)
                    } else {
                        matcher.node_matches(pattern, pattern.quantifier, *node, &limit, false)
                    };
                    assert!(found.is_empty(), "{text} {options:?} left out a match");
                }
                let order: Vec<_> = all.iter().map(|it| std::ptr::from_ref(it.node)).collect();
                let places = tried.iter().map(|it| order.iter().position(|at| at == it));
                assert!(places.is_sorted(), "{text} {options:?}");
                if whole && !root_only {
                    assert_eq!(tried.len() < all.len(), leaves_out, "{text}");
                }
            }
        }
    }

    #[test]
    fn a_search_that_visits_too_many_children_stops() {
        let grammar = letter_grammar();
        let n = if cfg!(miri) { 80 } else { 200 };
        let source = "a".repeat(n);
        let root = letter_row(&source);
        // Each `x` starts a run of its own up to the end.
        let query = compile_query("(r (a) @x . (a)* .)", &grammar).unwrap();
        let limit = MatchLimit::new(MATCH_LIMIT);
        assert_eq!(run_with(&query, &source, &root, &limit), n);
        assert_eq!(limit.exceeded.get(), None);
        limit.visits_left.set(100);
        assert_eq!(run_with(&query, &source, &root, &limit), 0);
        assert_eq!(limit.exceeded.get(), Some(VISIT_LIMIT));
    }

    #[test]
    fn a_pattern_at_the_limit_leaves_the_other_patterns_their_matches() {
        let grammar = letter_grammar();
        let source = "aaaaaaaaaa";
        let root = letter_row(source);
        let count = |query: &str, stop_at_limit: bool| {
            let query = compile_query(query, &grammar).unwrap();
            let mut matcher = QueryMatcher::new(&query, source, &[]);
            matcher.match_limit = 20;
            let view = ParsedView {
                node: &root,
                field: None,
                source: Some(source),
                symbol_metadata: &matcher.symbol_metadata,
            };
            let found =
                matcher.match_all_with_options(view, MatchOptions::default(), stop_at_limit);
            (found.matches.len(), found.stopped_at)
        };
        // 45 pairs do not fit in 20 captured nodes.
        for query in ["(r (a) @x (a) @y) (a) @z", "(a) @z (r (a) @x (a) @y)"] {
            assert_eq!(count(query, false), (10, Some(20)), "{query}");
        }
        assert_eq!(count("(r (a) @x (a) @y) (a) @z", true), (0, Some(20)));
    }

    #[test]
    fn lists_that_wait_for_a_later_child_count_as_captured_nodes() {
        let grammar = letter_grammar();
        // Each group fits in 45 ways. No `b` follows, so none is a match.
        let mut root = letter_row("cc");
        for (at, group) in root.children.iter_mut().enumerate() {
            group.children = std::mem::take(&mut letter_row("aaaaaaaaaa").children);
            for cell in &mut group.children {
                cell.start_byte += 10 * at;
                cell.end_byte += 10 * at;
            }
            group.start_byte = 10 * at;
            group.end_byte = 10 * at + 10;
        }
        root.end_byte = 20;
        let source = "a".repeat(20);
        let group = |x, y| format!("(c (a) @{x} (a) @{y})");
        let one = compile_query(&format!("(r {})", group("x", "y")), &grammar).unwrap();
        let two = format!("(r {} {} (b)? @z)", group("x", "y"), group("v", "w"));
        let two = compile_query(&two, &grammar).unwrap();
        // The first group leaves 44 pairs waiting while the second is listed.
        let limit = MatchLimit::new(4 * 44 - 1);
        run_with(&two, &source, &root, &limit);
        assert_eq!(limit.exceeded.get(), Some(4 * 44 - 1));
        assert_eq!(limit.waiting.get(), 0);
        let limit = MatchLimit::new(4 * 44 - 1);
        run_with(&one, &source, &root, &limit);
        assert_eq!(limit.waiting.get(), 0);
    }

    #[test]
    fn rejected_children_do_not_use_up_the_limit() {
        let grammar = letter_grammar();
        // Only the last group is next to the `b`. Each of the others waits
        // with 44 pairs until the pattern fails behind it.
        let source = "a".repeat(22) + "b";
        let mut root = letter_row("cccb");
        for (group, range) in root
            .children
            .iter_mut()
            .zip([0..10, 10..20, 20..22, 22..23])
        {
            if group.symbol == SymbolId(3) {
                let cells = range.clone().map(|at| make_node(1, at, at + 1));
                group.children = cells.collect();
            }
            (group.start_byte, group.end_byte) = (range.start, range.end);
        }
        root.end_byte = source.len();
        let query = compile_query("(r (c (a) @x (a) @y) . (b))", &grammar).unwrap();
        let limit = MatchLimit::new(2 * 44);
        assert_eq!(run_with(&query, &source, &root, &limit), 1);
        assert_eq!(limit.exceeded.get(), None);
    }

    #[test]
    fn child_ranges_join_when_they_touch() {
        let mut ranges = ChildRanges::default();
        for range in [5..7, 1..2, 9..10, 2..3, 3..3, 6..9, 0..1, 4..5] {
            ranges.insert(range);
        }
        assert_eq!(ranges.0, BTreeMap::from([(0, 3), (4, 10)]));
        let ends: Vec<_> = (0..11).map(|index| ranges.end_of(index)).collect();
        assert_eq!(ends[..4], [Some(3), Some(3), Some(3), None]);
        assert_eq!(
            ends[4..],
            [Some(10); 6].into_iter().chain([None]).collect::<Vec<_>>()
        );
        ranges.insert(2..4);
        assert_eq!(ranges.0, BTreeMap::from([(0, 10)]));
    }

    #[test]
    fn a_search_names_the_limit_that_stopped_it() {
        let limit = MatchLimit::new(5);
        limit.drop_choices(DROPPED_LIMIT);
        assert_eq!(limit.exceeded.get(), None);
        limit.drop_choices(1);
        assert_eq!(limit.exceeded.get(), Some(DROPPED_LIMIT));
    }

    #[cfg(feature = "query")]
    #[test]
    fn a_pattern_with_too_many_matches_stops_at_the_limit() {
        // Two rows of five give ten pairs each. The first pair of a row is
        // free, so a run needs room for 2 * 9 pairs of two captures.
        let row = |start: usize| {
            let cells = (start..start + 5).map(|at| make_node(1, at, at + 1));
            let mut row = make_root(cells.collect(), start + 5);
            row.start_byte = start;
            row
        };
        let mut both = make_root(vec![row(0), row(5)], 10);
        both.symbol = SymbolId(2);
        both.symbol_id = SymbolId(2);
        let document = doc_fixture("aaaaaaaaaa", both);
        let cell = |id| PatternChild::Node(PatternNode::new(SymbolId(1), true).with_capture(id));
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(cell(0));
        pattern.add_child(cell(1));
        let query = query_with_root(pattern);

        let mut matcher = QueryMatcher::new(&query, "aaaaaaaaaa", &[]);
        for (limit, count, stopped_at) in [(36, 20, None), (35, 10, Some(35)), (17, 0, Some(17))] {
            matcher.match_limit = limit;
            let found = matcher.document_matches(&document, None, None, false, false);
            assert_eq!(found.stopped_at, stopped_at, "{limit}");
            // The matches of a finished row stay.
            assert_eq!(found.matches.len(), count, "{limit}");
        }
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_captures_plus_repetitions() {
        let source = "aab";
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(1, 1, 2), make_node(2, 2, 3)],
            source.len(),
        );
        let document = doc_fixture(source, root);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true)
                .with_capture(0)
                .with_quantifier(Quantifier::Plus),
        ));
        pattern.add_child(PatternChild::Node(PatternNode::new(SymbolId(2), true)));
        let query = query_with_root(pattern);

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 2);
        let ids: Vec<NodeId> = matches[0].captures.iter().map(|c| c.node_id).collect();
        assert_eq!(document_ranges(&document, &ids), vec![0..1, 1..2]);
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_backtrack_keeps_only_accepted_captures() {
        let source = "aab";
        let root = make_root(
            vec![make_node(1, 0, 1), make_node(1, 1, 2), make_node(2, 2, 3)],
            source.len(),
        );
        let document = doc_fixture(source, root);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Anchor);
        pattern.add_child(PatternChild::Node(PatternNode::new(SymbolId(2), true)));
        let query = query_with_root(pattern);

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 1);
        let ids: Vec<NodeId> = matches[0].captures.iter().map(|c| c.node_id).collect();
        assert_eq!(document_ranges(&document, &ids), vec![1..2]);
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_failed_optional_leaves_no_residue() {
        let source = "x";
        let mut a = make_node(1, 0, 1);
        a.children = vec![make_field_node(2, 0, 1, "left")];
        let root = make_root(vec![a], source.len());
        let document = doc_fixture_with_fields(source, root, &["left"]);
        let mut optional = PatternNode::new(SymbolId(2), true).with_capture(0);
        optional.quantifier = Quantifier::Optional;
        optional.add_child(PatternChild::Node(PatternNode::new(SymbolId(3), true)));
        let mut a_pattern = PatternNode::new(SymbolId(1), true);
        a_pattern.fields.insert("left".to_string(), optional);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(a_pattern));
        let query = query_with_root(pattern);

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);

        assert_eq!(matches.len(), 1);
        assert!(
            matches[0].captures.is_empty(),
            "failed optional contributes no speculative capture"
        );
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_applies_universal_predicates() {
        let source = "ab cd";
        let root = make_root(vec![make_node(1, 0, 2), make_node(1, 3, 5)], source.len());
        let document = doc_fixture(source, root);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let mut query = query_with_root(pattern);
        query.patterns[0].predicates.push(Predicate::Match {
            capture: 0,
            regex: "ab".to_string(),
        });

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);

        assert!(
            matches.is_empty(),
            "a failing occurrence must fail the predicate even when another passes"
        );
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_rejects_failing_first_occurrence() {
        // "cd ab" through the flat backend: the FIRST occurrence fails
        // (#match? @x "ab") while the final passes. Universal semantics
        // reject the match; a last-occurrence-only inspection would accept.
        let source = "cd ab";
        let root = make_root(vec![make_node(1, 0, 2), make_node(1, 3, 5)], source.len());
        let document = doc_fixture(source, root);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true).with_capture(0),
        ));
        let mut query = query_with_root(pattern);
        query.patterns[0].predicates.push(Predicate::Match {
            capture: 0,
            regex: "ab".to_string(),
        });

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);
        assert!(
            matches.is_empty(),
            "a failing nonfinal occurrence must not be hidden by a passing final one"
        );
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_star_zero_occurrences_contributes_no_capture() {
        let source = "b";
        let root = make_root(vec![make_node(2, 0, 1)], source.len());
        let document = doc_fixture(source, root);
        let mut pattern = PatternNode::new(SymbolId(0), true);
        pattern.add_child(PatternChild::Node(
            PatternNode::new(SymbolId(1), true)
                .with_capture(0)
                .with_quantifier(Quantifier::Star),
        ));
        pattern.add_child(PatternChild::Node(PatternNode::new(SymbolId(2), true)));
        let query = query_with_root(pattern);

        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);

        assert_eq!(matches.len(), 1);
        assert!(
            matches[0].captures.is_empty(),
            "zero-occurrence Star success contributes no speculative capture"
        );
    }

    #[cfg(feature = "query")]
    #[test]
    fn test_matches_document_unavailable_text_fails_predicates_closed() {
        // Record range 0..3 exceeds source "ab": node text is unavailable, so
        // every text predicate fails closed through the flat backend.
        let source = "ab";
        let document = doc_fixture(source, make_node(1, 0, 3));
        let predicates = [
            Predicate::Eq {
                capture1: 0,
                capture2: None,
                value: Some("ab".to_string()),
            },
            Predicate::NotEq {
                capture1: 0,
                capture2: None,
                value: Some("different".to_string()),
            },
            Predicate::Match {
                capture: 0,
                regex: "a+".to_string(),
            },
            Predicate::NotMatch {
                capture: 0,
                regex: "z+".to_string(),
            },
            Predicate::AnyOf {
                capture: 0,
                values: vec!["ab".to_string()],
            },
        ];
        for (index, predicate) in predicates.into_iter().enumerate() {
            let mut query = query_with_root(PatternNode::new(SymbolId(1), true).with_capture(0));
            query.patterns[0].predicates.push(predicate);
            let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);
            assert!(
                matches.is_empty(),
                "flat-backend predicate {index} must fail closed on unavailable text"
            );
        }

        // Control: without predicates the node itself still resolves, so only
        // the text predicates fail closed.
        let query = query_with_root(PatternNode::new(SymbolId(1), true).with_capture(0));
        let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 1);
    }
}
