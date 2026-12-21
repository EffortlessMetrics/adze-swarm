//! Arena-allocated parse tree node
//!
//! This module provides the `Node<'arena>` type, a lightweight wrapper
//! around arena-allocated `TreeNodeData`. Node provides a safe, ergonomic
//! API for traversing parse trees without manual handle management.
#![cfg_attr(
    feature = "pure-rust",
    doc = r#"

# Example

With `pure-rust` enabled, [`Tree::root_node`](crate::parser_v4::Tree::root_node)
returns a borrowed [`Node`](crate::node::Node). This example checks child
ranges using the grammar from [`Parser::with_arena_capacity`](crate::parser_v4::Parser::with_arena_capacity).

```
# use adze::parser_v4::Parser;
# use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
# use adze_ir::builder::GrammarBuilder;
# let mut grammar = GrammarBuilder::new("letter").token("a", "a").rule("start", vec!["a"]).start("start").build();
# grammar.normalize();
# let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
# let table = build_lr1_automaton(&grammar, &sets).unwrap();
# let mut parser = Parser::with_arena_capacity(grammar, table, "letter".to_owned(), 2048);
let tree = parser.parse("a").unwrap();
let root = tree.root_node();
assert_eq!(root.byte_range(), (0, 1));
assert_eq!(root.child_count(), 1);
for child in root.children() {
    assert!(child.start_byte() >= root.start_byte());
    assert!(child.end_byte() <= root.end_byte());
}
```
"#
)]

use crate::arena_allocator::{NodeHandle, TreeArena};
use crate::tree_node_data::TreeNodeData;

/// A node in the parse tree
///
/// Node is a lightweight wrapper around a NodeHandle that provides
/// safe access to arena-allocated TreeNodeData. The lifetime parameter
/// ties the node to the arena, preventing use-after-free.
///
/// # Lifetime
///
/// The `'arena` lifetime ensures nodes cannot outlive the arena
/// they reference. This is enforced at compile time with zero
/// runtime overhead.
///
/// # Size
///
/// Node is 16 bytes on 64-bit systems:
/// - NodeHandle: 8 bytes (u32 + u32)
/// - &'arena TreeArena: 8 bytes (pointer)
///
/// # Copy Semantics
///
/// Node implements Copy because it only contains:
/// - A handle (Copy)
/// - A reference (Copy)
///
/// This allows efficient passing and duplication without clone().
#[derive(Copy, Clone, Debug)]
pub struct Node<'arena> {
    handle: NodeHandle,
    arena: &'arena TreeArena,
}

impl<'arena> Node<'arena> {
    /// Create a new node from handle and arena reference
    ///
    /// # Safety
    ///
    /// Internal use only. Handle must be valid for the arena.
    /// This is enforced by only exposing this method within the crate.
    pub(crate) fn new(handle: NodeHandle, arena: &'arena TreeArena) -> Self {
        Node { handle, arena }
    }

    /// Borrow the symbol, half-open byte range and ordered children from this
    /// tree. The reference remains valid for the lifetime of the arena borrow.
    ///
    /// This low-level adapter does not populate named, missing, extra or
    /// error flags, named child counts or field IDs.
    pub fn data(&self) -> &'arena TreeNodeData {
        self.arena.get(self.handle).get_ref().data()
    }

    /// Get the node's symbol/kind ID
    ///
    /// # Performance
    ///
    /// O(1) - delegates to TreeNodeData::symbol().
    pub fn symbol(&self) -> u16 {
        self.data().symbol()
    }

    /// Get the node's byte range in the source
    ///
    /// Returns `(start_byte, end_byte)` with an exclusive end. Offsets are
    /// measured in bytes, including for multibyte UTF-8 text.
    ///
    /// # Performance
    ///
    /// O(1) - delegates to TreeNodeData::byte_range().
    pub fn byte_range(&self) -> (u32, u32) {
        self.data().byte_range()
    }

    /// Get start byte position
    ///
    /// # Performance
    ///
    /// O(1) - direct field access via data().
    pub fn start_byte(&self) -> u32 {
        self.byte_range().0
    }

    /// Get end byte position
    ///
    /// # Performance
    ///
    /// O(1) - direct field access via data().
    pub fn end_byte(&self) -> u32 {
        self.byte_range().1
    }

    /// Named status is unavailable in the arena view. Returns `false`.
    pub fn is_named(&self) -> bool {
        false
    }

    /// Missing-node status is unavailable in the arena view. Returns `false`.
    pub fn is_missing(&self) -> bool {
        false
    }

    /// Extra-node status is unavailable in the arena view. Returns `false`.
    pub fn is_extra(&self) -> bool {
        false
    }

    /// The arena view has no per-node error flags. This returns `false` even
    /// on recovered trees. Use the tree's `error_count()` for the whole parse.
    pub fn has_error(&self) -> bool {
        false
    }

    /// Get child count
    ///
    /// Returns the total number of children, including both named
    /// and anonymous children.
    ///
    /// # Performance
    ///
    /// O(1) - delegates to TreeNodeData::child_count().
    pub fn child_count(&self) -> usize {
        self.data().child_count()
    }

    /// Get named child count
    ///
    /// Returns zero because the arena view has no named-node metadata.
    ///
    /// # Performance
    ///
    /// O(1) - direct field access via data().
    pub fn named_child_count(&self) -> usize {
        self.data().named_child_count()
    }

    /// Get child by index
    ///
    /// Returns None if index >= child_count().
    ///
    /// # Performance
    ///
    /// O(1) - array index + Node creation.
    pub fn child(&self, index: usize) -> Option<Node<'arena>> {
        self.data()
            .child(index)
            .map(|handle| Node::new(handle, self.arena))
    }

    /// Get named child by index
    ///
    /// Returns `None` because the arena view has no named-node metadata.
    ///
    /// # Performance
    ///
    /// O(1).
    pub fn named_child(&self, _index: usize) -> Option<Node<'arena>> {
        None
    }

    /// Get field ID if this node has one.
    ///
    /// Field IDs are not tracked in the current arena-backed tree.
    ///
    /// Field IDs are used for named fields in the grammar.
    ///
    /// # Performance
    ///
    /// O(1) - direct field access via data().
    pub fn field_id(&self) -> Option<u16> {
        self.data().field_id()
    }

    /// Iterate over all children
    ///
    /// Returns an iterator that yields all children in order.
    ///
    /// # Performance
    ///
    /// O(1) to create iterator, O(n) to consume.
    pub fn children(&self) -> NodeChildren<'arena> {
        NodeChildren {
            handles: self.data().children(),
            arena: self.arena,
            index: 0,
        }
    }

    /// Iterate over named children only
    ///
    /// This iterator is empty because the arena view has no named-node metadata.
    ///
    /// # Performance
    ///
    /// O(1) to create iterator, O(n) to consume (filters all children).
    pub fn named_children(&self) -> NamedChildren<'arena> {
        NamedChildren {
            inner: self.children(),
        }
    }
}

/// Iterator over all children of a node
///
/// Created by `Node::children()`.
#[derive(Clone)]
pub struct NodeChildren<'arena> {
    handles: &'arena [NodeHandle],
    arena: &'arena TreeArena,
    index: usize,
}

impl<'arena> Iterator for NodeChildren<'arena> {
    type Item = Node<'arena>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index < self.handles.len() {
            let handle = self.handles[self.index];
            self.index += 1;
            Some(Node::new(handle, self.arena))
        } else {
            None
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.handles.len() - self.index;
        (remaining, Some(remaining))
    }
}

impl<'arena> ExactSizeIterator for NodeChildren<'arena> {
    fn len(&self) -> usize {
        self.handles.len() - self.index
    }
}

/// Iterator over named children only
///
/// Created by `Node::named_children()`.
#[derive(Clone)]
pub struct NamedChildren<'arena> {
    inner: NodeChildren<'arena>,
}

impl<'arena> Iterator for NamedChildren<'arena> {
    type Item = Node<'arena>;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.find(|node| node.is_named())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_node_size() {
        use std::mem::size_of;
        assert_eq!(size_of::<Node>(), 16, "Node should be 16 bytes");
    }

    #[test]
    fn test_node_is_copy() {
        // This test compiles if Node is Copy
        fn takes_copy<T: Copy>(_: T) {}

        let mut arena = TreeArena::new();
        // Use TreeNode::leaf() which matches arena.alloc() signature
        let handle = arena.alloc(crate::arena_allocator::TreeNode::leaf(42));
        let node = Node::new(handle, &arena);

        takes_copy(node);
    }

    #[test]
    fn test_node_data_borrows_one_arena_record() {
        let mut arena = TreeArena::new();
        let handle = arena.alloc(crate::arena_allocator::TreeNode::leaf(42));
        let node = Node::new(handle, &arena);

        let data = node.data();
        let data2 = node.data();
        assert_eq!(data.symbol(), 42);
        assert_eq!(data2.symbol(), 42);
        assert!(std::ptr::eq(data, data2));
    }

    #[test]
    fn test_node_children_iterate_from_tree_node() {
        let mut arena = TreeArena::new();
        let child = arena.alloc(crate::arena_allocator::TreeNode::leaf(7));
        let handle = arena.alloc(crate::arena_allocator::TreeNode::branch(vec![child]));
        let node = Node::new(handle, &arena);

        let children: Vec<_> = node.children().collect::<Vec<_>>();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].symbol(), 7);
    }
}
