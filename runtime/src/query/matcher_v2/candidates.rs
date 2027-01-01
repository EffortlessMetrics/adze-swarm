//! The nodes where each pattern of a query can match.
//!
//! A query file has a hundred patterns or more, and most of them fit only a few
//! kinds of nodes. So the tree is listed once, and each pattern is tried only on
//! the nodes of its kinds. This choice can keep a node that does not match, but
//! never leaves out one that does.

use super::{MatchOptions, ViewNode, ranges_overlap, requested_fields};
use crate::query::ast::{NodeTest, PatternChild, PatternNode, Quantifier, Query};
use adze_ir::SymbolId;
use std::collections::HashMap;

/// A place in [`Candidates::nodes`]. That many nodes do not fit in memory, and
/// the lists of a large document take half the space that they do with `usize`.
type Place = u32;

/// The element at this place.
fn at<T: Copy>(list: &[T], place: Place) -> Option<T> {
    list.get(usize::try_from(place).ok()?).copied()
}

pub(super) struct Candidates<'s, V> {
    /// The root and the nodes that a query sees, in document order.
    nodes: Vec<V>,
    /// The place of the node that each one is a child of, as a query sees it.
    parents: Vec<Place>,
    /// The nodes by the kind that the tree shows and by their grammar symbol.
    kinds: Vec<(SymbolId, Place)>,
    /// The nodes that a quoted text can stand for.
    tokens: HashMap<&'s str, Vec<Place>>,
    errors: Vec<Place>,
}

impl<'s, V: ViewNode<'s>> Candidates<'s, V> {
    pub(super) fn new(root: V, options: MatchOptions<'_>) -> Self {
        let mut all = Self {
            nodes: Vec::new(),
            parents: Vec::new(),
            kinds: Vec::new(),
            tokens: HashMap::new(),
            errors: Vec::new(),
        };
        // A generated repetition can nest one helper per list element. Visit in
        // preorder without putting each level on the call stack. Each entry has
        // the next child to visit, as a row can be long too.
        let mut open = Vec::new();
        let mut next = Some((root, 0));
        loop {
            if let Some((node, parent)) = next.take()
                && options
                    .byte_range
                    .is_none_or(|range| ranges_overlap(&node.byte_range(), range))
            {
                // A hidden rule is not part of the tree that a query sees. The
                // root always is.
                let is_root = all.nodes.is_empty();
                let place = if is_root || !node.is_hidden() {
                    all.add(node, parent)
                } else {
                    parent
                };
                if !options.root_only {
                    open.push((node, place, 0..node.child_count()));
                }
            }
            let Some((node, place, children)) = open.last_mut() else {
                break;
            };
            match children.next() {
                Some(index) => next = node.child(index).map(|child| (child, *place)),
                None => {
                    open.pop();
                }
            }
        }
        // The lists live as long as the run.
        all.nodes.shrink_to_fit();
        all.kinds.shrink_to_fit();
        all.parents.shrink_to_fit();
        all.kinds.sort_unstable();
        all
    }

    #[cfg(test)]
    pub(super) fn all(&self) -> &[V] {
        &self.nodes
    }

    /// The place after the last node.
    fn end(&self) -> Place {
        Place::try_from(self.nodes.len()).unwrap_or(Place::MAX)
    }

    fn add(&mut self, node: V, parent: Place) -> Place {
        let place = self.end();
        self.nodes.push(node);
        self.parents.push(parent);
        let (shown, symbol) = (node.shown_symbol(), node.symbol());
        self.kinds.push((shown, place));
        if symbol != shown {
            self.kinds.push((symbol, place));
        }
        let [name, text] = node.token_texts();
        for text in name
            .into_iter()
            .chain(text.filter(|text| name != Some(text)))
        {
            self.tokens.entry(text).or_default().push(place);
        }
        if node.is_error() {
            self.errors.push(place);
        }
        place
    }

    /// The nodes to try a pattern on, in document order. The flag tells the
    /// root from the others.
    pub(super) fn of_pattern(
        &self,
        query: &Query,
        pattern: &PatternNode,
        options: MatchOptions<'_>,
    ) -> impl Iterator<Item = (bool, V)> {
        let places = if let NodeTest::Siblings = pattern.test {
            // A range or the root alone leaves out siblings that can match.
            let is_whole = options.byte_range.is_none() && !options.root_only;
            is_whole.then(|| self.parents_of(query, pattern)).flatten()
        } else if matches!(pattern.test, NodeTest::OneOf(_))
            && matches!(pattern.quantifier, Quantifier::Optional | Quantifier::Star)
        {
            // It matches every other node without a capture.
            None
        } else {
            self.of_node(query, pattern)
        };
        let (all, some) = match places {
            None => (0..self.end(), Vec::new()),
            Some(places) => (0..0, places),
        };
        all.chain(some)
            .filter_map(|place| Some((place == 0, at(&self.nodes, place)?)))
    }

    /// The nodes with a child for a part that a group of siblings needs, and
    /// the root, which is a row of its own.
    fn parents_of(&self, query: &Query, group: &PatternNode) -> Option<Vec<Place>> {
        // A field can belong to a node further below.
        if !requested_fields(group).is_empty() {
            return None;
        }
        let needs =
            |node: &PatternNode| matches!(node.quantifier, Quantifier::One | Quantifier::Plus);
        let needed = group.children.iter().filter(|part| match part {
            PatternChild::Anchor => false,
            PatternChild::Token(_) => true,
            PatternChild::Node(node) => needs(node),
            PatternChild::Field { node, .. } => needs(node),
        });
        let children = needed
            .filter_map(|part| {
                let mut places = Vec::new();
                self.collect_part(query, part, &mut places)
                    .then_some(places)
            })
            .min_by_key(Vec::len)?;
        let parents = children
            .into_iter()
            .filter_map(|child| at(&self.parents, child));
        Some(sorted(parents.chain([0]).collect()))
    }

    /// The nodes that can pass the test of this pattern. `None` if any can.
    fn of_node(&self, query: &Query, pattern: &PatternNode) -> Option<Vec<Place>> {
        let mut places = Vec::new();
        self.collect(query, pattern, &mut places)
            .then(|| sorted(places))
    }

    /// Returns whether the added nodes are all that can match.
    fn collect(&self, query: &Query, pattern: &PatternNode, places: &mut Vec<Place>) -> bool {
        match &pattern.test {
            NodeTest::Kind => {
                places.extend(self.of_kind(pattern.symbol));
                let Some(others) = query.subtype_targets.get(&pattern.symbol) else {
                    return true;
                };
                // A node can stand for a supertype that does not list its kind.
                let is_supertype = |node: &V| node.is_supertype(pattern.symbol);
                if self.nodes.first().is_some_and(is_supertype) {
                    return false;
                }
                places.extend(others.iter().flat_map(|&kind| self.of_kind(kind)));
                true
            }
            NodeTest::Token(text) => {
                places.extend(self.of_token(text));
                true
            }
            NodeTest::Error => {
                places.extend(&self.errors);
                true
            }
            NodeTest::OneOf(branches) => branches
                .iter()
                .all(|branch| self.collect_part(query, branch, places)),
            NodeTest::AnyNamed | NodeTest::Any | NodeTest::Siblings => false,
        }
    }

    fn collect_part(&self, query: &Query, part: &PatternChild, places: &mut Vec<Place>) -> bool {
        match part {
            PatternChild::Anchor => true,
            PatternChild::Token(text) => {
                places.extend(self.of_token(text));
                true
            }
            PatternChild::Node(node) => self.collect(query, node, places),
            PatternChild::Field { node, .. } => self.collect(query, node, places),
        }
    }

    fn of_kind(&self, kind: SymbolId) -> impl Iterator<Item = Place> {
        let start = self.kinds.partition_point(|(other, _)| *other < kind);
        let rest = self.kinds.iter().skip(start);
        rest.take_while(move |(other, _)| *other == kind)
            .map(|(_, place)| *place)
    }

    fn of_token(&self, text: &str) -> &[Place] {
        self.tokens.get(text).map_or(&[], Vec::as_slice)
    }
}

fn sorted(mut places: Vec<Place>) -> Vec<Place> {
    places.sort_unstable();
    places.dedup();
    places
}
