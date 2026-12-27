use super::Node;

/// Trait for bottom-up tree transformations.
///
/// Unlike [`super::Visitor`], a `TransformVisitor` produces a value at every
/// node. Children are transformed first and their results are passed to
/// [`transform_node`](Self::transform_node).
pub trait TransformVisitor {
    /// The type produced by each node transformation.
    type Output;

    /// Transforms an interior node given its already-transformed children.
    fn transform_node(&mut self, node: &Node, children: Vec<Self::Output>) -> Self::Output;

    /// Transforms a leaf node with its source text.
    fn transform_leaf(&mut self, node: &Node, text: &str) -> Self::Output;

    /// Transforms an error node.
    fn transform_error(&mut self, node: &Node) -> Self::Output;
}

/// Applies a [`TransformVisitor`] to a parse tree in post-order.
pub struct TransformWalker<'a> {
    source: &'a [u8],
}
impl<'a> TransformWalker<'a> {
    /// Creates a new transform walker for the given source bytes.
    pub fn new(source: &'a [u8]) -> Self {
        Self { source }
    }

    #[cfg(not(feature = "pure-rust"))]
    pub fn walk<T: TransformVisitor>(&self, root: Node, visitor: &mut T) -> T::Output {
        self.transform_node(root, visitor)
    }
    /// Transforms every node from the leaves up. Tree depth does not
    /// consume call-stack space.
    #[cfg(feature = "pure-rust")]
    pub fn walk<T: TransformVisitor>(&self, root: &Node, visitor: &mut T) -> T::Output {
        let mut open = Vec::new();
        let mut node = root;
        loop {
            // Descend to the next node whose output needs no children.
            let mut output = if node.is_error() {
                visitor.transform_error(node)
            } else if let Some((first, rest)) = node.children().split_first() {
                open.push((node, rest.iter(), Vec::with_capacity(node.child_count())));
                node = first;
                continue;
            } else {
                let text = self
                    .source
                    .get(node.start_byte()..node.end_byte())
                    .unwrap_or_default();
                visitor.transform_leaf(node, std::str::from_utf8(text).unwrap_or(""))
            };
            // Hand it to the parent, completing every parent it finishes.
            loop {
                let Some((parent, mut siblings, mut outputs)) = open.pop() else {
                    return output;
                };
                outputs.push(output);
                if let Some(next) = siblings.next() {
                    open.push((parent, siblings, outputs));
                    node = next;
                    break;
                }
                output = visitor.transform_node(parent, outputs);
            }
        }
    }

    #[cfg(not(feature = "pure-rust"))]
    fn transform_node<T: TransformVisitor>(&self, node: Node, visitor: &mut T) -> T::Output {
        if node.is_error() {
            return visitor.transform_error(&node);
        }
        if node.child_count() == 0 {
            return visitor.transform_leaf(&node, node.utf8_text(self.source).unwrap_or(""));
        }
        let mut children = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                children.push(self.transform_node(cursor.node(), visitor));
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        visitor.transform_node(&node, children)
    }
}
