//! Parse-diagnostic construction and document-node correlation helpers.

use super::*;

mod node_matching;
mod spans;

pub(in crate::document) use node_matching::is_error_parse_node;
use node_matching::related_nodes_for_diagnostic;
use spans::first_error_record;

pub(super) fn build_diagnostics(
    tree: &SyntaxTree,
    error_count: usize,
    source: &str,
) -> Vec<ParseDiagnostic> {
    if error_count == 0 {
        return Vec::new();
    }

    let root = tree.node_record(tree.root_id());
    let root_start = root.map_or(0, |node| node.byte_range().start);
    let selected = first_error_record(tree).or(root);
    let span = selected.map_or(0..source.len(), NodeRecord::byte_range);
    let start_byte = span.start.min(source.len());
    let end_byte = span.end.min(source.len()).max(start_byte);
    let mut point_range = selected.map_or_else(
        || PointRange::from_byte_range(source, start_byte..end_byte),
        NodeRecord::point_range,
    );
    if span.end < span.start {
        point_range.end = point_range.start;
    }

    // A zero-width error span at the source end is an EOF failure only when
    // a real tree covers the preceding source (or the source is empty). A
    // lone synthetic error node at the end also results from skipping an
    // invalid final byte, which is not an EOF failure.
    let found = (start_byte == end_byte
        && start_byte == source.len()
        && (root_start < start_byte || source.is_empty()))
    .then(|| "end of input".to_string());

    vec![ParseDiagnostic {
        start_byte,
        end_byte,
        point_range,
        found,
        expected: Vec::new(),
        related_nodes: Vec::new(),
        message: format!("parser recorded {error_count} recovery/error event(s)"),
    }]
}

pub(super) fn attach_related_nodes(tree: &SyntaxTree, diagnostics: &mut [ParseDiagnostic]) {
    for diagnostic in diagnostics {
        diagnostic.related_nodes = related_nodes_for_diagnostic(tree, diagnostic);
    }
}

pub(in crate::document) fn source_line(source: &str, byte_offset: usize) -> Option<&str> {
    if source.is_empty() {
        return None;
    }

    let bytes = source.as_bytes();
    let offset = byte_offset.min(bytes.len());
    let mut start = offset;
    while start > 0 && bytes[start - 1] != b'\n' && bytes[start - 1] != b'\r' {
        start -= 1;
    }

    let mut end = offset;
    while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
        end += 1;
    }

    source.get(start..end)
}
