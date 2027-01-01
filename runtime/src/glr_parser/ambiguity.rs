//! Ambiguous-parse summaries and deterministic selection helpers.

use super::ParseStack;
use crate::subtree::Subtree;
use adze_ir::SymbolId;
use std::ops::Range;

/// Summary of retained complete alternatives for an ambiguous GLR parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmbiguitySummary {
    /// Byte span covered by the complete alternatives.
    pub span: Range<usize>,
    /// Retained complete alternatives in canonical deterministic order.
    pub alternatives: Vec<AlternativeSummary>,
    /// Index of the selected alternative within [`Self::alternatives`].
    ///
    /// `None` if the document's tree is not known to be among them. In a
    /// grammar imported from Tree-sitter, that is so for text with a mistake,
    /// which the alternatives repair in another way than the document. It can
    /// also happen in text with more alternatives than are listed, if
    /// Tree-sitter's tree is not the one with the best rank.
    pub selected: Option<usize>,
    /// Reason the selected alternative won.
    pub selection_reason: SelectionReason,
}

/// Public metadata for one retained complete GLR parse alternative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlternativeSummary {
    /// Index within the ambiguity summary.
    pub index: usize,
    /// Root symbol of this complete alternative.
    pub root_symbol: SymbolId,
    /// Byte span covered by this complete alternative.
    pub span: Range<usize>,
    /// Dynamic-precedence score accumulated for this parse version.
    pub dynamic_precedence: i32,
    /// Whether this parse version entered error recovery.
    pub in_error: bool,
    /// Error/recovery cost for this parse version.
    pub cost: usize,
    /// Structural node count for this retained alternative tree.
    pub node_count: usize,
}

/// Reason the GLR runtime selected one complete alternative.
///
/// Later releases can add reasons, so a `match` outside this crate needs a
/// wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SelectionReason {
    /// Only one complete parse was retained.
    SingleParse,
    /// Parse-version comparison selected a lower-cost non-error path.
    ErrorCost,
    /// Parse-version comparison selected higher dynamic precedence.
    DynamicPrecedence,
    /// Parse versions tied and the stable structural key selected a tree.
    StableStructuralTieBreak,
    /// Parse versions tied in a grammar imported from Tree-sitter, and the
    /// tree that Tree-sitter's stack order keeps was selected.
    TreeSitterOrder,
}

type SelectionEntry = (usize, usize, u16, u16, usize);
pub(super) type SubtreeSelectionKey = Vec<SelectionEntry>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SelectedCompleteStack {
    pub(super) stack_index: usize,
    pub(super) reason: SelectionReason,
}

/// Keep the canonical preorder for summary keys and for selecting a winner.
/// A comparison only needs the prefix through the first difference.
pub(crate) fn selection_entries(node: &Subtree) -> impl Iterator<Item = SelectionEntry> + '_ {
    enum Step<'a> {
        Edge(&'a crate::subtree::ChildEdge),
        Node(&'a Subtree),
    }
    let mut pending = vec![Step::Node(node)];
    // Compare display aliases only after the complete structural prefix.
    // Equivalent syntax can result from two different aliased reductions.
    // Public IDs and preorder edge positions are stable across rule order.
    let mut aliases = std::collections::VecDeque::new();
    let mut position = 0;
    std::iter::from_fn(move || {
        let Some(step) = pending.pop() else {
            return aliases.pop_front();
        };
        Some(match step {
            Step::Edge(edge) => {
                if let Some(alias) = edge.display_alias() {
                    aliases.push_back((usize::MAX, position, alias.0, 2, 0));
                }
                position += 1;
                (usize::MAX, usize::MAX, edge.field_id, 0, 0)
            }
            Step::Node(current) => {
                for edge in current.children.iter().rev() {
                    pending.push(Step::Node(&edge.subtree));
                    pending.push(Step::Edge(edge));
                }
                (
                    current.node.byte_range.start,
                    current.node.byte_range.end,
                    current.node.symbol_id.0,
                    u16::from(current.node.is_error),
                    current.children.len(),
                )
            }
        })
    })
}

/// Compare the same keys as [`subtree_selection_key`] without storing them.
/// `aliases_follow` compares them as parts of a larger tree's key, which goes
/// on with an alias from a later edge.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
pub(crate) fn compare_subtrees(
    left: &Subtree,
    right: &Subtree,
    aliases_follow: bool,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let entry = |tree: &Subtree| {
        (
            tree.node.byte_range.start,
            tree.node.byte_range.end,
            tree.node.symbol_id.0,
            tree.node.is_error,
            tree.children.len(),
        )
    };
    // Equal structure so far keeps both preorders in step, so walk them
    // together. Derivations of one node share most subtrees, and a shared one
    // has equal entries at equal positions.
    let mut pending = vec![(left, right)];
    let mut rows = Vec::new();
    // The first edge whose aliases differ, compared only after all structure.
    let mut aliases = Ordering::Equal;
    let mut one_sided = false;
    loop {
        if let Some((left, right)) = pending.pop()
            && !std::ptr::eq(left, right)
        {
            let order = entry(left).cmp(&entry(right));
            if order.is_ne() {
                return order;
            }
            rows.push(left.children.iter().zip(&right.children));
        }
        let Some(row) = rows.last_mut() else {
            break;
        };
        let Some((left, right)) = row.next() else {
            rows.pop();
            continue;
        };
        let order = left.field_id.cmp(&right.field_id);
        if order.is_ne() {
            return order;
        }
        if aliases.is_eq() {
            let shown = (left.display_alias(), right.display_alias());
            (aliases, one_sided) = match shown {
                (Some(left), Some(right)) => (left.0.cmp(&right.0), false),
                // The other key goes on with a later edge's alias, if any.
                (Some(_), None) => (Ordering::Less, true),
                (None, Some(_)) => (Ordering::Greater, true),
                (None, None) => (Ordering::Equal, false),
            };
        }
        pending.push((&*left.subtree, &*right.subtree));
    }
    if one_sided && !aliases_follow {
        // Without a later alias the other key ends here and sorts first.
        // Only the complete keys tell.
        return selection_entries(left).cmp(selection_entries(right));
    }
    aliases
}

pub(super) fn precedes(left: &Subtree, right: &Subtree) -> bool {
    selection_entries(left).lt(selection_entries(right))
}

pub(crate) fn subtree_selection_key(node: &Subtree) -> SubtreeSelectionKey {
    selection_entries(node).collect()
}

type AlternativeCanonicalKey = (
    SubtreeSelectionKey,
    i32,
    usize,
    bool,
    u16,
    usize,
    usize,
    usize,
);

fn alternative_canonical_key(
    alternative: &AlternativeSummary,
    structural_key: SubtreeSelectionKey,
) -> AlternativeCanonicalKey {
    (
        structural_key,
        alternative.dynamic_precedence,
        alternative.cost,
        alternative.in_error,
        alternative.root_symbol.0,
        alternative.node_count,
        alternative.span.start,
        alternative.span.end,
    )
}

/// Sort retained alternatives into a canonical deterministic order and drop
/// exact duplicates.
///
/// Two alternatives are duplicates only when their structural keys and every
/// serialized summary field agree; alternatives that share a summary but have
/// different tree structures are retained. `selected` indexes into
/// `alternatives` on input and is remapped to the canonical position of the
/// same alternative on output.
pub(crate) fn canonicalize_alternatives(
    alternatives: Vec<AlternativeSummary>,
    structural_keys: Vec<SubtreeSelectionKey>,
    selected: Option<usize>,
) -> (Vec<AlternativeSummary>, Option<usize>) {
    let (alternatives, selected) = canonicalize_alternative_entries(
        alternatives
            .into_iter()
            .zip(structural_keys)
            .map(|(alternative, key)| (alternative, key, ()))
            .collect(),
        selected,
    );
    (
        alternatives
            .into_iter()
            .map(|(alternative, _)| alternative)
            .collect(),
        selected,
    )
}

/// Payload-carrying form of [`canonicalize_alternatives`]: each alternative
/// keeps an attached value (for example its parse tree) through sorting and
/// deduplication, so every API that reports alternatives shares one index
/// space.
pub(crate) fn canonicalize_alternative_entries<T>(
    entries: Vec<(AlternativeSummary, SubtreeSelectionKey, T)>,
    selected: Option<usize>,
) -> (Vec<(AlternativeSummary, T)>, Option<usize>) {
    let selected_key = selected.and_then(|index| {
        entries
            .get(index)
            .map(|(alternative, key, _)| alternative_canonical_key(alternative, key.clone()))
    });

    let mut keyed: Vec<(AlternativeCanonicalKey, AlternativeSummary, T)> = entries
        .into_iter()
        .map(|(alternative, key, payload)| {
            (
                alternative_canonical_key(&alternative, key),
                alternative,
                payload,
            )
        })
        .collect();
    keyed.sort_by(|left, right| left.0.cmp(&right.0));

    keyed.dedup_by(|right, left| right.0 == left.0);

    let selected =
        selected_key.and_then(|key| keyed.iter().position(|(candidate, _, _)| *candidate == key));

    let alternatives = keyed
        .into_iter()
        .enumerate()
        .map(|(index, (_, mut alternative, payload))| {
            alternative.index = index;
            (alternative, payload)
        })
        .collect();

    (alternatives, selected)
}

pub(crate) fn subtree_node_count(node: &Subtree) -> usize {
    let mut count = 0usize;
    let mut pending = vec![node];
    while let Some(current) = pending.pop() {
        count += 1;
        pending.extend(current.children.iter().map(|edge| &*edge.subtree));
    }
    count
}

pub(super) fn version_selection_reason(left: &ParseStack, right: &ParseStack) -> SelectionReason {
    if left.version.in_error != right.version.in_error || left.version.cost != right.version.cost {
        return SelectionReason::ErrorCost;
    }

    if left.version.dynamic_prec != right.version.dynamic_prec {
        return SelectionReason::DynamicPrecedence;
    }

    SelectionReason::StableStructuralTieBreak
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alternative(index: usize) -> AlternativeSummary {
        AlternativeSummary {
            index,
            root_symbol: SymbolId(6),
            span: 0..9,
            dynamic_precedence: 0,
            in_error: false,
            cost: 0,
            node_count: 10,
        }
    }

    fn key(seed: usize) -> SubtreeSelectionKey {
        vec![(0, 9, 6, 0, 2), (seed, seed + 1, 3, 0, 0)]
    }

    #[test]
    fn canonicalize_alternatives_collapses_exact_duplicates_and_remaps_selected() {
        let (alternatives, selected) = canonicalize_alternatives(
            vec![alternative(0), alternative(1), alternative(2)],
            vec![key(1), key(1), key(2)],
            Some(1),
        );

        assert_eq!(alternatives.len(), 2);
        assert_eq!(alternatives[0].index, 0);
        assert_eq!(alternatives[1].index, 1);
        assert_eq!(selected, Some(0));
    }

    #[test]
    fn canonicalize_alternatives_keeps_structurally_distinct_alternatives_in_key_order() {
        let (alternatives, selected) = canonicalize_alternatives(
            vec![alternative(0), alternative(1)],
            vec![key(9), key(2)],
            Some(0),
        );

        assert_eq!(alternatives.len(), 2);
        assert_eq!(selected, Some(1));
    }

    #[test]
    fn canonicalize_alternatives_collapses_to_one_when_all_keys_match() {
        let (alternatives, selected) = canonicalize_alternatives(
            vec![alternative(0), alternative(1)],
            vec![key(4), key(4)],
            Some(0),
        );

        assert_eq!(alternatives.len(), 1);
        assert_eq!(selected, Some(0));
    }

    #[cfg(all(feature = "glr", feature = "pure-rust"))]
    #[test]
    fn lock_step_comparison_matches_the_complete_keys() {
        use crate::subtree::{ChildEdge, EdgeAlias, FIELD_NONE, SubtreeNode};
        use std::sync::Arc;

        fn node(symbol: u16, children: Vec<ChildEdge>) -> Arc<Subtree> {
            let node = SubtreeNode {
                symbol_id: SymbolId(symbol),
                is_error: false,
                byte_range: 0..1,
            };
            Arc::new(Subtree::new_with_fields(node, children))
        }
        fn edge(subtree: Arc<Subtree>, field: u16, alias: u16) -> ChildEdge {
            let mut edge = ChildEdge::new(subtree, field);
            edge.alias = EdgeAlias::Resolved((alias > 0).then_some(SymbolId(alias)));
            edge
        }

        // Every choice of alias for three edges, over a few structures. One
        // subtree is shared between trees, as in a packed forest.
        let shared = node(3, vec![edge(node(1, vec![]), FIELD_NONE, 7)]);
        let mut trees = Vec::new();
        for (symbol, field) in [(1, FIELD_NONE), (2, FIELD_NONE), (1, 5)] {
            for aliases in 0..27 {
                let inner = edge(node(symbol, vec![]), FIELD_NONE, aliases / 3 % 3);
                let first = edge(node(4, vec![inner]), FIELD_NONE, aliases / 9);
                let last = edge(shared.clone(), field, aliases % 3);
                trees.push(node(6, vec![first, last]));
            }
        }
        trees.push(node(6, vec![]));
        let followed = |tree: &Arc<Subtree>| {
            let last = edge(node(1, vec![]), FIELD_NONE, 1);
            node(9, vec![edge(tree.clone(), FIELD_NONE, 0), last])
        };
        for left in &trees {
            for right in &trees {
                assert_eq!(
                    compare_subtrees(left, right, false),
                    subtree_selection_key(left).cmp(&subtree_selection_key(right)),
                    "{left:?} {right:?}"
                );
                assert_eq!(
                    compare_subtrees(left, right, true),
                    subtree_selection_key(&followed(left))
                        .cmp(&subtree_selection_key(&followed(right))),
                    "{left:?} {right:?}"
                );
            }
        }
    }
}
