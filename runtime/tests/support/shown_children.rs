//! What the Tree-sitter-shaped view shows below a document node.
use adze::document::{AdzeEdge, AdzeNode};

/// The shown children, each with the edge that names its field. The children of
/// a hidden rule stand in its place and, except extras, take over its field.
pub fn shown_children<'doc>(node: &AdzeNode<'doc>) -> Vec<(AdzeNode<'doc>, AdzeEdge<'doc>)> {
    let mut shown = Vec::new();
    for edge in node.child_edges() {
        let child = edge.child().expect("a document child must resolve");
        let stays = child.is_visible() || child.is_terminal() || child.is_error();
        if stays || child.is_missing() {
            shown.push((child, edge));
            continue;
        }
        for (inner, own) in shown_children(&child) {
            let named = own.field_name().is_some() || inner.is_extra();
            shown.push((inner, if named { own } else { edge }));
        }
    }
    shown
}
