//! The selected tree as Tree-sitter shows it, without hidden rules.

use super::{
    EdgeRange, EdgeRecord, LanguageMetadata, NodeId, NodeLinks, NodeRecord, Short, SyntaxTree,
};

impl SyntaxTree {
    /// Copy the tree without hidden rules. Their children move up and take over
    /// their field. `None` means that nothing is hidden.
    pub(crate) fn without_hidden(&self, language: &LanguageMetadata) -> Option<Self> {
        let shown: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(id, record)| id == self.root_id.as_usize() || !language.hides(record))
            .collect();
        if shown.iter().all(|shown| *shown) {
            return None;
        }

        // Preorder puts each parent before its children, so one pass can pass
        // the shown parent and an outer field down.
        let mut above: Vec<(NodeId, Option<&EdgeRecord>)> = Vec::with_capacity(shown.len());
        let mut nodes: Vec<NodeRecord> = Vec::new();
        let mut children: Vec<Vec<EdgeRecord>> = Vec::new();
        for (id, (record, shown)) in self.nodes.iter().zip(&shown).enumerate() {
            let edge = self.parent_edge_record(NodeId::new(id));
            let (parent, outer) = edge
                .and_then(|edge| above.get(edge.parent_id.get()).copied())
                .unwrap_or((self.root_id, None));
            // The innermost field wins. A comment between the children of a
            // hidden rule belongs to no field.
            let outer = outer.filter(|_| !record.flags().is_extra());
            let labelled = edge.filter(|edge| edge.has_field()).or(outer);
            if !*shown {
                above.push((parent, labelled));
                continue;
            }
            let own = NodeId::new(nodes.len());
            above.push((own, None));
            if edge.is_some()
                && let Some(siblings) = children.get_mut(parent.as_usize())
            {
                siblings.push(EdgeRecord {
                    parent_id: parent.into(),
                    child_id: own.into(),
                    child_index: Short::new(siblings.len()),
                    field_id: labelled.and_then(|edge| edge.field_id),
                    unresolved_field_name: labelled
                        .and_then(|edge| edge.unresolved_field_name.clone()),
                });
            }
            nodes.push(record.clone());
            children.push(Vec::new());
        }

        let mut links = vec![
            NodeLinks {
                incoming: Short(0),
                subtree_end: Short(0),
            };
            nodes.len()
        ];
        let mut edges = Vec::with_capacity(nodes.len().saturating_sub(1));
        for (node, own) in nodes.iter_mut().zip(children) {
            node.edge_range = EdgeRange::new(edges.len(), own.len());
            for edge in own {
                let child = edge.child_id.get();
                edges.push(edge);
                if let Some(link) = links.get_mut(child) {
                    link.incoming = Short::new(edges.len());
                }
            }
        }
        // Children follow their parent, so their ends are known first.
        for id in (0..nodes.len()).rev() {
            let last = nodes
                .get(id)
                .and_then(|node| edges.get(node.edge_range.as_range()))
                .and_then(<[_]>::last)
                .and_then(|edge| links.get(edge.child_id.get()))
                .map(|child| child.subtree_end);
            if let Some(link) = links.get_mut(id) {
                link.subtree_end = last.unwrap_or(Short::new(id + 1));
            }
        }
        Some(Self {
            root_id: NodeId::new(0),
            nodes,
            edges,
            links,
            vectors: Default::default(),
        })
    }
}
