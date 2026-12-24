//! Tree-sitter-shaped access for a runtime built without any backend features.
//!
//! This compatibility module uses the built-in parser. Nodes, cursors and
//! iterated children borrow the tree. Keep the tree alive while using them.
//! Enable the default `pure-rust` feature to use the generated grammar API.
#![allow(dead_code)]
#![allow(unreachable_pub)]

use crate::pure_incremental::Tree as PureTree;
use crate::pure_parser::{ParsedNode, Parser as PureParser, TSLanguage};

/// Static parser descriptor used by the compatibility parser.
pub type Language = &'static TSLanguage;
pub use crate::pure_parser::Point;

/// Newest accepted language version.
pub const LANGUAGE_VERSION: u32 = crate::pure_parser::TREE_SITTER_LANGUAGE_VERSION;
/// Oldest accepted language version.
pub const MIN_COMPATIBLE_LANGUAGE_VERSION: u32 =
    crate::pure_parser::TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION;

/// Compatibility wrapper for a parsed node.
#[derive(Copy, Clone)]
pub struct Node<'tree> {
    inner: &'tree ParsedNode,
}

impl<'tree> Node<'tree> {
    #[inline]
    fn new(inner: &'tree ParsedNode) -> Self {
        Self { inner }
    }

    /// Grammar name of this node.
    pub fn kind(&self) -> &'tree str {
        self.inner.kind()
    }

    /// Number of immediate children, including extras.
    pub fn child_count(&self) -> usize {
        self.inner.child_count()
    }

    /// Immediate child at a zero-based index.
    pub fn child(&self, index: usize) -> Option<Node<'tree>> {
        self.inner.child(index).map(Node::new)
    }

    /// Whether this node represents an error.
    pub fn is_error(&self) -> bool {
        self.inner.is_error()
    }

    /// Whether recovery inserted this node.
    pub fn is_missing(&self) -> bool {
        self.inner.is_missing()
    }

    /// Whether this node or its descendants contain an error.
    pub fn has_error(&self) -> bool {
        self.inner.has_error()
    }

    /// Whether the parser treated this node as an extra, such as whitespace.
    pub fn is_extra(&self) -> bool {
        self.inner.is_extra()
    }

    /// Whether the grammar names this node.
    pub fn is_named(&self) -> bool {
        self.inner.is_named()
    }

    /// Read this node's byte range from the supplied source as UTF-8.
    pub fn utf8_text<'a>(&self, source: &'a [u8]) -> Result<&'a str, std::str::Utf8Error> {
        self.inner.utf8_text(source)
    }

    /// First byte of the source range.
    pub fn start_byte(&self) -> usize {
        self.inner.start_byte()
    }

    /// Exclusive end of the source range.
    pub fn end_byte(&self) -> usize {
        self.inner.end_byte()
    }

    /// Starting source point.
    pub fn start_position(&self) -> Point {
        self.inner.start_point()
    }

    /// Exclusive ending source point.
    pub fn end_position(&self) -> Point {
        self.inner.end_point()
    }

    /// Returns `None` — standalone nodes have no parent cursor context.
    pub fn field_name(&self) -> Option<&str> {
        None
    }

    /// Start a cursor at this node.
    pub fn walk(&self) -> TreeCursor<'tree> {
        TreeCursor::new(*self)
    }

    /// Reset the cursor to this node and iterate over its immediate children.
    pub fn children<'a>(&self, cursor: &'a mut TreeCursor<'tree>) -> Children<'a, 'tree> {
        *cursor = self.walk();
        Children {
            cursor,
            started: false,
        }
    }
}

/// A cursor that walks down the tree and across siblings.
#[derive(Copy, Clone)]
pub struct TreeCursor<'tree> {
    parent: Node<'tree>,
    // None until the cursor moves from the starting node to a child.
    index: Option<usize>,
}

impl<'tree> TreeCursor<'tree> {
    fn new(node: Node<'tree>) -> Self {
        Self {
            parent: node,
            index: None,
        }
    }

    /// The current node, initially the node supplied to [Node::walk].
    pub fn node(&self) -> Node<'tree> {
        self.index
            .and_then(|i| self.parent.child(i))
            .unwrap_or(self.parent)
    }

    /// Move down one level. A leaf leaves the cursor in place.
    pub fn goto_first_child(&mut self) -> bool {
        let current = self.node();
        if current.child_count() == 0 {
            return false;
        }
        self.parent = current;
        self.index = Some(0);
        true
    }

    /// Move to the next sibling if one exists within this walk.
    pub fn goto_next_sibling(&mut self) -> bool {
        let Some(i) = self.index else { return false };
        if i + 1 >= self.parent.child_count() {
            return false;
        }
        self.index = Some(i + 1);
        true
    }

    /// The current edge's field name if the tree has one.
    pub fn field_name(&self) -> Option<&str> {
        self.parent.inner.child(self.index?)?.field_name()
    }
}

/// Source-ordered children. Each item borrows the tree independently of the cursor.
pub struct Children<'cursor, 'tree> {
    cursor: &'cursor mut TreeCursor<'tree>,
    started: bool,
}

impl<'tree> Iterator for Children<'_, 'tree> {
    type Item = Node<'tree>;

    fn next(&mut self) -> Option<Self::Item> {
        let moved = if self.started {
            self.cursor.goto_next_sibling()
        } else {
            self.started = true;
            self.cursor.goto_first_child()
        };
        moved.then(|| self.cursor.node())
    }
}

/// Compatibility wrapper for parser object.
pub struct Parser {
    inner: PureParser,
}

impl Parser {
    /// Create a parser with no language selected.
    pub fn new() -> Self {
        Self {
            inner: PureParser::new(),
        }
    }

    /// Select a language after checking its version.
    pub fn set_language(&mut self, language: Language) -> Result<(), String> {
        self.inner.set_language(language)
    }

    /// Parse a source string with an optional previous tree.
    pub fn parse(&mut self, source: &str, old_tree: Option<&Tree>) -> Option<Tree> {
        let result = self
            .inner
            .parse_string_with_tree(source, old_tree.map(|tree| &tree.inner));

        let root = result.root?;
        let language = self.inner.language()?;

        Some(Tree {
            inner: PureTree::new(root, language, source.as_bytes()),
        })
    }

    /// Set the parser timeout in microseconds.
    pub fn set_timeout_micros(&mut self, timeout: u64) {
        self.inner.set_timeout_micros(timeout);
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

/// Compatibility wrapper for a parsed tree.
#[derive(Clone)]
pub struct Tree {
    inner: PureTree,
}

impl Tree {
    /// Borrow the root. No descendant or cursor may outlive this tree.
    pub fn root_node(&self) -> Node<'_> {
        Node::new(self.inner.root_node())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pure_parser::ParsedNodeBuilder;

    fn sample() -> ParsedNode {
        // "λ +" has a two-byte first child and one byte of extra whitespace.
        let leaf = ParsedNodeBuilder::new(1, vec![], 0, 2).build();
        let group = ParsedNodeBuilder::new(2, vec![leaf], 0, 2).build();
        let space = ParsedNodeBuilder::new(3, vec![], 2, 3)
            .is_extra(true)
            .build();
        let plus = ParsedNodeBuilder::new(4, vec![], 3, 4).build();
        ParsedNodeBuilder::new(5, vec![group, space, plus], 0, 4).build()
    }

    #[test]
    fn cursor_starts_on_the_walked_node_and_descends_from_its_current_node() {
        let tree = sample();
        let mut cursor = Node::new(&tree).walk();
        assert_eq!(cursor.node().child_count(), 3);
        assert!(!cursor.goto_next_sibling());
        assert!(cursor.goto_first_child());
        assert_eq!(cursor.node().child_count(), 1);
        let mut siblings = cursor;
        assert!(cursor.goto_first_child());
        assert_eq!(cursor.node().child_count(), 0);
        assert!(!cursor.goto_first_child());
        assert!(!cursor.goto_next_sibling());
        assert_eq!(cursor.node().utf8_text("λ +".as_bytes()).unwrap(), "λ");
        assert!(siblings.goto_next_sibling());
        assert!(siblings.node().is_extra());
        assert_eq!(siblings.field_name(), None);
        assert!(siblings.goto_next_sibling());
        assert!(!siblings.goto_next_sibling());
        assert_eq!(siblings.node().start_byte(), 3);
    }

    #[test]
    fn children_borrow_the_tree_independently_of_the_cursor() {
        let tree = sample();
        let root = Node::new(&tree);
        let children = {
            let mut cursor = root.child(0).unwrap().walk();
            let nodes: Vec<_> = root.children(&mut cursor).collect();
            assert_eq!(cursor.node().start_byte(), 3);
            nodes
        };
        assert_eq!(children.len(), 3);
        for (child, (text, extra)) in children
            .iter()
            .zip([("λ", false), (" ", true), ("+", false)])
        {
            assert_eq!(child.utf8_text("λ +".as_bytes()).unwrap(), text);
            assert_eq!(child.is_extra(), extra);
        }
        assert!(root.child(3).is_none());
    }

    #[test]
    fn old_tree_handles_stay_valid_after_parsing_again() {
        let mut parser = Parser::new();
        parser
            .set_language(crate::pure_parser::work_budget_tests::eof_unwind_language())
            .unwrap();
        let tree = parser.parse("aaa", None).unwrap();
        let first = tree.root_node();
        let mut cursor = first.walk();
        assert_eq!(cursor.node().kind(), "sequence");
        let children: Vec<_> = first.children(&mut cursor).collect();
        assert_eq!(children.len(), 2);
        assert_eq!(children[1].kind(), "sequence");
        let second = parser.parse("a", Some(&tree)).unwrap();
        drop(parser);
        assert_eq!(second.root_node().end_byte(), 1);
        assert_eq!(first.end_byte(), 3);
        assert_eq!(children[0].utf8_text(b"aaa").unwrap(), "a");
        assert_eq!(cursor.node().utf8_text(b"aaa").unwrap(), "aa");
    }
}
