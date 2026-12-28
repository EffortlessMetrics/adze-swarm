//! Put visible extras, such as comments, back into the selected tree.
//!
//! The driver never sees an extra, because the lexer steps over it on the way
//! to the next token. The LR engine keeps extras as children, so this restores
//! the same nodes: an extra belongs to the innermost node that has children
//! on both sides of it, and an extra at either end of the input to the root.

use crate::pure_parser::TSLanguage;
use crate::subtree::{ChildEdge, EdgeAlias, FIELD_NONE, Subtree, SubtreeNode};
use adze_ir::SymbolId;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// Extras by start byte. Branches may lex the same bytes more than once.
#[derive(Default)]
pub(crate) struct SkippedExtras {
    /// End and, for a visible extra, symbol. The hidden ones are kept because
    /// they show where the next extra of the same reading starts.
    spans: BTreeMap<usize, (usize, Option<u16>)>,
    any_visible: bool,
}

impl SkippedExtras {
    pub(crate) fn record(&mut self, language: &TSLanguage, symbol: u16, span: Range<usize>) {
        if u32::from(symbol) >= language.symbol_count || language.symbol_metadata.is_null() {
            return;
        }
        // SAFETY: `symbol < symbol_count`, and the metadata array has
        // `symbol_count` entries.
        let visible = unsafe { *language.symbol_metadata.add(usize::from(symbol)) & 0x01 != 0 };
        self.any_visible |= visible;
        self.spans
            .insert(span.start, (span.end, visible.then_some(symbol)));
    }

    /// The visible extras of the reading that skipped this gap, as start, end
    /// and symbol. It has them end to end from the start of the gap. An extra
    /// that starts inside one of them belongs to another reading, which
    /// stopped there.
    pub(super) fn spans(&self, gap: Range<usize>) -> impl Iterator<Item = (usize, usize, u16)> {
        let mut at = if self.any_visible { gap.start } else { gap.end };
        std::iter::from_fn(move || {
            while at < gap.end {
                // Error recovery leaves bytes that are not an extra.
                let (&start, &(stop, symbol)) = self.spans.range(at..gap.end).next()?;
                if stop > gap.end {
                    at = start + 1;
                    continue;
                }
                at = stop.max(start + 1);
                if let Some(symbol) = symbol {
                    return Some((start, stop, symbol));
                }
            }
            None
        })
    }

    fn within(&self, gap: Range<usize>) -> impl Iterator<Item = ChildEdge> {
        self.spans(gap).map(|(start, stop, symbol)| ChildEdge {
            subtree: Arc::new(Subtree::new(
                SubtreeNode {
                    symbol_id: SymbolId(symbol),
                    is_error: false,
                    byte_range: start..stop,
                },
                Vec::new(),
            )),
            field_id: FIELD_NONE,
            // No rule names an extra, whatever its place among the children.
            alias: EdgeAlias::Resolved(None),
        })
    }

    /// Restore the extras between the children of one node. A child without
    /// tokens was reduced after the parser had passed the extra, so it follows.
    /// An empty token has its own place, and extras can come after it.
    pub(super) fn between(
        &self,
        language: &TSLanguage,
        children: Vec<ChildEdge>,
    ) -> Vec<ChildEdge> {
        if !self.any_visible || children.len() < 2 {
            return children;
        }
        let mut result = Vec::with_capacity(children.len());
        let mut end = None;
        let mut empty = Vec::new();
        for child in children {
            let span = child.subtree.node.byte_range.clone();
            if span.is_empty() && !has_token(language, &child.subtree) {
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

/// Whether `tree` holds a token. Only called for trees without text.
fn has_token(language: &TSLanguage, tree: &Subtree) -> bool {
    let terminals = language.token_count + language.external_token_count;
    let mut pending = vec![tree];
    while let Some(tree) = pending.pop() {
        if tree.children.is_empty() && u32::from(tree.node.symbol_id.0) < terminals {
            return true;
        }
        pending.extend(tree.children.iter().map(|edge| &*edge.subtree));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skipped<const N: usize>(spans: [(usize, usize, Option<u16>); N]) -> SkippedExtras {
        SkippedExtras {
            spans: spans.map(|(start, end, id)| (start, (end, id))).into(),
            any_visible: true,
        }
    }

    #[test]
    fn an_extra_goes_before_the_empty_children_that_follow_it() {
        const TOKEN: u16 = 1;
        const RULE: u16 = 20;
        const NOTE: u16 = 7;
        let node = |symbol, range: Range<usize>, children| {
            let node = SubtreeNode {
                symbol_id: SymbolId(symbol),
                is_error: false,
                byte_range: range,
            };
            ChildEdge::new_without_field(Arc::new(Subtree::new(node, children)))
        };
        let language = crate::pure_parser::work_budget_tests::eof_unwind_language();
        assert!(u32::from(TOKEN) < language.token_count);
        assert!(u32::from(RULE) >= language.token_count + language.external_token_count);
        let token = |range| node(TOKEN, range, Vec::new());
        let empty = |at| node(RULE, at..at, Vec::new());
        let extras = skipped([(1, 2, Some(NOTE)), (3, 4, Some(NOTE))]);
        let check = |children: Vec<ChildEdge>, expected: &[(u16, Range<usize>)]| {
            let children = extras.between(language, children);
            let found: Vec<_> = children
                .iter()
                .map(|edge| &edge.subtree.node)
                .map(|node| (node.symbol_id.0, node.byte_range.clone()))
                .collect();
            assert_eq!(found, expected);
        };
        check(
            vec![token(0..1), empty(2)],
            &[(TOKEN, 0..1), (NOTE, 1..2), (RULE, 2..2)],
        );
        check(
            vec![token(0..1), empty(3), token(2..3), empty(4)],
            &[
                (TOKEN, 0..1),
                (NOTE, 1..2),
                (RULE, 3..3),
                (TOKEN, 2..3),
                (NOTE, 3..4),
                (RULE, 4..4),
            ],
        );
        check(
            vec![token(0..1), empty(1), empty(3)],
            &[(TOKEN, 0..1), (NOTE, 1..2), (RULE, 1..1), (RULE, 3..3)],
        );
        // The parent restores an extra after an empty child.
        check(vec![token(0..1), empty(1)], &[(TOKEN, 0..1), (RULE, 1..1)]);
        // An empty token stays where the parser read it, alone or in a rule.
        check(
            vec![token(0..1), token(1..1), token(2..3)],
            &[(TOKEN, 0..1), (TOKEN, 1..1), (NOTE, 1..2), (TOKEN, 2..3)],
        );
        check(
            vec![
                token(0..1),
                node(RULE, 1..1, vec![token(1..1).subtree]),
                token(2..3),
            ],
            &[(TOKEN, 0..1), (RULE, 1..1), (NOTE, 1..2), (TOKEN, 2..3)],
        );
        check(
            vec![token(0..1), empty(2), token(2..2), token(2..3)],
            &[
                (TOKEN, 0..1),
                (NOTE, 1..2),
                (RULE, 2..2),
                (TOKEN, 2..2),
                (TOKEN, 2..3),
            ],
        );
    }

    #[test]
    fn an_extra_inside_another_one_belongs_to_a_different_reading() {
        let found = |extras: &SkippedExtras, gap: Range<usize>| {
            let nodes = extras.within(gap).map(|edge| edge.subtree.node.clone());
            nodes
                .map(|node| (node.symbol_id.0, node.byte_range))
                .collect::<Vec<_>>()
        };
        // `a<b<//*c*/`: one reading takes `<` and a line comment, another takes
        // `</` and finds a block comment one byte later.
        let extras = skipped([(4, 10, Some(7)), (5, 10, Some(8)), (10, 12, Some(8))]);
        assert_eq!(found(&extras, 4..12), [(7, 4..10), (8, 10..12)]);
        assert_eq!(found(&extras, 5..12), [(8, 5..10), (8, 10..12)]);
        // `x</*//*/ //right`: one reading takes `<`, a hidden block comment and
        // a line comment. Another takes `</*` and a longer line comment.
        let extras = skipped([
            (2, 8, None),
            (4, 16, Some(7)),
            (8, 9, None),
            (9, 16, Some(7)),
        ]);
        assert_eq!(found(&extras, 2..17), [(7, 9..16)]);
        assert_eq!(found(&extras, 4..17), [(7, 4..16)]);
    }
}
