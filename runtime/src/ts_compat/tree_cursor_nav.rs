//! Walks a tree and knows the way back, for the public cursor.

use super::Tree;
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

/// The state of a cursor.
#[derive(Debug, Clone)]
pub(super) struct Walk<'a> {
    tree: &'a Tree,
    at: Position<'a>,
}

impl<'a> Walk<'a> {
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

    pub(super) fn tree(&self) -> &'a Tree {
        self.tree
    }

    pub(super) fn place(&self) -> NodeRef<'a> {
        match &self.at {
            Position::Row { current, .. } => NodeRef::Row(*current),
            Position::Engine { cursor, .. } => NodeRef::Engine(cursor.node()),
        }
    }

    pub(super) fn depth(&self) -> usize {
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

    pub(super) fn descendant_index(&self) -> usize {
        (self.tree.view().id(self.place()).as_usize()).saturating_sub(self.cursor_root().as_usize())
    }

    pub(super) fn goto_descendant(&mut self, descendant_index: usize) {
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

    pub(super) fn goto_first_child(&mut self) -> bool {
        match &mut self.at {
            Position::Row { .. } => self.goto_row(0),
            Position::Engine { cursor, depth } => {
                let found = cursor.goto_first_child();
                *depth += usize::from(found);
                found
            }
        }
    }

    pub(super) fn goto_last_child(&mut self) -> bool {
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

    pub(super) fn goto_next_sibling(&mut self) -> bool {
        self.goto_sibling(Cursor::goto_next_sibling, |index| index.checked_add(1))
    }

    pub(super) fn goto_previous_sibling(&mut self) -> bool {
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

    pub(super) fn goto_parent(&mut self) -> bool {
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
}
