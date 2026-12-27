use super::{Node, Visitor, VisitorAction};
use std::collections::VecDeque;
use std::ops::ControlFlow;

/// Walks a parse tree in depth-first, pre-order fashion.
///
/// The walker invokes a [`Visitor`] at each node and uses the provided source
/// bytes to report text for leaf nodes.
pub struct TreeWalker<'a> {
    pub(crate) source: &'a [u8],
}

impl<'a> TreeWalker<'a> {
    /// Creates a new depth-first walker for the given source bytes.
    pub fn new(source: &'a [u8]) -> Self {
        Self { source }
    }

    #[cfg(feature = "pure-rust")]
    fn get_node_text(&self, node: &Node) -> String {
        let start = node.start_byte();
        let end = node.end_byte();
        if start < self.source.len() && end <= self.source.len() && start < end {
            std::str::from_utf8(&self.source[start..end])
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        }
    }

    /// Walk the tree depth-first with the given visitor.
    #[cfg(not(feature = "pure-rust"))]
    pub fn walk<V: Visitor>(&self, root: Node, visitor: &mut V) {
        let _ = self.walk_node(root, visitor);
    }

    /// Walk the tree depth-first with the given visitor.
    ///
    /// Tree depth does not consume call-stack space.
    #[cfg(feature = "pure-rust")]
    pub fn walk<V: Visitor>(&self, root: &Node, visitor: &mut V) {
        // Each open node keeps its unvisited children until it is left.
        let mut open = Vec::new();
        match self.enter(root, visitor) {
            ControlFlow::Break(()) => return,
            ControlFlow::Continue(true) => open.push((root, root.children().iter())),
            ControlFlow::Continue(false) => {}
        }
        while let Some((node, children)) = open.last_mut() {
            if let Some(child) = children.next() {
                match self.enter(child, visitor) {
                    ControlFlow::Break(()) => return,
                    ControlFlow::Continue(true) => open.push((child, child.children().iter())),
                    ControlFlow::Continue(false) => {}
                }
            } else {
                visitor.leave_node(node);
                open.pop();
            }
        }
    }

    #[cfg(not(feature = "pure-rust"))]
    fn walk_node<V: Visitor>(&self, node: Node, visitor: &mut V) -> ControlFlow<()> {
        if node.is_error() {
            visitor.visit_error(&node);
            return ControlFlow::Continue(());
        }
        match visitor.enter_node(&node) {
            VisitorAction::Stop => return ControlFlow::Break(()),
            VisitorAction::SkipChildren => {
                visitor.leave_node(&node);
                return ControlFlow::Continue(());
            }
            VisitorAction::Continue => {}
        }
        if node.child_count() == 0 {
            if let Ok(text) = node.utf8_text(self.source) {
                visitor.visit_leaf(&node, text);
            }
        } else {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    self.walk_node(cursor.node(), visitor)?;
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        visitor.leave_node(&node);
        ControlFlow::Continue(())
    }

    /// Visit one node and report whether its children should be walked, or
    /// break when the visitor stops the walk. A node without open children has
    /// already been left on return.
    #[cfg(feature = "pure-rust")]
    fn enter<V: Visitor>(&self, node: &Node, visitor: &mut V) -> ControlFlow<(), bool> {
        if node.is_error() {
            visitor.visit_error(node);
            return ControlFlow::Continue(false);
        }
        match visitor.enter_node(node) {
            VisitorAction::Stop => return ControlFlow::Break(()),
            VisitorAction::SkipChildren => {}
            VisitorAction::Continue if node.child_count() == 0 => {
                let text = self.get_node_text(node);
                visitor.visit_leaf(node, &text);
            }
            VisitorAction::Continue => return ControlFlow::Continue(true),
        }
        visitor.leave_node(node);
        ControlFlow::Continue(false)
    }
}

/// Walks a parse tree in breadth-first, level-order fashion.
pub struct BreadthFirstWalker<'a> {
    pub(crate) source: &'a [u8],
}
impl<'a> BreadthFirstWalker<'a> {
    /// Creates a new breadth-first walker for the given source bytes.
    pub fn new(source: &'a [u8]) -> Self {
        Self { source }
    }

    /// Walk the tree breadth-first with the given visitor.
    #[cfg(not(feature = "pure-rust"))]
    pub fn walk<V: Visitor>(&self, root: Node, visitor: &mut V) {
        let mut queue = VecDeque::new();
        queue.push_back(root);
        while let Some(node) = queue.pop_front() {
            if node.is_error() {
                visitor.visit_error(&node);
                continue;
            }
            match visitor.enter_node(&node) {
                VisitorAction::Stop => return,
                VisitorAction::SkipChildren => continue,
                VisitorAction::Continue => {}
            }
            if node.child_count() == 0 {
                if let Ok(text) = node.utf8_text(self.source) {
                    visitor.visit_leaf(&node, text);
                }
            } else {
                let mut cursor = node.walk();
                if cursor.goto_first_child() {
                    loop {
                        queue.push_back(cursor.node());
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Walk the tree breadth-first with the given visitor.
    #[cfg(feature = "pure-rust")]
    pub fn walk<V: Visitor>(&self, root: &Node, visitor: &mut V) {
        let mut queue = VecDeque::new();
        queue.push_back(root);
        while let Some(node) = queue.pop_front() {
            if node.is_error() {
                visitor.visit_error(node);
                continue;
            }
            match visitor.enter_node(node) {
                VisitorAction::Stop => return,
                VisitorAction::SkipChildren => continue,
                VisitorAction::Continue => {}
            }
            if node.child_count() == 0 {
                let text = self
                    .source
                    .get(node.start_byte()..node.end_byte())
                    .unwrap_or_default();
                if let Ok(text_str) = std::str::from_utf8(text) {
                    visitor.visit_leaf(node, text_str);
                }
            } else {
                for child in node.children() {
                    queue.push_back(child);
                }
            }
        }
    }
}
