use super::*;

/// The first error in preorder wins. Retain its already indexed points.
pub(super) fn first_error_record(tree: &SyntaxTree) -> Option<&NodeRecord> {
    tree.nodes.iter().find(|record| record.flags().is_error())
}
