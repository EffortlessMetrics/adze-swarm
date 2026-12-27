//! Lookup from a document node to the diagnostics that name it.

use super::{NodeId, ParseDiagnostic};

/// Diagnostics by related node, so looking up one node does not scan them all.
#[derive(Clone, Debug)]
pub(super) struct NodeDiagnostics(Vec<(NodeId, usize)>);

impl NodeDiagnostics {
    pub(super) fn new(diagnostics: &[ParseDiagnostic]) -> Self {
        let mut entries: Vec<_> = diagnostics
            .iter()
            .enumerate()
            .flat_map(|(index, diagnostic)| {
                diagnostic.related_nodes.iter().map(move |&id| (id, index))
            })
            .collect();
        entries.sort_unstable();
        entries.dedup();
        Self(entries)
    }

    /// Indices of the diagnostics related to `node_id`, in recorded order.
    pub(super) fn indices(&self, node_id: NodeId) -> impl Iterator<Item = usize> + '_ {
        let start = self.0.partition_point(|&(id, _)| id < node_id);
        self.0
            .iter()
            .skip(start)
            .take_while(move |&&(id, _)| id == node_id)
            .map(|&(_, index)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::PointRange;

    #[test]
    fn test_node_diagnostics_match_a_scan_in_recorded_order() {
        // Shared, unrelated and repeated nodes, in no particular id order.
        let related: [&[usize]; 6] = [&[4, 1], &[], &[1], &[9, 4, 4], &[1, 0], &[4]];
        let diagnostics = related.map(|ids| ParseDiagnostic {
            start_byte: 0,
            end_byte: 0,
            point_range: PointRange::default(),
            found: None,
            expected: Vec::new(),
            related_nodes: ids.iter().copied().map(NodeId::new).collect(),
            message: String::new(),
        });
        let index = NodeDiagnostics::new(&diagnostics);
        for id in (0..11).map(NodeId::new) {
            let expected: Vec<_> = (0..diagnostics.len())
                .filter(|&at| diagnostics[at].related_nodes.contains(&id))
                .collect();
            assert_eq!(index.indices(id).collect::<Vec<_>>(), expected, "{id:?}");
        }
        assert_eq!(index.indices(NodeId::new(4)).collect::<Vec<_>>(), [0, 3, 5]);
    }
}
