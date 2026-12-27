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
        self.0
            .range(gap)
            .filter(move |(_, (stop, _))| *stop <= end)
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
