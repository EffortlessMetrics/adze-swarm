//! Graph-structured stack shared by every live parse of the driver.
//!
//! A path from a head down to a bottom vertex spells one LR stack. Two
//! stacks that reach the same state after the same input share a vertex, and
//! derivations between the same two vertices share one forest node. Future
//! actions depend only on the state (and the scanner snapshot), so sharing
//! neither loses a parse nor adds one.
//!
//! Empty symbols can repeat in front of the next token, so a vertex can lie
//! below itself. A path through such a loop still pops one symbol per link.
//!
//! A vertex gains links only during the reduction closure or shift phase that
//! created it. The driver can therefore keep the heads from before a failed
//! token and resume recovery from them.

use super::nodes::{Derivation, NodeId, Nodes, Sizes};
use super::{ExternalScannerSnapshot, GlrError};
use crate::{RuleId, StateId, SymbolId};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    /// Links that [`StackGraph::paths`] has looked at on this thread.
    pub(super) static PATH_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Forest node IDs in source order.
pub(super) type Children = SmallVec<[NodeId; 4]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Link {
    /// Vertex below. An ambiguous input can hold very many links.
    to: u32,
    /// Forest node for the symbol, or skipped input, above `to`.
    node: NodeId,
}

impl Link {
    fn to(self) -> usize {
        self.to as usize
    }
}

#[derive(Debug, Clone)]
struct Vertex {
    state: StateId,
    links: SmallVec<[Link; 2]>,
    /// A stack ends here. Hand-built tables can also return to this state.
    bottom: bool,
    /// The only link holds skipped input, which fills no grammar slot.
    skipped: bool,
}

/// The top of one or more live stacks.
#[derive(Debug, Clone)]
pub(super) struct Head {
    vertex: usize,
    /// External scanner state (#931). It affects future tokens, so heads
    /// with different snapshots never share a vertex.
    pub(super) snapshot: Option<ExternalScannerSnapshot>,
    /// Where the last token ended. The parser is past it after an extra.
    pub(super) token_end: Option<usize>,
}

impl Head {
    pub(super) fn new(vertex: usize, snapshot: Option<ExternalScannerSnapshot>) -> Self {
        Self {
            vertex,
            snapshot,
            token_end: None,
        }
    }

    pub(super) fn vertex(&self) -> usize {
        self.vertex
    }
}

/// A stack configuration reached by consuming a token.
#[derive(Clone, Copy)]
pub(super) enum Arrival {
    /// An automatic extra leaves the stack as it was.
    Unchanged,
    /// Push this state above the head, labelled by a forest node.
    Push(StateId, NodeId),
}

/// Sizes to return to when a speculative repair fails.
#[derive(Clone, Copy)]
pub(super) struct Mark {
    vertices: usize,
    nodes: Sizes,
}

/// Names equal stacks among those that trials built above one mark.
///
/// Two trials never share a vertex. But whatever they read next depends only
/// on the states, the symbols between them and the older stacks below, so a
/// second trial with equal stacks can show nothing new.
pub(super) struct Shapes {
    /// Vertices before this one are shared by all trials.
    first_new: usize,
    of: FxHashMap<usize, usize>,
    /// State, `bottom` and `skipped` of a vertex, and what each link leads to.
    known: FxHashMap<(StateId, bool, bool, Below), usize>,
}

/// Symbol of each link and the name of the vertex below it.
type Below = SmallVec<[(Option<SymbolId>, usize); 2]>;

/// The name of one head: its vertex, scanner state and last token end.
type HeadShape = (usize, Option<ExternalScannerSnapshot>, Option<usize>);
pub(super) type HeadShapes = SmallVec<[HeadShape; 1]>;

impl Shapes {
    pub(super) fn new(graph: &StackGraph) -> Self {
        Self {
            first_new: graph.vertices.len(),
            of: FxHashMap::default(),
            known: FxHashMap::default(),
        }
    }

    /// Forget which vertices are named, but not the names, so that equal
    /// stacks built again later get the same ones. This needs the vertices
    /// before the trials to be the same as well.
    pub(super) fn forget_vertices(&mut self) {
        self.of.clear();
    }

    pub(super) fn first_new(&self) -> usize {
        self.first_new
    }

    /// `None` if repeated empty symbols put a vertex below itself.
    pub(super) fn heads(
        &mut self,
        graph: &StackGraph,
        nodes: &Nodes,
        heads: &[Head],
    ) -> Option<HeadShapes> {
        heads
            .iter()
            .map(|head| {
                let name = self.vertex(graph, nodes, head.vertex)?;
                Some((name, head.snapshot.clone(), head.token_end))
            })
            .collect()
    }

    fn name(&self, vertex: usize) -> Option<usize> {
        if vertex < self.first_new {
            Some(vertex)
        } else {
            self.of.get(&vertex).copied()
        }
    }

    fn vertex(&mut self, graph: &StackGraph, nodes: &Nodes, vertex: usize) -> Option<usize> {
        let mut open = FxHashSet::default();
        let mut pending = vec![vertex];
        while let Some(&at) = pending.last() {
            if self.name(at).is_some() {
                pending.pop();
                continue;
            }
            let here = graph.vertices.get(at)?;
            let below: Option<Below> = here
                .links
                .iter()
                .map(|link| {
                    let symbol = nodes.symbol(link.node);
                    Some((symbol, self.name(link.to())?))
                })
                .collect();
            if let Some(below) = below {
                let next = self.first_new + self.known.len();
                let key = (here.state, here.bottom, here.skipped, below);
                let name = *self.known.entry(key).or_insert(next);
                self.of.insert(at, name);
                pending.pop();
            } else if open.insert(at) {
                let unnamed = here.links.iter().map(|link| link.to());
                pending.extend(unnamed.filter(|&to| self.name(to).is_none()));
            } else {
                return None;
            }
        }
        self.name(vertex)
    }
}

impl Mark {
    /// Vertices from this ID on are forgotten.
    pub(super) fn vertices(self) -> usize {
        self.vertices
    }
}

/// The scanner state of a stack, and the one before the token at hand.
type Snapshots = (
    Option<ExternalScannerSnapshot>,
    Option<ExternalScannerSnapshot>,
);

/// Vertices and forest nodes created on one lookahead.
pub(super) struct Closure {
    first_vertex: usize,
    first_node: NodeId,
    snapshots: SmallVec<[Snapshots; 1]>,
    vertices: FxHashMap<(StateId, usize), usize>,
    /// (upper vertex, lower vertex, symbol, span) to forest node.
    nodes: FxHashMap<(u32, u32, SymbolId, (u32, u32)), NodeId>,
    /// An empty reduction stacked one vertex of this closure on another.
    /// Only then can a new link extend the paths of some other vertex.
    nested: bool,
    /// Links from one vertex of this closure to another, by upper vertex, in
    /// the order the vertex holds them. Only these lead to a later link.
    inner: FxHashMap<usize, SmallVec<[usize; 2]>>,
    /// Derivations of a node, once `nested` makes a repeat possible.
    known: FxHashMap<NodeId, FxHashSet<(Option<RuleId>, Children)>>,
    /// Children of a node, built in this closure, that cover its whole span.
    nested_in: FxHashMap<NodeId, FxHashSet<NodeId>>,
}

impl Closure {
    /// The number of a scanner state, and of the state before the token at hand
    /// if a stack may go back there.
    pub(super) fn snapshot_index(
        &mut self,
        snapshot: &Option<ExternalScannerSnapshot>,
        before: Option<&ExternalScannerSnapshot>,
    ) -> usize {
        let same = |known: &Snapshots| known.0 == *snapshot && known.1.as_ref() == before;
        if let Some(index) = self.snapshots.iter().position(same) {
            return index;
        }
        self.snapshots.push((snapshot.clone(), before.cloned()));
        self.snapshots.len() - 1
    }

    pub(super) fn snapshot(&self, index: usize) -> Option<ExternalScannerSnapshot> {
        self.snapshots.get(index)?.0.clone()
    }

    pub(super) fn before(&self, index: usize) -> Option<ExternalScannerSnapshot> {
        self.snapshots.get(index)?.1.clone()
    }

    pub(super) fn is_nested(&self) -> bool {
        self.nested
    }

    /// The first link of `vertex` at or after `cursor` that is `required` or
    /// stays inside this closure.
    ///
    /// Below the closure's vertices the required link can no longer occur, so
    /// a path that has yet to take it need not try the vertex's other links.
    /// An ambiguous vertex can hold one for each earlier token.
    fn link_toward(&self, vertex: usize, cursor: usize, required: (usize, usize)) -> Option<usize> {
        let inner = self.inner.get(&vertex).and_then(|links| {
            let from = links.partition_point(|&link| link < cursor);
            links.get(from).copied()
        });
        let own = (required.0 == vertex && required.1 >= cursor).then_some(required.1);
        match (inner, own) {
            (Some(inner), Some(own)) => Some(inner.min(own)),
            (inner, own) => inner.or(own),
        }
    }

    /// Vertices from this ID on were added by the closure.
    pub(super) fn first_vertex(&self) -> usize {
        self.first_vertex
    }
}

/// One way to pop a right-hand side.
pub(super) struct Path {
    pub(super) to: usize,
    pub(super) children: Children,
}

#[derive(Debug)]
pub(super) enum PathError {
    /// The rule needs more symbols than this stack holds.
    Underflow { available: usize },
    /// The caller's remaining allowance cannot hold every path.
    TooMany,
    /// The graph is inconsistent.
    Graph(GlrError),
}

impl From<GlrError> for PathError {
    fn from(error: GlrError) -> Self {
        Self::Graph(error)
    }
}

/// What changed when a reduction was added to the graph.
pub(super) enum Reduced {
    /// The state is new on this lookahead.
    NewVertex(usize),
    /// An existing vertex gained this link.
    NewLink(usize, usize),
    /// No stack changed. The forest gained a derivation.
    SameStacks,
    /// The forest already had this derivation, or it would contain itself.
    Repeat,
}

#[derive(Debug)]
pub(super) struct StackGraph {
    vertices: Vec<Vertex>,
    /// Links that the search for paths has looked at.
    walked: Cell<usize>,
    /// As in [`super::Driver::stop_when`].
    pub(super) stop: Option<fn() -> bool>,
}

impl StackGraph {
    pub(super) fn new(initial: StateId, snapshot: Option<ExternalScannerSnapshot>) -> (Self, Head) {
        let graph = Self {
            vertices: vec![Vertex {
                state: initial,
                links: SmallVec::new(),
                bottom: true,
                skipped: false,
            }],
            walked: Cell::new(0),
            stop: None,
        };
        (graph, Head::new(0, snapshot))
    }

    fn vertex(&self, id: usize) -> Result<&Vertex, GlrError> {
        self.vertices
            .get(id)
            .ok_or_else(|| GlrError::Parse(format!("missing stack vertex {id}")))
    }

    fn vertex_mut(&mut self, id: usize) -> Result<&mut Vertex, GlrError> {
        self.vertices
            .get_mut(id)
            .ok_or_else(|| GlrError::Parse(format!("missing stack vertex {id}")))
    }

    pub(super) fn head_state(&self, head: &Head) -> Result<StateId, GlrError> {
        self.state(head.vertex)
    }

    pub(super) fn state(&self, vertex: usize) -> Result<StateId, GlrError> {
        Ok(self.vertex(vertex)?.state)
    }

    /// The entry below this one on its first stack, and the forest node
    /// between them.
    pub(super) fn first_link(&self, vertex: usize) -> Option<(usize, NodeId)> {
        let link = self.vertices.get(vertex)?.links.first()?;
        Some((link.to(), link.node))
    }

    /// Whether this vertex only records skipped input.
    pub(super) fn is_skipped(&self, vertex: usize) -> bool {
        self.vertices
            .get(vertex)
            .is_some_and(|vertex| vertex.skipped)
    }

    /// True while the head's stack holds no forest node.
    pub(super) fn is_empty(&self, head: &Head) -> Result<bool, GlrError> {
        Ok(self.vertex(head.vertex)?.links.is_empty())
    }

    pub(super) fn mark(&self, nodes: &Nodes) -> Mark {
        Mark {
            vertices: self.vertices.len(),
            nodes: nodes.sizes(),
        }
    }

    /// Forget everything allocated since `mark`. Older vertices and forest
    /// nodes never refer to newer ones.
    pub(super) fn rewind(&mut self, mark: Mark, nodes: &mut Nodes) {
        self.vertices.truncate(mark.vertices);
        nodes.truncate(mark.nodes);
    }

    pub(super) fn begin_closure(&self, nodes: &Nodes) -> Closure {
        Closure {
            first_vertex: self.vertices.len(),
            first_node: nodes.next_id(),
            snapshots: SmallVec::new(),
            vertices: FxHashMap::default(),
            nodes: FxHashMap::default(),
            nested: false,
            inner: FxHashMap::default(),
            known: FxHashMap::default(),
            nested_in: FxHashMap::default(),
        }
    }

    /// How many links reductions have looked at so far. Each is a small,
    /// constant amount of work.
    pub(super) fn walked(&self) -> usize {
        self.walked.get()
    }

    /// Every way to pop `rhs_len` symbols from `vertex`, at most `limit`.
    ///
    /// With `required`, keep only paths over that link of an existing vertex.
    /// Skipped input is collected in source order without counting it. Skipped
    /// input directly below the lowest symbol stays for whatever holds both.
    pub(super) fn paths(
        &self,
        closure: &Closure,
        vertex: usize,
        rhs_len: usize,
        required: Option<(usize, usize)>,
        limit: usize,
    ) -> Result<Vec<Path>, PathError> {
        let mut found = Vec::new();
        // Unless the closure is nested, no path visits a vertex twice. At the
        // required link's vertex only that link counts, so go straight to it.
        let only = |at| match required {
            Some((from, link)) if from == at && !closure.nested => Some(link),
            _ => None,
        };
        let start = |at| (at, only(at).unwrap_or(0));
        // (vertex, next link to follow). An explicit stack bounds recursion
        // even after a long run of skipped characters.
        let mut frames: SmallVec<[(usize, usize); 8]> = smallvec![start(vertex)];
        let mut labels = Children::new();
        let mut remaining = rhs_len;
        // How often the path so far takes the required link.
        let mut uses = 0usize;
        while let Some(frame) = frames.last_mut() {
            // A search that finds too many paths has also followed links.
            let walked = self.walked.get().saturating_add(1);
            self.walked.set(walked);
            if walked.is_multiple_of(LINKS_PER_STOP_CHECK) && self.stop.is_some_and(|stop| stop()) {
                return Err(PathError::Graph(stopped()));
            }
            #[cfg(test)]
            PATH_STEPS.set(PATH_STEPS.get() + 1);
            let (at, cursor) = *frame;
            let here = self.vertex(at)?;
            let complete = remaining == 0;
            if complete && (uses > 0 || required.is_none()) {
                if found.len() == limit {
                    return Err(PathError::TooMany);
                }
                found.push(Path {
                    to: at,
                    children: labels.iter().rev().copied().collect(),
                });
            } else if !complete && here.bottom && start(at) == (at, cursor) {
                return Err(PathError::Underflow {
                    available: labels.len(),
                });
            }
            let next = match required {
                _ if complete => None,
                _ if only(at).is_some_and(|link| link != cursor) => None,
                Some(required) if uses == 0 => closure.link_toward(at, cursor, required),
                _ => Some(cursor),
            };
            if let Some((index, link)) = next.and_then(|at| Some((at, here.links.get(at)?))) {
                uses += usize::from(required == Some((at, index)));
                frame.1 = index + 1;
                labels.push(link.node);
                remaining -= usize::from(!here.skipped);
                frames.push(start(link.to()));
            } else {
                frames.pop();
                if let Some(&(above, next)) = frames.last() {
                    labels.pop();
                    remaining += usize::from(!self.vertex(above)?.skipped);
                    // The cursor has already moved past the link taken.
                    let taken =
                        required.is_some_and(|(from, link)| (from, link + 1) == (above, next));
                    uses -= usize::from(taken);
                }
            }
        }
        Ok(found)
    }

    /// Record `lhs → children` between `below` and the GOTO state above it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn reduce(
        &mut self,
        closure: &mut Closure,
        nodes: &mut Nodes,
        (below, state, snapshot): (usize, StateId, usize),
        (rule, lhs): (RuleId, SymbolId),
        span: (usize, usize),
        children: Children,
    ) -> Result<Reduced, GlrError> {
        let (vertex, created) = match closure.vertices.get(&(state, snapshot)) {
            Some(&vertex) => (vertex, false),
            None => {
                let vertex = self.vertices.len();
                self.vertices.push(Vertex {
                    state,
                    links: SmallVec::new(),
                    bottom: false,
                    skipped: false,
                });
                closure.vertices.insert((state, snapshot), vertex);
                (vertex, true)
            }
        };
        let key = (
            narrow(vertex)?,
            narrow(below)?,
            lhs,
            super::u32_span(span.0, span.1),
        );
        if let Some(&id) = closure.nodes.get(&key) {
            if !Self::nests(closure, nodes, id, span, &children) {
                nodes.set_cyclic(id);
                return Ok(Reduced::Repeat);
            }
            // Two new links on one path each report that path. A path can
            // only hold two when one vertex of the closure is on another.
            let known = closure.nested
                && !closure
                    .known
                    .entry(id)
                    .or_insert_with(|| {
                        let known = nodes.derivations(id);
                        known
                            .map(|(rule, children)| (rule, Children::from_slice(children)))
                            .collect()
                    })
                    .insert((Some(rule), children.clone()));
            if known {
                return Ok(Reduced::Repeat);
            }
            nodes.add_derivation(id, Some(rule), children);
            return Ok(Reduced::SameStacks);
        }
        closure.nested |= below >= closure.first_vertex;

        let id = nodes.push(lhs, span, Some(rule), children.iter().copied());
        // Nothing contains a new node yet, so its children need no walk.
        let nested = Self::new_nested(closure, nodes, id, span, &children);
        if !nested.is_empty() {
            closure.nested_in.insert(id, nested.into_iter().collect());
        }
        closure.nodes.insert(key, id);
        let links = &mut self.vertex_mut(vertex)?.links;
        if below >= closure.first_vertex {
            closure.inner.entry(vertex).or_default().push(links.len());
        }
        links.push(Link {
            to: narrow(below)?,
            node: id,
        });
        Ok(if created {
            Reduced::NewVertex(vertex)
        } else {
            Reduced::NewLink(vertex, links.len() - 1)
        })
    }

    /// The children that cover all of `target`'s span and are not recorded
    /// under it yet.
    fn new_nested(
        closure: &Closure,
        nodes: &Nodes,
        target: NodeId,
        span: (usize, usize),
        children: &[NodeId],
    ) -> Children {
        let known = closure.nested_in.get(&target);
        let mut added = SmallVec::new();
        for &child in children {
            let same_span = child >= closure.first_node && nodes.span(child) == Some(span);
            if same_span
                && !added.contains(&child)
                && !known.is_some_and(|known| known.contains(&child))
            {
                added.push(child);
            }
        }
        added
    }

    /// Record `children` under the existing node `target`, or return `false`
    /// if they would make it its own descendant.
    ///
    /// A child lies within its parent's span, so every node on such a cycle
    /// has one span. Recorded edges never form a cycle, so only a new edge
    /// needs a walk.
    fn nests(
        closure: &mut Closure,
        nodes: &Nodes,
        target: NodeId,
        span: (usize, usize),
        children: &[NodeId],
    ) -> bool {
        let added = Self::new_nested(closure, nodes, target, span, children);
        if added.is_empty() {
            return true;
        }
        let mut seen: FxHashSet<NodeId> = added.iter().copied().collect();
        let mut pending = added.clone();
        while let Some(id) = pending.pop() {
            if id == target {
                return false;
            }
            for &child in closure.nested_in.get(&id).into_iter().flatten() {
                if seen.insert(child) {
                    pending.push(child);
                }
            }
        }
        closure.nested_in.entry(target).or_default().extend(added);
        true
    }

    /// Add `head`'s next configuration to `next`, sharing equal heads.
    /// Returns the number of links that joined an existing head.
    pub(super) fn arrive(
        &mut self,
        next: &mut Vec<Head>,
        mark: Mark,
        nodes: &mut Nodes,
        head: &Head,
        arrival: Arrival,
    ) -> Result<usize, GlrError> {
        let (state, skipped) = match arrival {
            Arrival::Unchanged => {
                let vertex = self.vertex(head.vertex)?;
                (vertex.state, vertex.skipped)
            }
            Arrival::Push(state, _) => (state, false),
        };
        // Skipped input keeps its own vertex: a reduction absorbs it, while
        // a reduction over a plain stack in the same state must stop there.
        let shares = |known: &Head| {
            self.vertex(known.vertex)
                .is_ok_and(|vertex| vertex.state == state && !vertex.skipped)
                && known.snapshot == head.snapshot
        };
        let existing = if skipped {
            None
        } else {
            next.iter_mut().find(|known| shares(known))
        };
        let Some(existing) = existing else {
            let vertex = match arrival {
                Arrival::Unchanged => head.vertex,
                Arrival::Push(state, node) => self.push_above(head, state, node, false)?,
            };
            next.push(Head {
                vertex,
                snapshot: head.snapshot.clone(),
                token_end: head.token_end,
            });
            return Ok(0);
        };
        existing.token_end = existing.token_end.max(head.token_end);
        if matches!(arrival, Arrival::Unchanged) && existing.vertex == head.vertex {
            return Ok(0);
        }
        if existing.vertex < mark.vertices {
            // An unchanged head belongs to an earlier phase. Copy it rather
            // than altering a stack that recovery may return to.
            let copy = self.vertex(existing.vertex)?.clone();
            existing.vertex = self.vertices.len();
            self.vertices.push(copy);
        }
        let vertex = existing.vertex;
        let (links, bottom) = match arrival {
            Arrival::Unchanged => {
                let source = self.vertex(head.vertex)?;
                (source.links.clone(), source.bottom)
            }
            Arrival::Push(_, node) => (
                smallvec![Link {
                    to: narrow(head.vertex)?,
                    node
                }],
                false,
            ),
        };
        self.vertex_mut(vertex)?.bottom |= bottom;
        let mut joined = 0;
        for link in links {
            joined += usize::from(self.join(vertex, link, nodes)?);
        }
        Ok(joined)
    }

    /// Add one link to a vertex, packing it with an equivalent one. Labels
    /// are copied before packing because other stacks may still use them.
    fn join(&mut self, vertex: usize, link: Link, nodes: &mut Nodes) -> Result<bool, GlrError> {
        let links = &self.vertex(vertex)?.links;
        if links.contains(&link) {
            return Ok(false);
        }
        let shape = |id: NodeId| nodes.symbol(id).zip(nodes.span(id));
        let twin = links
            .iter()
            .enumerate()
            .find(|(_, known)| known.to == link.to && shape(known.node) == shape(link.node))
            .map(|(index, known)| (index, known.node));
        let Some((twin, known)) = twin else {
            self.vertex_mut(vertex)?.links.push(link);
            return Ok(true);
        };
        let owned = |(rule, children): Derivation<'_>| (rule, children.to_vec());
        let mut all: Vec<_> = nodes.derivations(known).map(owned).collect();
        let before = all.len();
        let mut seen: FxHashSet<_> = all.iter().cloned().collect();
        for derivation in nodes.derivations(link.node).map(owned) {
            if seen.insert(derivation.clone()) {
                all.push(derivation);
            }
        }
        if all.len() == before {
            return Ok(false);
        }
        let missing = || GlrError::Parse(format!("missing forest node {known}"));
        let span = nodes.span(known).ok_or_else(missing)?;
        let joined = nodes.copy_with(known, span, all).ok_or_else(missing)?;
        if nodes.is_cyclic(link.node) {
            nodes.set_cyclic(joined);
        }
        if let Some(link) = self.vertex_mut(vertex)?.links.get_mut(twin) {
            link.node = joined;
        }
        Ok(true)
    }

    /// A head in `state` without its stack, enough to read the next token.
    pub(super) fn stand_in(&mut self, state: StateId, token_end: Option<usize>) -> Head {
        self.vertices.push(Vertex {
            state,
            links: SmallVec::new(),
            bottom: true,
            skipped: false,
        });
        Head {
            vertex: self.vertices.len() - 1,
            snapshot: None,
            token_end,
        }
    }

    fn push_above(
        &mut self,
        head: &Head,
        state: StateId,
        node: NodeId,
        skipped: bool,
    ) -> Result<usize, GlrError> {
        let to = narrow(head.vertex)?;
        self.vertices.push(Vertex {
            state,
            links: smallvec![Link { to, node }],
            bottom: false,
            skipped,
        });
        Ok(self.vertices.len() - 1)
    }

    /// Lay skipped input over a head without changing its parser state.
    pub(super) fn skip(&mut self, head: &mut Head, node: NodeId) -> Result<(), GlrError> {
        head.vertex = self.push_above(head, self.head_state(head)?, node, true)?;
        Ok(())
    }

    /// Split the head's stacks into complete one-node trees and the size of
    /// the first stack of any other shape. A complete tree takes the input
    /// that was skipped before it, and `after`.
    pub(super) fn complete_roots(
        &self,
        head: &Head,
        after: &[NodeId],
        nodes: &mut Nodes,
    ) -> Result<(Vec<NodeId>, Option<usize>), GlrError> {
        let mut vertex = self.vertex(head.vertex)?;
        // Input can also be skipped after the tree.
        let mut last = Vec::new();
        while vertex.skipped
            && let Some(link) = vertex.links.first()
        {
            last.push(link.node);
            vertex = self.vertex(link.to())?;
        }
        last.reverse();
        last.extend(after);
        let after = last.as_slice();
        let mut roots = Vec::new();
        let mut other = vertex.bottom.then_some(0);
        for link in &vertex.links {
            let mut chunks = Vec::new();
            let mut below = self.vertex(link.to())?;
            while below.skipped
                && let Some(link) = below.links.first()
            {
                chunks.push(link.node);
                below = self.vertex(link.to())?;
            }
            if below.bottom {
                chunks.reverse();
                roots.push(if chunks.is_empty() && after.is_empty() {
                    link.node
                } else {
                    widen(nodes, link.node, &chunks, after)?
                });
            }
            if other.is_none() && !below.links.is_empty() {
                // The oldest link of a vertex leads to an older one unless
                // empty symbols repeat, so follow it only while it does.
                let mut size = 1 + chunks.len();
                let mut at = link.to();
                while let Some(link) = self.vertex(at)?.links.first() {
                    size += 1;
                    if link.to() >= at {
                        break;
                    }
                    at = link.to();
                }
                other = Some(size);
            }
        }
        Ok((roots, other))
    }
}

/// Copy a node with skipped input added before and after its children. Other
/// stacks may still use the original.
fn widen(
    nodes: &mut Nodes,
    id: NodeId,
    before: &[NodeId],
    after: &[NodeId],
) -> Result<NodeId, GlrError> {
    let missing = || GlrError::Parse(format!("missing forest node {id}"));
    let span = |id| nodes.span(id).ok_or_else(missing);
    let (mut start, mut end) = span(id)?;
    if let Some(&first) = before.first() {
        start = span(first)?.0;
    }
    if let Some(&last) = after.last() {
        end = span(last)?.1;
    }
    let wider: Vec<_> = nodes
        .derivations(id)
        .map(|(rule, children)| (rule, [before, children, after].concat()))
        .collect();
    nodes.copy_with(id, (start, end), wider).ok_or_else(missing)
}

/// Vertex numbers are stored in 32 bits.
fn narrow(vertex: usize) -> Result<u32, GlrError> {
    u32::try_from(vertex).map_err(|_| GlrError::Parse("the parse needs too many stacks".into()))
}

/// How many links a search for paths follows before it asks whether to stop.
const LINKS_PER_STOP_CHECK: usize = 64;

/// The end of a parse that the caller has stopped.
pub(super) fn stopped() -> GlrError {
    GlrError::Parse("parse stopped by the caller".into())
}

pub(super) fn underflow(rule: RuleId, required: usize, available: usize) -> GlrError {
    GlrError::Parse(format!(
        "reduce underflow: rule {} requires {required} symbols but stack has {available}",
        rule.0
    ))
}
