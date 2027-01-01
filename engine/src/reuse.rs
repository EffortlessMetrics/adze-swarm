//! Walks the old tree during a parse after an edit, as in Tree-sitter's
//! `reusable_node.h`.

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

    /// The node that [`Self::advance`] would go to.
    pub(crate) fn next(&self) -> Subtree {
        for pair in self.stack.windows(2).rev() {
            let index = pair[1].child_index as usize + 1;
            if let Some(&tree) = pair[0].tree.children().get(index) {
                return tree;
            }
        }
        Subtree::NULL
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
