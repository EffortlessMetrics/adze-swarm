//! Put visible extras, such as comments, back into the selected tree.
//!
//! The driver never sees an extra, because the lexer steps over it on the way
//! to the next token. The LR engine keeps extras as children, so this restores
//! the same nodes: an extra belongs to the innermost node that has children
//! on both sides of it, and an extra at either end of the input to the root.

use crate::pure_parser::TSLanguage;
use crate::subtree::{ChildEdge, Subtree, SubtreeNode};
use adze_ir::SymbolId;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// Extras by start byte. Branches may lex the same bytes more than once.
#[derive(Default)]
pub(super) struct SkippedExtras(BTreeMap<usize, (usize, u16)>);

impl SkippedExtras {
    pub(super) fn record(&mut self, language: &TSLanguage, symbol: u16, span: Range<usize>) {
        if u32::from(symbol) >= language.symbol_count || language.symbol_metadata.is_null() {
            return;
        }
        // SAFETY: `symbol < symbol_count`, and the metadata array has
        // `symbol_count` entries.
        let visible = unsafe { *language.symbol_metadata.add(usize::from(symbol)) & 0x01 != 0 };
        if visible {
            self.0.insert(span.start, (span.end, symbol));
        }
    }

    fn within(&self, gap: Range<usize>) -> impl Iterator<Item = ChildEdge> + '_ {
        let end = gap.end;
        // An inverted range would panic. It has no room for an extra.
        let gap = gap.start..gap.end.max(gap.start);
        // Another reading can stop inside an extra of this one and find a
        // different extra there. The reading of this tree has them end to end.
        let mut free = gap.start;
        self.0
            .range(gap)
            .filter(move |&(&start, &(stop, _))| {
                let fits = start >= free && stop <= end;
                if fits {
                    free = stop;
                }
                fits
            })
            .map(|(&start, &(stop, symbol))| {
                ChildEdge::new_without_field(Arc::new(Subtree::new(
                    SubtreeNode {
                        symbol_id: SymbolId(symbol),
                        is_error: false,
                        byte_range: start..stop,
                    },
                    Vec::new(),
                )))
            })
    }

    /// Restore the extras between the children of one node. A child without
    /// text was reduced after the parser had passed the extra, so it follows.
    pub(super) fn between(&self, children: Vec<ChildEdge>) -> Vec<ChildEdge> {
        if self.0.is_empty() || children.len() < 2 {
            return children;
        }
        let mut result = Vec::with_capacity(children.len());
        let mut end = None;
        let mut empty = Vec::new();
        for child in children {
            let span = child.subtree.node.byte_range.clone();
            if span.is_empty() {
                empty.push(child);
                continue;
            }
            if let Some(end) = end {
                result.extend(self.within(end..span.start));
            }
            result.append(&mut empty);
            end = Some(span.end);
            result.push(child);
        }
        if let (Some(end), Some(last)) = (end, empty.last()) {
            // The parent goes on from the last child, so take all of them here.
            result.extend(self.within(end..last.subtree.node.byte_range.start));
        }
        result.append(&mut empty);
        result
    }

    /// Restore the extras around the whole tree and widen the root over them.
    /// Like the root of the LR engine, it always reaches the end of the input.
    pub(super) fn around(&self, root: Arc<Subtree>, input: usize) -> Arc<Subtree> {
        let span = root.node.byte_range.clone();
        let before: Vec<_> = self.within(0..span.start).collect();
        let after: Vec<_> = self.within(span.end..input).collect();
        if before.is_empty() && after.is_empty() && span.end >= input {
            return root;
        }
        let mut root = Arc::unwrap_or_clone(root);
        let start = before
            .first()
            .map(|edge| edge.subtree.node.byte_range.start);
        root.node.byte_range = start.unwrap_or(span.start)..span.end.max(input);
        root.children = before
            .into_iter()
            .chain(std::mem::take(&mut root.children))
            .chain(after)
            .collect();
        Arc::new(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extra_goes_before_the_empty_children_that_follow_it() {
        let child = |range: Range<usize>| {
            ChildEdge::new_without_field(Arc::new(Subtree::new(
                SubtreeNode {
                    symbol_id: SymbolId(1),
                    is_error: false,
                    byte_range: range,
                },
                Vec::new(),
            )))
        };
        let extras = SkippedExtras([(1, (2, 7)), (3, (4, 7))].into());
        let spans = |children: Vec<ChildEdge>| {
            let children = extras.between(children);
            let node = |edge: &ChildEdge| edge.subtree.node.clone();
            children
                .iter()
                .map(node)
                .map(|node| (node.symbol_id.0, node.byte_range))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            spans(vec![child(0..1), child(2..2)]),
            [(1, 0..1), (7, 1..2), (1, 2..2)]
        );
        assert_eq!(
            spans(vec![child(0..1), child(3..3), child(2..3), child(4..4)]),
            [
                (1, 0..1),
                (7, 1..2),
                (1, 3..3),
                (1, 2..3),
                (7, 3..4),
                (1, 4..4)
            ]
        );
        assert_eq!(
            spans(vec![child(0..1), child(1..1), child(3..3)]),
            [(1, 0..1), (7, 1..2), (1, 1..1), (1, 3..3)]
        );
        // The parent restores an extra after an empty child.
        assert_eq!(
            spans(vec![child(0..1), child(1..1)]),
            [(1, 0..1), (1, 1..1)]
        );
    }

    // `a<b<//*c*/`: one reading takes `<` and a line comment, another takes
    // `</` and finds a block comment one byte later.
    #[test]
    fn an_extra_inside_another_one_belongs_to_a_different_reading() {
        let extras = SkippedExtras([(4, (10, 7)), (5, (10, 8)), (10, (12, 8))].into());
        let found = |gap: Range<usize>| {
            let nodes = extras.within(gap).map(|edge| edge.subtree.node.clone());
            nodes
                .map(|node| (node.symbol_id.0, node.byte_range))
                .collect::<Vec<_>>()
        };
        assert_eq!(found(4..12), [(7, 4..10), (8, 10..12)]);
        assert_eq!(found(5..12), [(8, 5..10), (8, 10..12)]);
    }
}
