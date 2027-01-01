//! Walks the old tree during a parse after an edit, as in Tree-sitter's
//! `reusable_node.h`, and compares included ranges.

use crate::abi::TSRange;
use crate::length::Length;
use crate::subtree::Subtree;

#[derive(Clone, Copy)]
struct Entry {
    tree: Subtree,
    child_index: u32,
    byte_offset: u32,
}

/// `ReusableNode`: a place in the old tree.
#[derive(Default)]
pub(crate) struct ReusableNode {
    stack: Vec<Entry>,
    /// The last token of the external scanner before this place.
    pub(crate) last_external_token: Subtree,
}

impl ReusableNode {
    /// `reusable_node_clear`.
    pub(crate) fn clear(&mut self) {
        self.stack.clear();
        self.last_external_token = Subtree::NULL;
    }

    /// `reusable_node_tree`.
    #[inline]
    pub(crate) fn tree(&self) -> Subtree {
        self.stack.last().map_or(Subtree::NULL, |entry| entry.tree)
    }

    /// `reusable_node_byte_offset`.
    #[inline]
    pub(crate) fn byte_offset(&self) -> u32 {
        self.stack
            .last()
            .map_or(u32::MAX, |entry| entry.byte_offset)
    }

    /// `reusable_node_advance`.
    pub(crate) fn advance(&mut self) {
        let Some(last) = self.stack.pop() else {
            return;
        };
        if last.tree.has_external_tokens() {
            self.last_external_token = last.tree.last_external_token();
        }
        let byte_offset = last.byte_offset.wrapping_add(last.tree.total_bytes());
        let mut child_index = last.child_index + 1;
        while let Some(parent) = self.stack.last() {
            if let Some(&tree) = parent.tree.children().get(child_index as usize) {
                self.stack.push(Entry {
                    tree,
                    child_index,
                    byte_offset,
                });
                return;
            }
            child_index = parent.child_index + 1;
            self.stack.pop();
        }
    }

    /// `reusable_node_descend`.
    pub(crate) fn descend(&mut self) -> bool {
        let Some(last) = self.stack.last() else {
            return false;
        };
        let Some(&tree) = last.tree.children().first() else {
            return false;
        };
        let byte_offset = last.byte_offset;
        self.stack.push(Entry {
            tree,
            child_index: 0,
            byte_offset,
        });
        true
    }

    /// `reusable_node_advance_past_leaf`.
    pub(crate) fn advance_past_leaf(&mut self) {
        while self.descend() {}
        self.advance();
    }

    /// `reusable_node_reset`. It never gives the root, for that has another
    /// structure than the nodes that the parser makes.
    pub(crate) fn reset(&mut self, tree: Subtree) {
        self.clear();
        self.stack.push(Entry {
            tree,
            child_index: 0,
            byte_offset: 0,
        });
        if !self.descend() {
            self.clear();
        }
    }
}

/// `ts_range_array_intersects`.
pub(crate) fn ranges_intersect(ranges: &[TSRange], start: u32, end: u32) -> bool {
    (ranges.iter())
        .find(|range| range.end_byte > start)
        .is_some_and(|range| range.start_byte < end)
}

/// `ts_range_array_get_changed_ranges`: the text that is in only one of both.
pub(crate) fn range_differences(old: &[TSRange], new: &[TSRange], result: &mut Vec<TSRange>) {
    // The next place where a list goes into a range or out of it.
    let next = |ranges: &[TSRange], index: usize, is_inside: bool| match ranges.get(index) {
        Some(range) if is_inside => Length {
            bytes: range.end_byte,
            extent: range.end_point,
        },
        Some(range) => Length {
            bytes: range.start_byte,
            extent: range.start_point,
        },
        None => Length::MAX,
    };
    let (mut old_index, mut new_index) = (0, 0);
    let (mut in_old, mut in_new) = (false, false);
    let mut position = Length::ZERO;
    while old_index < old.len() || new_index < new.len() {
        let old_next = next(old, old_index, in_old);
        let new_next = next(new, new_index, in_new);
        let end = if old_next.bytes < new_next.bytes {
            old_next
        } else {
            new_next
        };
        if in_old != in_new {
            add_range(result, position, end);
        }
        if old_next.bytes <= new_next.bytes {
            old_index += usize::from(in_old);
            in_old = !in_old;
        }
        if new_next.bytes <= old_next.bytes {
            new_index += usize::from(in_new);
            in_new = !in_new;
        }
        position = end;
    }
}

/// `ts_range_array_add`.
fn add_range(ranges: &mut Vec<TSRange>, start: Length, end: Length) {
    if let Some(last) = ranges.last_mut()
        && start.bytes <= last.end_byte
    {
        last.end_byte = end.bytes;
        last.end_point = end.extent;
        return;
    }
    if start.bytes < end.bytes {
        ranges.push(TSRange {
            start_point: start.extent,
            end_point: end.extent,
            start_byte: start.bytes,
            end_byte: end.bytes,
        });
    }
}
