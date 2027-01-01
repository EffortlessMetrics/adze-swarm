//! Navigation and structural checks for the flat selected tree.

use super::{EdgeRecord, NodeId, NodeRecord, SyntaxTree};
use std::ops::Range;

impl SyntaxTree {
    /// Return the document-local root node id.
    pub fn root_id(&self) -> NodeId {
        self.root_id
    }

    /// Return the number of direct node records in this tree.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Return the number of direct parent-to-child edge records.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Return the direct record for a document-local node id.
    pub fn node_record(&self, node_id: NodeId) -> Option<&NodeRecord> {
        self.nodes.get(node_id.as_usize())
    }

    /// Return the direct record for an edge index.
    pub fn edge_record(&self, edge_index: usize) -> Option<&EdgeRecord> {
        self.edges.get(edge_index)
    }

    /// Return the parent id for a document-local node id.
    pub fn parent_id(&self, node_id: NodeId) -> Option<NodeId> {
        self.parent_edge_record(node_id).map(EdgeRecord::parent_id)
    }

    /// Return a child edge record by parent node id and child index.
    pub fn child_edge_record(&self, parent_id: NodeId, child_index: usize) -> Option<&EdgeRecord> {
        let parent = self.node_record(parent_id)?;
        self.edges
            .get(parent.edge_range().get(child_index)?)
            .filter(|edge| edge.parent_id() == parent_id && edge.child_index() == child_index)
    }

    /// Return the edge record connecting a parent to a child, if one exists.
    pub fn parent_edge_record(&self, child_id: NodeId) -> Option<&EdgeRecord> {
        let index = self.links.get(child_id.as_usize())?.incoming()?;
        let edge = self.edges.get(index)?;
        let parent = self.node_record(edge.parent_id())?;
        (edge.child_id() == child_id && parent.edge_range().get(edge.child_index()) == Some(index))
            .then_some(edge)
    }

    /// Dense preorder interval containing exactly this node and its descendants.
    pub(crate) fn subtree_range(&self, root: NodeId) -> Option<Range<usize>> {
        let start = root.as_usize();
        let end = self.links.get(start)?.subtree_end.get();
        (start < end && end <= self.nodes.len()).then_some(start..end)
    }

    /// Return the child node id for a parent id and child index.
    pub fn child_id(&self, parent_id: NodeId, child_index: usize) -> Option<NodeId> {
        self.child_edge_record(parent_id, child_index)
            .map(EdgeRecord::child_id)
    }

    /// Return the next sibling id in source order, if one exists.
    pub fn next_sibling_id(&self, node_id: NodeId) -> Option<NodeId> {
        let edge = self.parent_edge_record(node_id)?;
        self.child_id(edge.parent_id(), edge.child_index().checked_add(1)?)
    }

    /// Return the previous sibling id in source order, if one exists.
    pub fn prev_sibling_id(&self, node_id: NodeId) -> Option<NodeId> {
        let edge = self.parent_edge_record(node_id)?;
        self.child_id(edge.parent_id(), edge.child_index().checked_sub(1)?)
    }

    /// Validate the preorder layout, edge ownership and both directions of
    /// each link. This requires one pass and no scratch storage. Starting at
    /// the root, child subtrees must exactly tile the rest of each subtree.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.links.len() != self.nodes.len() || self.nodes.is_empty() {
            return Err("every node including the root must have a link record");
        }
        if self.root_id != NodeId::new(0)
            || self.links[0].incoming().is_some()
            || self.links[0].subtree_end.get() != self.nodes.len()
        {
            return Err("the root must span the tree and have no incoming edge");
        }
        let mut next_edge = 0;
        for (id, node) in self.nodes.iter().enumerate() {
            let range = node.edge_range();
            if range.start() != next_edge || range.len() > self.edges.len() - next_edge {
                return Err("outgoing edge ranges must partition the edge table");
            }
            let mut next_child = id + 1;
            for (offset, edge) in self.edges[range.as_range()].iter().enumerate() {
                if edge.parent_id.get() != id || edge.child_index() != offset {
                    return Err("edge records must be contiguous per parent in child order");
                }
                if edge.child_id.get() != next_child {
                    return Err("child subtrees must follow their parent in preorder");
                }
                let child = self.links.get(next_child).ok_or("invalid child id")?;
                if child.incoming() != Some(next_edge) {
                    return Err("every edge must agree with its child's incoming edge");
                }
                next_edge += 1;
                let end = child.subtree_end.get();
                if end <= next_child || end > self.nodes.len() {
                    return Err("invalid child subtree range");
                }
                next_child = end;
            }
            if next_child != self.links[id].subtree_end.get() {
                return Err("child subtrees must cover the parent subtree");
            }
        }
        if next_edge != self.edges.len() {
            return Err("edge table contains unused records");
        }
        Ok(())
    }
}
