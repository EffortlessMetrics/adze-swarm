//! Forest nodes of one parse, in a few arrays.
//!
//! An ambiguous input can have a node for most pairs of positions, so a node
//! holds only numbers. Its ID is its place, and its children lie together in
//! one array for all nodes.

use crate::forest_view::{ForestView, Span, sealed::Sealed};
use crate::parse_forest::{ERROR_SYMBOL, ErrorMeta};
use crate::{RuleId, SymbolId};

/// ID of a forest node.
pub(super) type NodeId = u32;

/// The rule and the children of one derivation.
pub(super) type Derivation<'a> = (Option<RuleId>, &'a [NodeId]);

/// One derivation. Terminals have one without rule or children.
#[derive(Debug, Clone, Copy)]
struct Alternative {
    /// Its children in [`Nodes::children`].
    from: u32,
    count: u32,
    /// The rule's number plus one, or zero.
    rule: u32,
    /// In [`Node::first`], the last later derivation. In a later one, the
    /// next, which for the last is the first again. Plus one, or zero.
    link: u32,
}

#[derive(Debug, Clone, Copy)]
struct Node {
    start: u32,
    end: u32,
    first: Alternative,
    symbol: SymbolId,
    mark: Mark,
    /// Some derivation contains the node itself. The forest leaves that one
    /// out, so it stays acyclic. A complete parse that uses such a node is
    /// one of infinitely many.
    cyclic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Plain,
    /// A symbol that recovery added.
    Missing,
    /// Input that recovery left out.
    Skipped,
    /// No accepted tree holds this node.
    Unused,
}

/// Sizes to return to when a trial fails.
#[derive(Clone, Copy)]
pub(super) struct Sizes {
    nodes: usize,
    children: usize,
    later: usize,
}

/// Every node of a parse. Nodes refer only to older ones.
#[derive(Debug, Default)]
pub(super) struct Nodes {
    nodes: Vec<Node>,
    children: Vec<NodeId>,
    /// Every derivation after a node's first.
    later: Vec<Alternative>,
    /// Number of cyclic nodes.
    cyclic: usize,
    /// Something did not fit the 32-bit numbers.
    full: bool,
    /// Whether everything added will be taken back. Which stacks form does not
    /// depend on a node's later derivations, so a trial leaves them out.
    pub(super) trial: bool,
}

fn narrow(place: usize, full: &mut bool) -> u32 {
    u32::try_from(place).unwrap_or_else(|_| {
        *full = true;
        u32::MAX
    })
}

impl Nodes {
    pub(super) fn with_capacity(nodes: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(nodes),
            ..Self::default()
        }
    }

    pub(super) fn sizes(&self) -> Sizes {
        Sizes {
            nodes: self.nodes.len(),
            children: self.children.len(),
            later: self.later.len(),
        }
    }

    /// Forget everything added since. Only new nodes gain derivations, so no
    /// older one refers to what is dropped.
    pub(super) fn truncate(&mut self, sizes: Sizes) {
        if self.cyclic > 0 {
            let dropped = self.nodes.iter().skip(sizes.nodes);
            self.cyclic -= dropped.filter(|node| node.cyclic).count();
        }
        self.nodes.truncate(sizes.nodes);
        self.children.truncate(sizes.children);
        self.later.truncate(sizes.later);
    }

    /// ID of the next node.
    pub(super) fn next_id(&self) -> NodeId {
        u32::try_from(self.nodes.len()).unwrap_or(u32::MAX)
    }

    /// Whether an ID or an array no longer fits the numbers. The forest then
    /// has holes and must not be used.
    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    fn alternative(
        &mut self,
        rule: Option<RuleId>,
        children: impl IntoIterator<Item = NodeId>,
    ) -> Alternative {
        let from = self.children.len();
        self.children.extend(children);
        Alternative {
            from: narrow(from, &mut self.full),
            count: narrow(self.children.len() - from, &mut self.full),
            rule: rule.map_or(0, |rule| u32::from(rule.0) + 1),
            link: 0,
        }
    }

    pub(super) fn push(
        &mut self,
        symbol: SymbolId,
        span: (usize, usize),
        rule: Option<RuleId>,
        children: impl IntoIterator<Item = NodeId>,
    ) -> NodeId {
        let id = narrow(self.nodes.len(), &mut self.full);
        let first = self.alternative(rule, children);
        let (start, end) = super::u32_span(span.0, span.1);
        self.nodes.push(Node {
            start,
            end,
            first,
            symbol,
            mark: Mark::Plain,
            cyclic: false,
        });
        id
    }

    fn push_marked(&mut self, symbol: SymbolId, span: (usize, usize), mark: Mark) -> NodeId {
        let id = self.push(symbol, span, None, []);
        if let Some(node) = self.nodes.last_mut() {
            node.mark = mark;
        }
        id
    }

    /// A symbol that the source lacks at `at`.
    pub(super) fn push_missing(&mut self, symbol: SymbolId, at: usize) -> NodeId {
        self.push_marked(symbol, (at, at), Mark::Missing)
    }

    /// Input that no symbol covers.
    pub(super) fn push_skipped(&mut self, span: (usize, usize)) -> NodeId {
        self.push_marked(ERROR_SYMBOL, span, Mark::Skipped)
    }

    /// Input that no symbol covers, and the parts of it that were understood.
    pub(super) fn push_given_up(&mut self, span: (usize, usize), children: Vec<NodeId>) -> NodeId {
        let id = self.push(ERROR_SYMBOL, span, None, children);
        if let Some(node) = self.nodes.last_mut() {
            node.mark = Mark::Skipped;
        }
        id
    }

    fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    pub(super) fn symbol(&self, id: NodeId) -> Option<SymbolId> {
        self.get(id).map(|node| node.symbol)
    }

    pub(super) fn span(&self, id: NodeId) -> Option<(usize, usize)> {
        self.get(id)
            .map(|node| (node.start as usize, node.end as usize))
    }

    /// Whether the first leaf of `id` covers no text, as a scanner's token can.
    pub(super) fn starts_empty(&self, mut id: NodeId) -> bool {
        // Children are older than their node, so this ends.
        while let Some(&first) = self
            .derivations(id)
            .next()
            .and_then(|(_, children)| children.first())
        {
            id = first;
        }
        self.span(id).is_none_or(|(start, end)| start == end)
    }

    pub(super) fn is_skipped(&self, id: NodeId) -> bool {
        self.get(id).is_some_and(|node| node.mark == Mark::Skipped)
    }

    /// Whether no derivation of the node has children.
    pub(super) fn is_leaf(&self, id: NodeId) -> bool {
        self.derivations(id)
            .all(|(_, children)| children.is_empty())
    }

    pub(super) fn set_cyclic(&mut self, id: NodeId) {
        if let Some(node) = self.nodes.get_mut(id as usize)
            && !node.cyclic
        {
            node.cyclic = true;
            self.cyclic += 1;
        }
    }

    pub(super) fn is_cyclic(&self, id: NodeId) -> bool {
        self.get(id).is_some_and(|node| node.cyclic)
    }

    pub(super) fn any_cyclic(&self) -> bool {
        self.cyclic > 0
    }

    fn derivation(&self, alternative: Alternative) -> Derivation<'_> {
        let from = alternative.from as usize;
        let children = self.children.get(from..from + alternative.count as usize);
        let rule = alternative.rule.checked_sub(1);
        let rule = rule.and_then(|rule| u16::try_from(rule).ok()).map(RuleId);
        (rule, children.unwrap_or_default())
    }

    /// The derivations after the first, in the order they were added.
    fn later(&self, id: NodeId) -> impl Iterator<Item = Derivation<'_>> {
        let find = |place: u32| self.later.get(place.checked_sub(1)? as usize).copied();
        let last = self.get(id).map_or(0, |node| node.first.link);
        let mut next = find(last).map(|last| last.link);
        std::iter::from_fn(move || {
            let place = next?;
            let found = find(place)?;
            next = (place != last).then_some(found.link);
            Some(self.derivation(found))
        })
    }

    pub(super) fn derivations(&self, id: NodeId) -> impl Iterator<Item = Derivation<'_>> {
        let first = self.get(id).map(|node| self.derivation(node.first));
        first.into_iter().chain(self.later(id))
    }

    /// Add a derivation to a node that no older mark covers.
    pub(super) fn add_derivation(
        &mut self,
        id: NodeId,
        rule: Option<RuleId>,
        children: impl IntoIterator<Item = NodeId>,
    ) {
        if self.trial {
            return;
        }
        let mut added = self.alternative(rule, children);
        let place = narrow(self.later.len() + 1, &mut self.full);
        let Some(node) = self.nodes.get_mut(id as usize) else {
            return;
        };
        let last = std::mem::replace(&mut node.first.link, place);
        let last = last.checked_sub(1);
        added.link = match last.and_then(|last| self.later.get_mut(last as usize)) {
            Some(last) => std::mem::replace(&mut last.link, place),
            None => place,
        };
        self.later.push(added);
    }

    /// Copy a node with other derivations. Stacks may still use the original.
    pub(super) fn copy_with(
        &mut self,
        id: NodeId,
        span: (usize, usize),
        derivations: impl IntoIterator<Item = (Option<RuleId>, Vec<NodeId>)>,
    ) -> Option<NodeId> {
        let old = *self.get(id)?;
        let mut derivations = derivations.into_iter();
        let (rule, children) = derivations.next()?;
        let copy = self.push(old.symbol, span, rule, children);
        if let Some(node) = self.nodes.last_mut() {
            node.mark = old.mark;
        }
        if old.cyclic {
            self.set_cyclic(copy);
        }
        for (rule, children) in derivations {
            self.add_derivation(copy, rule, children);
        }
        Some(copy)
    }

    /// Leave out what no root holds. `Err` names a used cyclic node.
    pub(super) fn keep_below(&mut self, roots: &[NodeId]) -> Result<(), NodeId> {
        let mut used = vec![false; self.nodes.len()];
        let mut pending = roots.to_vec();
        while let Some(id) = pending.pop() {
            let Some(used) = used.get_mut(id as usize) else {
                continue;
            };
            if std::mem::replace(used, true) {
                continue;
            }
            if self.is_cyclic(id) {
                return Err(id);
            }
            for (_, children) in self.derivations(id) {
                pending.extend(children);
            }
        }
        for (node, used) in self.nodes.iter_mut().zip(used) {
            if !used {
                node.mark = Mark::Unused;
            }
        }
        Ok(())
    }

    /// See [`crate::parse_forest::ParseForest::debug_error_stats`].
    #[cfg(any(test, feature = "test-api", feature = "test_helpers"))]
    fn error_stats(&self) -> (bool, usize, u32) {
        let count = |mark| self.nodes.iter().filter(|node| node.mark == mark).count();
        let (skipped, missing) = (count(Mark::Skipped), count(Mark::Missing));
        let cost = u32::try_from(skipped + missing).unwrap_or(u32::MAX);
        (skipped > 0, missing, cost)
    }

    /// Finish the forest. Roots with the largest span come first, then those
    /// that start first.
    pub(super) fn into_forest(mut self, mut roots: Vec<NodeId>) -> crate::Forest {
        self.nodes.shrink_to_fit();
        self.children.shrink_to_fit();
        self.later.shrink_to_fit();
        roots.sort_by_key(|&id| {
            let (start, end) = self.span(id).unwrap_or_default();
            (std::cmp::Reverse(end.saturating_sub(start)), start)
        });
        roots.dedup();
        #[cfg(any(test, feature = "test-api", feature = "test_helpers"))]
        let error_stats = self.error_stats();
        crate::Forest {
            view: Box::new(DriverForest { roots, nodes: self }),
            columns: None,
            #[cfg(any(test, feature = "test-api", feature = "test_helpers"))]
            test_hooks: Some(crate::forest_view::ForestTestHooks { error_stats }),
        }
    }
}

/// The forest of a finished parse.
struct DriverForest {
    roots: Vec<NodeId>,
    nodes: Nodes,
}

impl DriverForest {
    fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id).filter(|node| node.mark != Mark::Unused)
    }
}

impl Sealed for DriverForest {
    fn rule(&self, id: u32) -> Option<RuleId> {
        self.nodes.derivation(self.node(id)?.first).0
    }

    fn is_packed(&self) -> bool {
        let mut nodes = self.nodes.nodes.iter();
        nodes.any(|node| node.first.link != 0 && node.mark != Mark::Unused)
    }

    fn later(&self, id: u32) -> Vec<(&[u32], RuleId)> {
        if self.node(id).is_none() {
            return Vec::new();
        }
        self.nodes
            .later(id)
            .filter_map(|(rule, children)| Some((children, rule?)))
            .collect()
    }
}

impl ForestView for DriverForest {
    fn roots(&self) -> &[u32] {
        &self.roots
    }

    fn kind(&self, id: u32) -> u32 {
        self.node(id).map_or(0, |node| u32::from(node.symbol.0))
    }

    fn span(&self, id: u32) -> Span {
        self.node(id)
            .map_or(Span { start: 0, end: 0 }, |node| Span {
                start: node.start,
                end: node.end,
            })
    }

    fn best_children(&self, id: u32) -> &[u32] {
        self.node(id)
            .map_or(&[], |node| self.nodes.derivation(node.first).1)
    }

    fn error_meta(&self, id: u32) -> ErrorMeta {
        let mark = self.node(id).map(|node| node.mark);
        let (missing, is_error) = (mark == Some(Mark::Missing), mark == Some(Mark::Skipped));
        ErrorMeta {
            missing,
            is_error,
            cost: u32::from(missing || is_error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(nodes: &Nodes, id: NodeId) -> Vec<(Option<u16>, Vec<NodeId>)> {
        nodes
            .derivations(id)
            .map(|(rule, children)| (rule.map(|rule| rule.0), children.to_vec()))
            .collect()
    }

    #[test]
    fn derivations_keep_their_order_and_outlast_a_trial() {
        let mut nodes = Nodes::default();
        let leaf = nodes.push(SymbolId(1), (0, 1), None, []);
        let node = nodes.push(SymbolId(2), (0, 1), Some(RuleId(0)), [leaf]);
        let other = nodes.push(SymbolId(2), (0, 1), Some(RuleId(5)), []);
        nodes.add_derivation(node, Some(RuleId(1)), [leaf, leaf]);
        nodes.add_derivation(other, Some(RuleId(6)), [leaf]);
        nodes.add_derivation(node, Some(RuleId(u16::MAX)), []);
        let expected = vec![
            (Some(0), vec![leaf]),
            (Some(1), vec![leaf, leaf]),
            (Some(u16::MAX), vec![]),
        ];
        assert_eq!(listed(&nodes, node), expected);
        assert_eq!(listed(&nodes, leaf), [(None, vec![])]);

        let sizes = nodes.sizes();
        let trial = nodes.push(SymbolId(3), (0, 1), Some(RuleId(2)), [node]);
        nodes.add_derivation(trial, Some(RuleId(3)), [other]);
        nodes.set_cyclic(trial);
        nodes.truncate(sizes);
        assert!(!nodes.any_cyclic());
        assert_eq!(nodes.next_id(), trial);
        assert_eq!(listed(&nodes, node), expected);
        assert_eq!(
            listed(&nodes, other),
            [(Some(5), vec![]), (Some(6), vec![leaf])]
        );
    }

    #[test]
    fn the_forest_leaves_out_what_no_root_holds() {
        let mut nodes = Nodes::default();
        let unused = nodes.push(SymbolId(1), (0, 1), None, []);
        nodes.set_cyclic(unused);
        let missing = nodes.push_missing(SymbolId(1), 0);
        let root = nodes.push(SymbolId(2), (0, 1), Some(RuleId(0)), [missing]);
        assert_eq!(nodes.keep_below(&[unused, root]), Err(unused));
        assert_eq!(nodes.keep_below(&[root]), Ok(()));
        let forest = nodes.into_forest(vec![root]);
        let view = forest.view();
        assert_eq!(view.roots(), [root]);
        assert_eq!(view.best_children(root), [missing]);
        assert!(view.error_meta(missing).missing);
        assert_eq!((view.kind(unused), view.kind(missing)), (0, 1));
    }
}
