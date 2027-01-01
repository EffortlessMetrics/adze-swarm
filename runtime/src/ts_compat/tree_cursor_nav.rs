//! Walks a tree and knows the way back.

use super::{FieldId, Node, Point, Tree};
use crate::document::{NodeId, NodeRef};
use adze_engine::view::Cursor;

#[derive(Debug, Clone, Copy)]
struct CursorFrame {
    node: NodeId,
    child_index: usize,
}

/// Where a cursor is.
#[derive(Debug, Clone)]
enum Position<'a> {
    /// In the tables of the tree.
    Row {
        current: NodeId,
        parents: Vec<CursorFrame>,
    },
    /// In the tree of the engine, this far below the start.
    Engine { cursor: Cursor<'a>, depth: usize },
}

/// A cursor for walking a syntax tree without allocating child vectors.
#[derive(Debug, Clone)]
pub struct TreeCursor<'a> {
    tree: &'a Tree,
    at: Position<'a>,
}

impl<'a> TreeCursor<'a> {
    pub(super) fn new(tree: &'a Tree, place: NodeRef<'a>) -> Self {
        let at = match place {
            NodeRef::Row(current) => Position::Row {
                current,
                parents: Vec::new(),
            },
            NodeRef::Engine(node) => Position::Engine {
                cursor: tree.view().cursor(node),
                depth: 0,
            },
        };
        Self { tree, at }
    }

    fn place(&self) -> NodeRef<'a> {
        match &self.at {
            Position::Row { current, .. } => NodeRef::Row(*current),
            Position::Engine { cursor, .. } => NodeRef::Engine(cursor.node()),
        }
    }

    /// Get the cursor's current node.
    pub fn node(&self) -> Node<'a> {
        Node::new(self.tree, self.place())
    }

    /// Get the cursor depth relative to the node used to create it.
    pub fn depth(&self) -> usize {
        match &self.at {
            Position::Row { parents, .. } => parents.len(),
            Position::Engine { depth, .. } => *depth,
        }
    }

    fn cursor_root(&self) -> NodeId {
        match &self.at {
            Position::Row { current, parents } => {
                parents.first().map_or(*current, |frame| frame.node)
            }
            Position::Engine { cursor, .. } => self.tree.view().id(NodeRef::Engine(cursor.start())),
        }
    }

    /// Get the current node's preorder descendant index relative to the cursor root.
    ///
    /// Preorder flat ids are dense, so the index is the id offset from the
    /// cursor root.
    pub fn descendant_index(&self) -> usize {
        (self.tree.view().id(self.place()).as_usize()).saturating_sub(self.cursor_root().as_usize())
    }

    /// Move to the node at the given preorder descendant index, if it exists.
    pub fn goto_descendant(&mut self, descendant_index: usize) {
        let root = self.cursor_root();
        let table = self.tree.view().table();
        let Some(range) = table.subtree_range(root) else {
            return;
        };
        if descendant_index >= range.len() {
            return;
        }
        let target = NodeId::new(range.start + descendant_index);
        let mut path = Vec::new();
        let mut current = target;
        while current != root {
            let Some(edge) = table.parent_edge_record(current) else {
                return;
            };
            current = edge.parent_id();
            path.push(CursorFrame {
                node: current,
                child_index: edge.child_index(),
            });
        }
        path.reverse();
        self.at = Position::Row {
            current: target,
            parents: path,
        };
    }

    /// Move to a child in the tables.
    fn goto_row(&mut self, child_index: usize) -> bool {
        let Position::Row { current, parents } = &mut self.at else {
            return false;
        };
        let table = self.tree.view().table();
        let Some(child) = table.child_id(*current, child_index) else {
            return false;
        };
        parents.push(CursorFrame {
            node: *current,
            child_index,
        });
        *current = child;
        true
    }

    /// Move to the first child of the current node.
    pub fn goto_first_child(&mut self) -> bool {
        match &mut self.at {
            Position::Row { .. } => self.goto_row(0),
            Position::Engine { cursor, depth } => {
                let found = cursor.goto_first_child();
                *depth += usize::from(found);
                found
            }
        }
    }

    /// Move to the last child of the current node.
    pub fn goto_last_child(&mut self) -> bool {
        match &mut self.at {
            Position::Row { current, .. } => {
                let count = self.tree.view().child_count(NodeRef::Row(*current));
                count.checked_sub(1).is_some_and(|last| self.goto_row(last))
            }
            Position::Engine { cursor, depth } => {
                let found = cursor.goto_last_child();
                *depth += usize::from(found);
                found
            }
        }
    }

    /// Move to the first child that contains or starts after the given byte.
    pub fn goto_first_child_for_byte(&mut self, byte: usize) -> Option<usize> {
        self.goto_first_child_where(|child| child.end_byte() > byte)
    }

    /// Move to the first child that contains or starts after the given point.
    pub fn goto_first_child_for_point(&mut self, point: Point) -> Option<usize> {
        self.goto_first_child_where(|child| child.end_position() > point)
    }

    fn goto_first_child_where(&mut self, fits: impl Fn(&Node<'a>) -> bool) -> Option<usize> {
        let index = self.node().children().position(|child| fits(&child))?;
        let mut moved = self.goto_first_child();
        for _ in 0..index {
            moved = moved && self.goto_next_sibling();
        }
        moved.then_some(index)
    }

    /// Move to the next sibling of the current node.
    pub fn goto_next_sibling(&mut self) -> bool {
        self.goto_sibling(Cursor::goto_next_sibling, |index| index.checked_add(1))
    }

    /// Move to the previous sibling of the current node.
    pub fn goto_previous_sibling(&mut self) -> bool {
        self.goto_sibling(Cursor::goto_prev_sibling, |index| index.checked_sub(1))
    }

    fn goto_sibling(
        &mut self,
        go: impl Fn(&mut Cursor<'a>) -> bool,
        beside: impl Fn(usize) -> Option<usize>,
    ) -> bool {
        match &mut self.at {
            Position::Row { current, parents } => {
                let Some(parent) = parents.last_mut() else {
                    return false;
                };
                let table = self.tree.view().table();
                let Some((index, next)) = beside(parent.child_index)
                    .and_then(|index| Some((index, table.child_id(parent.node, index)?)))
                else {
                    return false;
                };
                parent.child_index = index;
                *current = next;
                true
            }
            Position::Engine { cursor, .. } => go(cursor),
        }
    }

    /// Move to the parent of the current node.
    pub fn goto_parent(&mut self) -> bool {
        match &mut self.at {
            Position::Row { current, parents } => {
                let Some(parent) = parents.pop() else {
                    return false;
                };
                *current = parent.node;
                true
            }
            Position::Engine { cursor, depth } => {
                let found = cursor.goto_parent();
                *depth -= usize::from(found);
                found
            }
        }
    }

    /// Get the field name attached to the current node's parent edge.
    pub fn field_name(&self) -> Option<&str> {
        if self.depth() == 0 {
            return None;
        }
        let (id, name) = self.tree.view().field(self.place());
        id.and(name)
    }

    /// Get the nonzero Tree-sitter-style field id for the current parent edge.
    pub fn field_id(&self) -> Option<FieldId> {
        let field_name = self.field_name()?;
        self.tree.language().field_id_for_name(field_name)
    }

    /// Reset this cursor to the given node and clear parent traversal state.
    pub fn reset(&mut self, node: Node<'a>) {
        *self = Self::new(node.tree, node.place);
    }

    /// Reset this cursor to another cursor's node and parent traversal state.
    pub fn reset_to(&mut self, cursor: &Self) {
        self.tree = cursor.tree;
        self.at.clone_from(&cursor.at);
    }
}
