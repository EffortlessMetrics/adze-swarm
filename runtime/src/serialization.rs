//! Tree → text/JSON/binary serializers for debugging and tooling.
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

// Parse tree serialization for Adze
// This module provides serialization and deserialization of parse trees

#[cfg(feature = "pure-rust")]
use crate::pure_incremental::Tree;
#[cfg(feature = "pure-rust")]
use crate::pure_parser::ParsedNode as Node;

#[cfg(not(feature = "pure-rust"))]
use crate::tree_sitter::{Node, Tree};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
#[cfg(all(feature = "tree-sitter-standard", not(feature = "pure-rust")))]
use tree_sitter::TreeCursor;
#[cfg(all(feature = "tree-sitter-c2rust", not(feature = "pure-rust")))]
use tree_sitter_runtime_c2rust::TreeCursor;

#[cfg(feature = "serialization")]
use serde_json::Value;

mod position {
    pub(super) fn to_usize_pos(value: u32) -> usize {
        usize::try_from(value).unwrap_or(usize::MAX)
    }
}

mod text {
    pub(super) fn leaf_text(source: &[u8], start_byte: usize, end_byte: usize) -> String {
        source
            .get(start_byte..end_byte)
            .map(String::from_utf8_lossy)
            .map(|text| text.into_owned())
            .unwrap_or_default()
    }

    pub(super) fn truncate(input: &str, max_text_length: Option<usize>) -> String {
        let Some(max_len) = max_text_length else {
            return input.to_string();
        };
        if input.len() <= max_len {
            return input.to_string();
        }

        let mut boundary = max_len.min(input.len());
        while boundary > 0 && !input.is_char_boundary(boundary) {
            boundary -= 1;
        }
        format!("{}...", &input[..boundary])
    }
}

/// Serializable representation of a parse tree node
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializedNode {
    /// Node type/kind
    pub kind: String,
    /// Whether this is a named node
    pub is_named: bool,
    /// Field name if this node is a field
    pub field_name: Option<String>,
    /// Start position (row, column)
    pub start_position: (usize, usize),
    /// End position (row, column)
    pub end_position: (usize, usize),
    /// Start byte offset
    pub start_byte: usize,
    /// End byte offset
    pub end_byte: usize,
    /// Text content for leaf nodes
    pub text: Option<String>,
    /// Child nodes
    pub children: Vec<SerializedNode>,
    /// Whether this is an error node
    pub is_error: bool,
    /// Whether this is missing
    pub is_missing: bool,
}

/// S-expression representation
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SExpr {
    /// Atomic value
    Atom(String),
    /// List of S-expressions
    List(Vec<SExpr>),
}

impl SExpr {
    /// Create an atom S-expression
    pub fn atom(s: &str) -> SExpr {
        SExpr::Atom(s.to_string())
    }

    /// Create a list S-expression
    pub fn list(items: Vec<SExpr>) -> SExpr {
        SExpr::List(items)
    }

    /// Returns true if this is an atom
    pub fn is_atom(&self) -> bool {
        matches!(self, SExpr::Atom(_))
    }

    /// Returns true if this is a list
    pub fn is_list(&self) -> bool {
        matches!(self, SExpr::List(_))
    }

    /// Returns the atom string if this is an atom
    pub fn as_atom(&self) -> Option<&str> {
        match self {
            SExpr::Atom(s) => Some(s),
            SExpr::List(_) => None,
        }
    }

    /// Returns the list contents if this is a list
    pub fn as_list(&self) -> Option<&[SExpr]> {
        match self {
            SExpr::Atom(_) => None,
            SExpr::List(items) => Some(items),
        }
    }

    /// Format this value as a canonical, parseable S-expression.
    ///
    /// This is the roundtrip-oriented formatter. [`Display`](std::fmt::Display)
    /// remains the historical raw/debug-style formatter for `SExpr`.
    /// [`parse_sexpr`] reads the result back when lists nest at most 1,024
    /// levels.
    pub fn to_canonical_sexpr(&self) -> String {
        let mut output = String::new();
        self.write_canonical_sexpr(&mut output)
            .expect("writing S-expression to String cannot fail");
        output
    }

    /// Write this value as a canonical, parseable S-expression.
    ///
    /// Atoms are emitted bare only when `parse_sexpr` can read them
    /// unambiguously. Other atoms are quoted and escaped.
    pub fn write_canonical_sexpr(&self, output: &mut impl std::fmt::Write) -> std::fmt::Result {
        match self {
            SExpr::Atom(atom) => write_canonical_atom(atom, output),
            SExpr::List(items) => {
                output.write_char('(')?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        output.write_char(' ')?;
                    }
                    item.write_canonical_sexpr(output)?;
                }
                output.write_char(')')
            }
        }
    }
}

/// Maximum nesting accepted where a value is read or written recursively.
///
/// Derived serialization and formatting use several call frames per level,
/// so this is lower than the decoder's `MAX_BINARY_TREE_DEPTH`. Indented
/// JSON also grows with the square of the depth.
const MAX_NESTED_OUTPUT_DEPTH: usize = 1024;

fn nested_output_too_deep() -> serde_json::Error {
    serde::ser::Error::custom(format!(
        "tree nests deeper than {MAX_NESTED_OUTPUT_DEPTH} levels"
    ))
}

/// Build an owned value from the leaves up without using the call stack for
/// tree depth. `keep` selects the nodes that belong in the output.
///
/// Owned values drop and format recursively, so a tree that keeps more
/// than [`MAX_NESTED_OUTPUT_DEPTH`] levels is refused.
fn build_nested<'tree, T>(
    root: &'tree crate::pure_parser::ParsedNode,
    keep: impl Fn(&crate::pure_parser::ParsedNode) -> bool,
    mut build: impl FnMut(&'tree crate::pure_parser::ParsedNode, Vec<T>) -> T,
) -> Result<T, serde_json::Error> {
    let mut open = Vec::new();
    let mut node = root;
    let mut siblings = node.children().iter();
    let mut outputs = Vec::new();
    loop {
        if let Some(child) = siblings.next() {
            if keep(child) {
                if open.len() + 1 >= MAX_NESTED_OUTPUT_DEPTH {
                    return Err(nested_output_too_deep());
                }
                open.push((node, siblings, outputs));
                node = child;
                siblings = child.children().iter();
                outputs = Vec::new();
            }
            continue;
        }
        let output = build(node, outputs);
        let Some(parent) = open.pop() else {
            return Ok(output);
        };
        (node, siblings, outputs) = parent;
        outputs.push(output);
    }
}

fn write_canonical_atom(atom: &str, output: &mut impl std::fmt::Write) -> std::fmt::Result {
    if is_bare_atom(atom) {
        output.write_str(atom)
    } else {
        write_quoted_atom(atom, output)
    }
}

fn write_quoted_atom(atom: &str, output: &mut impl std::fmt::Write) -> std::fmt::Result {
    output.write_char('"')?;
    write_quoted_atom_contents(atom, output)?;
    output.write_char('"')
}

fn write_quoted_atom_contents(atom: &str, output: &mut impl std::fmt::Write) -> std::fmt::Result {
    for ch in atom.chars() {
        match ch {
            '"' => output.write_str("\\\"")?,
            '\\' => output.write_str("\\\\")?,
            '\n' => output.write_str("\\n")?,
            '\r' => output.write_str("\\r")?,
            '\t' => output.write_str("\\t")?,
            ch => output.write_char(ch)?,
        }
    }
    Ok(())
}

fn is_bare_atom(atom: &str) -> bool {
    !atom.is_empty()
        && atom.chars().all(|ch| {
            !ch.is_whitespace() && !matches!(ch, '(' | ')' | '"' | '\\') && !ch.is_control()
        })
}

/// Field label for a pure-Rust node: the language-resolved field name when
/// available, otherwise a `field_<id>` placeholder that preserves the id.
#[cfg(feature = "pure-rust")]
fn serialized_field_name(node: &Node) -> Option<String> {
    match node.field_name() {
        Some(name) => Some(name.to_string()),
        None => node.field_id.map(|id| format!("field_{id}")),
    }
}

fn quoted_atom(atom: &str) -> String {
    let mut output = String::new();
    write_quoted_atom(atom, &mut output).expect("writing quoted atom to String cannot fail");
    output
}

impl std::fmt::Display for SExpr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SExpr::Atom(s) => write!(f, "{s}"),
            SExpr::List(items) => {
                write!(f, "(")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, ")")
            }
        }
    }
}

/// Parse a single S-expression from a string.
///
/// Lists may nest at most 1,024 levels, because an [`SExpr`] is formatted
/// and dropped recursively. Deeper input returns an error.
pub fn parse_sexpr(input: &str) -> Result<SExpr, String> {
    struct Parser<'a> {
        input: &'a str,
        offset: usize,
        depth: usize,
    }

    impl<'a> Parser<'a> {
        fn new(input: &'a str) -> Self {
            Self {
                input,
                offset: 0,
                depth: 0,
            }
        }

        fn parse(mut self) -> Result<SExpr, String> {
            self.skip_ws();
            if self.is_eof() {
                return Err("expected S-expression, found end of input".to_string());
            }

            let expr = self.parse_expr()?;
            self.skip_ws();
            if !self.is_eof() {
                return Err(format!("unexpected trailing input at byte {}", self.offset));
            }
            Ok(expr)
        }

        fn parse_expr(&mut self) -> Result<SExpr, String> {
            match self.peek_char() {
                Some('(') => self.parse_list(),
                Some('"') => self.parse_quoted_atom(),
                Some(')') => Err(format!("unexpected ')' at byte {}", self.offset)),
                Some(_) => self.parse_atom(),
                None => Err("expected S-expression, found end of input".to_string()),
            }
        }

        fn parse_list(&mut self) -> Result<SExpr, String> {
            if self.depth >= MAX_NESTED_OUTPUT_DEPTH {
                return Err(format!(
                    "lists nest deeper than {MAX_NESTED_OUTPUT_DEPTH} levels at byte {}",
                    self.offset
                ));
            }
            self.depth += 1;
            self.consume_char();
            let mut items = Vec::new();

            loop {
                self.skip_ws();
                match self.peek_char() {
                    Some(')') => {
                        self.consume_char();
                        self.depth -= 1;
                        return Ok(SExpr::List(items));
                    }
                    Some(_) => items.push(self.parse_expr()?),
                    None => return Err("unterminated list: expected ')'".to_string()),
                }
            }
        }

        fn parse_atom(&mut self) -> Result<SExpr, String> {
            let start = self.offset;
            while let Some(ch) = self.peek_char() {
                if ch.is_whitespace() || ch == '(' || ch == ')' || ch == '"' {
                    break;
                }
                self.consume_char();
            }

            if self.offset == start {
                return Err(format!("expected atom at byte {start}"));
            }

            Ok(SExpr::Atom(self.input[start..self.offset].to_string()))
        }

        fn parse_quoted_atom(&mut self) -> Result<SExpr, String> {
            self.consume_char();
            let mut atom = String::new();

            loop {
                match self.consume_char() {
                    Some('"') => return Ok(SExpr::Atom(atom)),
                    Some('\\') => match self.consume_char() {
                        Some('"') => atom.push('"'),
                        Some('\\') => atom.push('\\'),
                        Some('n') => atom.push('\n'),
                        Some('r') => atom.push('\r'),
                        Some('t') => atom.push('\t'),
                        Some(other) => {
                            return Err(format!(
                                "unsupported escape '\\{other}' at byte {}",
                                self.offset
                            ));
                        }
                        None => {
                            return Err("unterminated quoted atom after escape".to_string());
                        }
                    },
                    Some(ch) => atom.push(ch),
                    None => return Err("unterminated quoted atom".to_string()),
                }
            }
        }

        fn skip_ws(&mut self) {
            while self.peek_char().is_some_and(char::is_whitespace) {
                self.consume_char();
            }
        }

        fn is_eof(&self) -> bool {
            self.offset >= self.input.len()
        }

        fn peek_char(&self) -> Option<char> {
            self.input[self.offset..].chars().next()
        }

        fn consume_char(&mut self) -> Option<char> {
            let ch = self.peek_char()?;
            self.offset += ch.len_utf8();
            Some(ch)
        }
    }

    Parser::new(input).parse()
}

/// Serializer for parse trees
pub struct TreeSerializer<'a> {
    /// Source code bytes
    pub source: &'a [u8],
    /// Whether to include unnamed nodes
    pub include_unnamed: bool,
    /// Maximum text length for leaf nodes
    pub max_text_length: Option<usize>,
}

impl<'a> TreeSerializer<'a> {
    pub fn new(source: &'a [u8]) -> Self {
        Self {
            source,
            include_unnamed: false,
            max_text_length: Some(100),
        }
    }

    /// Include unnamed nodes in serialization
    pub fn with_unnamed_nodes(mut self) -> Self {
        self.include_unnamed = true;
        self
    }

    /// Set maximum text length for leaf nodes
    pub fn with_max_text_length(mut self, max_length: Option<usize>) -> Self {
        self.max_text_length = max_length;
        self
    }

    /// Serialize a tree to indented JSON.
    ///
    /// # Errors
    ///
    /// Returns an error for a tree nested deeper than 1,024 levels.
    pub fn serialize_tree(&self, tree: &Tree) -> Result<String, serde_json::Error> {
        #[cfg(feature = "pure-rust")]
        let root = self.serialize_node(&tree.root)?;
        #[cfg(not(feature = "pure-rust"))]
        let root = self.serialize_node(tree.root_node())?;
        serde_json::to_string_pretty(&root)
    }

    /// Serialize a single node and its descendants.
    ///
    /// # Errors
    ///
    /// Returns an error when the node nests deeper than 1,024 levels. Dropping
    /// a much deeper value would overflow the stack.
    #[cfg(feature = "pure-rust")]
    pub fn serialize_node(&self, node: &Node) -> Result<SerializedNode, serde_json::Error> {
        build_nested(
            node,
            |_| true,
            |node, children| SerializedNode {
                kind: node.kind().to_string(),
                is_named: node.is_named,
                field_name: serialized_field_name(node),
                start_position: (
                    position::to_usize_pos(node.start_point.row),
                    position::to_usize_pos(node.start_point.column),
                ),
                end_position: (
                    position::to_usize_pos(node.end_point.row),
                    position::to_usize_pos(node.end_point.column),
                ),
                start_byte: node.start_byte,
                end_byte: node.end_byte,
                // Only leaves carry text.
                text: children.is_empty().then(|| {
                    let text = text::leaf_text(self.source, node.start_byte, node.end_byte);
                    text::truncate(&text, self.max_text_length)
                }),
                children,
                is_error: node.is_error,
                is_missing: node.is_missing,
            },
        )
    }

    /// Serialize a single node and its descendants.
    ///
    /// # Errors
    ///
    /// Returns an error when the node nests deeper than 1,024 levels.
    #[cfg(not(feature = "pure-rust"))]
    pub fn serialize_node(&self, node: Node) -> Result<SerializedNode, serde_json::Error> {
        self.serialize_node_at(node, 1)
    }

    #[cfg(not(feature = "pure-rust"))]
    fn serialize_node_at(
        &self,
        node: Node,
        depth: usize,
    ) -> Result<SerializedNode, serde_json::Error> {
        if depth > MAX_NESTED_OUTPUT_DEPTH {
            return Err(nested_output_too_deep());
        }
        let mut serialized = SerializedNode {
            kind: node.kind().to_string(),
            is_named: node.is_named(),
            field_name: node.field_name().map(|s| s.to_string()),
            start_position: (
                position::to_usize_pos(node.start_position().row),
                position::to_usize_pos(node.start_position().column),
            ),
            end_position: (
                position::to_usize_pos(node.end_position().row),
                position::to_usize_pos(node.end_position().column),
            ),
            start_byte: node.start_byte(),
            end_byte: node.end_byte(),
            text: None,
            children: Vec::new(),
            is_error: node.is_error(),
            is_missing: node.is_missing(),
        };

        // Add text for leaf nodes
        if node.child_count() == 0 {
            if let Ok(text) = node.utf8_text(self.source) {
                let text = text::truncate(text, self.max_text_length);
                serialized.text = Some(text);
            }
        }

        // Serialize children
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let child = cursor.node();
                if self.include_unnamed || child.is_named() {
                    serialized
                        .children
                        .push(self.serialize_node_at(child, depth + 1)?);
                }

                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }

        Ok(serialized)
    }
}

/// Compact serialization format
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactNode {
    #[serde(rename = "t")]
    pub kind: String,
    #[serde(rename = "s", skip_serializing_if = "Option::is_none")]
    pub start: Option<usize>,
    #[serde(rename = "e", skip_serializing_if = "Option::is_none")]
    pub end: Option<usize>,
    #[serde(rename = "f", skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(rename = "c", skip_serializing_if = "Vec::is_empty", default)]
    pub children: Vec<CompactNode>,
    #[serde(rename = "x", skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Compact serializer
pub struct CompactSerializer<'a> {
    source: &'a [u8],
}

impl<'a> CompactSerializer<'a> {
    pub fn new(source: &'a [u8]) -> Self {
        Self { source }
    }

    /// Serialize the named nodes of a tree to compact JSON.
    ///
    /// # Errors
    ///
    /// Returns an error when the named nodes nest deeper than 1,024 levels.
    #[cfg(feature = "pure-rust")]
    pub fn serialize_tree(&self, tree: &Tree) -> Result<String, serde_json::Error> {
        let root = self.serialize_node(tree.root_node())?;
        serde_json::to_string(&root)
    }

    #[cfg(not(feature = "pure-rust"))]
    pub fn serialize_tree(&self, tree: &Tree) -> Result<String, serde_json::Error> {
        let root_node = tree.root_node();
        let root = self.serialize_node(&root_node);
        serde_json::to_string(&root)
    }

    #[cfg(feature = "pure-rust")]
    fn serialize_node(&self, node: &Node) -> Result<CompactNode, serde_json::Error> {
        build_nested(
            node,
            |child| child.is_named,
            |node, children| {
                let is_leaf = node.child_count() == 0;
                CompactNode {
                    kind: node.kind().to_string(),
                    // Don't include position for leaf nodes to save space
                    start: (!is_leaf).then_some(node.start_byte),
                    end: (!is_leaf).then_some(node.end_byte),
                    field: serialized_field_name(node),
                    children,
                    text: is_leaf
                        .then(|| node.utf8_text(self.source).ok().map(str::to_string))
                        .flatten(),
                }
            },
        )
    }

    #[cfg(not(feature = "pure-rust"))]
    fn serialize_node(&self, node: &Node) -> CompactNode {
        let mut compact = CompactNode {
            kind: node.kind().to_string(),
            start: Some(node.start_byte()),
            end: Some(node.end_byte()),
            field: node.field_name().map(|s| s.to_string()),
            children: Vec::new(),
            text: None,
        };

        if node.child_count() == 0 {
            compact.text = node.utf8_text(self.source).ok().map(|s| s.to_string());
            // Don't include position for leaf nodes to save space
            compact.start = None;
            compact.end = None;
        } else {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    if child.is_named() {
                        compact.children.push(self.serialize_node(&child));
                    }

                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        compact
    }
}

/// S-expression format serializer
pub struct SExpressionSerializer<'a> {
    source: &'a [u8],
    include_positions: bool,
}

impl<'a> SExpressionSerializer<'a> {
    pub fn new(source: &'a [u8]) -> Self {
        Self {
            source,
            include_positions: false,
        }
    }

    pub fn with_positions(mut self) -> Self {
        self.include_positions = true;
        self
    }

    /// Write a tree of any depth as an S-expression.
    ///
    /// [`parse_sexpr`] reads the result back only when the tree nests at
    /// most 1,024 levels.
    #[cfg(feature = "pure-rust")]
    pub fn serialize_tree(&self, tree: &Tree) -> String {
        self.serialize_node(tree.root_node())
    }

    #[cfg(not(feature = "pure-rust"))]
    pub fn serialize_tree(&self, tree: &Tree) -> String {
        let root_node = tree.root_node();
        self.serialize_node(&root_node)
    }

    #[cfg(feature = "pure-rust")]
    fn serialize_node(&self, node: &Node) -> String {
        let mut result = String::new();
        // One iterator per open list, so tree depth stays off the call stack.
        let mut open = Vec::new();
        self.open_node(node, &mut result, &mut open);
        while let Some(children) = open.last_mut() {
            let Some(child) = children.next() else {
                result.push(')');
                open.pop();
                continue;
            };
            result.push(' ');
            if let Some(field_name) = serialized_field_name(child) {
                result.push_str(&field_name);
                result.push_str(": ");
            }
            self.open_node(child, &mut result, &mut open);
        }
        result
    }

    /// Write a leaf in full, or the head of a list and leave it open.
    #[cfg(feature = "pure-rust")]
    fn open_node<'tree>(
        &self,
        node: &'tree Node,
        result: &mut String,
        open: &mut Vec<std::slice::Iter<'tree, Node>>,
    ) {
        if node.child_count() == 0 {
            if let Ok(text) = node.utf8_text(self.source) {
                result.push_str(&quoted_atom(text));
            }
            return;
        }
        result.push('(');
        result.push_str(node.kind());
        if self.include_positions {
            result.push_str(&format!(
                " [{},{}-{},{}]",
                node.start_point.row,
                node.start_point.column,
                node.end_point.row,
                node.end_point.column
            ));
        }
        open.push(node.children().iter());
    }

    #[cfg(not(feature = "pure-rust"))]
    fn serialize_node(&self, node: &Node) -> String {
        let mut result = String::new();

        if node.child_count() == 0 {
            // Leaf node
            if let Ok(text) = node.utf8_text(self.source) {
                result.push_str(&quoted_atom(text));
            }
        } else {
            // Internal node
            result.push('(');
            result.push_str(node.kind());

            if self.include_positions {
                result.push_str(&format!(
                    " [{},{}-{},{}]",
                    node.start_position().row,
                    node.start_position().column,
                    node.end_position().row,
                    node.end_position().column
                ));
            }

            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    result.push(' ');
                    if let Some(field_name) = cursor.field_name() {
                        result.push_str(&format!("{}: ", field_name));
                    }
                    result.push_str(&self.serialize_node(&cursor.node()));

                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }

            result.push(')');
        }

        result
    }
}

/// Binary format for efficient storage
#[derive(Debug, Clone)]
pub struct BinaryFormat {
    /// Node types indexed by ID
    pub node_types: Vec<String>,
    /// Field names indexed by ID
    pub field_names: Vec<String>,
    /// Binary tree data
    pub tree_data: Vec<u8>,
}

/// Error returned when a [`BinaryFormat`] payload cannot be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BinaryDecodeError {
    /// The tree data is empty, so there is no root node to decode.
    #[error("binary tree data is empty")]
    EmptyInput,
    /// The tree data ended before a complete node could be read.
    #[error(
        "binary tree data is truncated at byte {offset}: needed {needed} byte(s), {remaining} remaining"
    )]
    Truncated {
        /// Byte offset at which reading failed.
        offset: usize,
        /// Number of bytes required for the field being read.
        needed: usize,
        /// Number of bytes remaining at `offset`.
        remaining: usize,
    },
    /// A node referenced a type id absent from `node_types`.
    #[error("unknown binary node type id {0}")]
    UnknownNodeType(u16),
    /// A node referenced a field id absent from `field_names`.
    #[error("unknown binary field name id {0}")]
    UnknownFieldName(u16),
    /// A node carried flag bits the encoder never writes.
    #[error("unknown binary node flags 0x{0:02x}")]
    UnknownFlags(u8),
    /// Bytes remained after the root node was decoded.
    #[error("binary tree data has {0} trailing byte(s) after the root node")]
    TrailingBytes(usize),
    /// A node claimed a byte range whose end precedes its start.
    #[error("binary node has invalid byte range {start}..{end}")]
    InvalidByteRange {
        /// Start byte offset of the node.
        start: usize,
        /// End byte offset of the node.
        end: usize,
    },
    /// The tree nested deeper than the decoder allows.
    #[error("binary tree nesting exceeds the maximum depth of {0}")]
    DepthLimitExceeded(usize),
}

/// Maximum nesting depth accepted by [`BinaryFormat::deserialize`].
///
/// Decoding itself is iterative, but the decoded [`SerializedNode`] tree
/// drops recursively, so an unbounded crafted payload could overflow the
/// call stack when the returned tree is dropped. The cap keeps decode and
/// drop within a stack budget verified well below the overflow point,
/// while staying far above depths the recursive encoder can produce.
const MAX_BINARY_TREE_DEPTH: usize = 4096;

impl BinaryFormat {
    /// Decode this binary format back into a [`SerializedNode`] tree.
    ///
    /// This is the inverse of [`BinarySerializer::serialize_tree`] for every
    /// field the binary layout stores: node kind, named/error/missing flags,
    /// field name, byte range, and children. Row/column positions and leaf
    /// text are not stored in the layout, so decoded nodes report
    /// `(0, 0)` positions and `text: None` rather than fabricated values.
    ///
    /// Under the pure-Rust backend the encoder writes the raw language
    /// field id (and never populates `field_names`), so decoded field names
    /// use the same `field_<id>` placeholder as [`TreeSerializer`]; under
    /// the tree-sitter backends the id indexes `field_names`.
    ///
    /// # Errors
    ///
    /// Returns [`BinaryDecodeError`] for empty, truncated, or trailing
    /// data, for unknown node-type/field ids or flag bits, for a node byte
    /// range whose end precedes its start, and for nesting deeper than
    /// `MAX_BINARY_TREE_DEPTH`. Decoding is iterative, but the returned
    /// tree drops recursively, so depth is capped rather than heap-bound.
    pub fn deserialize(&self) -> Result<SerializedNode, BinaryDecodeError> {
        if self.tree_data.is_empty() {
            return Err(BinaryDecodeError::EmptyInput);
        }
        let mut reader = BinaryReader {
            data: &self.tree_data,
            offset: 0,
        };
        // Each frame owns a node whose children are still being read;
        // `remaining` counts children not yet started.
        struct Frame {
            node: SerializedNode,
            remaining: usize,
        }
        let (root, root_children) = self.read_node_header(&mut reader)?;
        let mut stack = vec![Frame {
            node: root,
            remaining: root_children,
        }];
        let root = loop {
            let top = stack.last_mut().expect("stack holds the root frame");
            if top.remaining == 0 {
                let completed = stack.pop().expect("frame exists").node;
                match stack.last_mut() {
                    Some(parent) => parent.node.children.push(completed),
                    None => break completed,
                }
                continue;
            }
            top.remaining -= 1;
            if stack.len() >= MAX_BINARY_TREE_DEPTH {
                return Err(BinaryDecodeError::DepthLimitExceeded(MAX_BINARY_TREE_DEPTH));
            }
            let (node, child_count) = self.read_node_header(&mut reader)?;
            stack.push(Frame {
                node,
                remaining: child_count,
            });
        };
        let trailing = self.tree_data.len() - reader.offset;
        if trailing > 0 {
            return Err(BinaryDecodeError::TrailingBytes(trailing));
        }
        Ok(root)
    }

    fn read_node_header(
        &self,
        reader: &mut BinaryReader<'_>,
    ) -> Result<(SerializedNode, usize), BinaryDecodeError> {
        let type_id = reader.read_u16()?;
        let kind = self
            .node_types
            .get(usize::from(type_id))
            .ok_or(BinaryDecodeError::UnknownNodeType(type_id))?
            .clone();
        let flags = reader.read_u8()?;
        if flags & !0x0F != 0 {
            return Err(BinaryDecodeError::UnknownFlags(flags));
        }
        let field_name = if flags & 0x08 != 0 {
            let field_id = reader.read_u16()?;
            Some(self.decode_field_name(field_id)?)
        } else {
            None
        };
        let start_byte = usize::try_from(reader.read_u32()?).unwrap_or(usize::MAX);
        let end_byte = usize::try_from(reader.read_u32()?).unwrap_or(usize::MAX);
        if end_byte < start_byte {
            return Err(BinaryDecodeError::InvalidByteRange {
                start: start_byte,
                end: end_byte,
            });
        }
        let child_count = usize::from(reader.read_u16()?);
        let node = SerializedNode {
            kind,
            is_named: flags & 0x01 != 0,
            field_name,
            start_position: (0, 0),
            end_position: (0, 0),
            start_byte,
            end_byte,
            text: None,
            children: Vec::new(),
            is_error: flags & 0x02 != 0,
            is_missing: flags & 0x04 != 0,
        };
        Ok((node, child_count))
    }

    #[cfg(feature = "pure-rust")]
    fn decode_field_name(&self, field_id: u16) -> Result<String, BinaryDecodeError> {
        Ok(format!("field_{field_id}"))
    }

    #[cfg(not(feature = "pure-rust"))]
    fn decode_field_name(&self, field_id: u16) -> Result<String, BinaryDecodeError> {
        self.field_names
            .get(usize::from(field_id))
            .cloned()
            .ok_or(BinaryDecodeError::UnknownFieldName(field_id))
    }
}

struct BinaryReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl BinaryReader<'_> {
    fn read_bytes<const N: usize>(&mut self) -> Result<[u8; N], BinaryDecodeError> {
        let remaining = self.data.len() - self.offset;
        if remaining < N {
            return Err(BinaryDecodeError::Truncated {
                offset: self.offset,
                needed: N,
                remaining,
            });
        }
        let bytes: [u8; N] = self.data[self.offset..self.offset + N]
            .try_into()
            .expect("slice length matches the const generic length");
        self.offset += N;
        Ok(bytes)
    }

    fn read_u8(&mut self) -> Result<u8, BinaryDecodeError> {
        Ok(self.read_bytes::<1>()?[0])
    }

    fn read_u16(&mut self) -> Result<u16, BinaryDecodeError> {
        Ok(u16::from_le_bytes(self.read_bytes::<2>()?))
    }

    fn read_u32(&mut self) -> Result<u32, BinaryDecodeError> {
        Ok(u32::from_le_bytes(self.read_bytes::<4>()?))
    }
}

/// Binary serializer for compact storage
#[allow(dead_code)]
pub struct BinarySerializer {
    node_type_map: HashMap<String, u16>,
    field_name_map: HashMap<String, u16>,
    node_types: Vec<String>,
    field_names: Vec<String>,
}

impl Default for BinarySerializer {
    fn default() -> Self {
        Self::new()
    }
}

impl BinarySerializer {
    pub fn new() -> Self {
        Self {
            node_type_map: HashMap::new(),
            field_name_map: HashMap::new(),
            node_types: Vec::new(),
            field_names: Vec::new(),
        }
    }

    #[cfg(feature = "pure-rust")]
    pub fn serialize_tree(&mut self, tree: &Tree) -> BinaryFormat {
        let mut tree_data = Vec::new();
        self.serialize_node_binary(tree.root_node(), &mut tree_data);

        BinaryFormat {
            node_types: self.node_types.clone(),
            field_names: self.field_names.clone(),
            tree_data,
        }
    }

    #[cfg(not(feature = "pure-rust"))]
    pub fn serialize_tree(&mut self, tree: &Tree) -> BinaryFormat {
        let mut tree_data = Vec::new();
        let root_node = tree.root_node();
        self.serialize_node_binary(&root_node, &mut tree_data);

        BinaryFormat {
            node_types: self.node_types.clone(),
            field_names: self.field_names.clone(),
            tree_data,
        }
    }

    fn get_node_type_id(&mut self, kind: &str) -> u16 {
        if let Some(&id) = self.node_type_map.get(kind) {
            id
        } else {
            let id = self.node_types.len() as u16;
            self.node_types.push(kind.to_string());
            self.node_type_map.insert(kind.to_string(), id);
            id
        }
    }

    #[allow(dead_code)]
    fn get_field_name_id(&mut self, name: &str) -> u16 {
        if let Some(&id) = self.field_name_map.get(name) {
            id
        } else {
            let id = self.field_names.len() as u16;
            self.field_names.push(name.to_string());
            self.field_name_map.insert(name.to_string(), id);
            id
        }
    }

    #[cfg(feature = "pure-rust")]
    fn serialize_node_binary(&mut self, root: &Node, output: &mut Vec<u8>) {
        // The layout is preorder, so pending nodes replace the call stack.
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            // Write node type ID (2 bytes)
            let type_id = self.get_node_type_id(node.kind());
            output.extend_from_slice(&type_id.to_le_bytes());

            // Write flags (1 byte)
            let mut flags = 0u8;
            if node.is_named {
                flags |= 0x01;
            }
            if node.is_error {
                flags |= 0x02;
            }
            if node.is_missing {
                flags |= 0x04;
            }
            if node.field_id.is_some() {
                flags |= 0x08;
            }
            output.push(flags);

            // Write field ID if present (2 bytes)
            if let Some(field_id) = node.field_id {
                output.extend_from_slice(&field_id.to_le_bytes());
            }

            // Write positions (4 bytes each)
            output.extend_from_slice(&(node.start_byte as u32).to_le_bytes());
            output.extend_from_slice(&(node.end_byte as u32).to_le_bytes());

            // Write child count (2 bytes)
            let child_count = node.child_count() as u16;
            output.extend_from_slice(&child_count.to_le_bytes());

            if child_count > 0 {
                pending.extend(node.children().iter().rev());
            }
        }
    }

    #[cfg(not(feature = "pure-rust"))]
    fn serialize_node_binary(&mut self, node: &Node, output: &mut Vec<u8>) {
        // Write node type ID (2 bytes)
        let type_id = self.get_node_type_id(node.kind());
        output.extend_from_slice(&type_id.to_le_bytes());

        // Write flags (1 byte)
        let mut flags = 0u8;
        if node.is_named() {
            flags |= 0x01;
        }
        if node.is_error() {
            flags |= 0x02;
        }
        if node.is_missing() {
            flags |= 0x04;
        }
        if node.field_name().is_some() {
            flags |= 0x08;
        }
        output.push(flags);

        // Write field name ID if present (2 bytes)
        if let Some(field_name) = node.field_name() {
            let field_id = self.get_field_name_id(field_name);
            output.extend_from_slice(&field_id.to_le_bytes());
        }

        // Write positions (4 bytes each)
        output.extend_from_slice(&(node.start_byte() as u32).to_le_bytes());
        output.extend_from_slice(&(node.end_byte() as u32).to_le_bytes());

        // Write child count (2 bytes)
        let child_count = node.child_count() as u16;
        output.extend_from_slice(&child_count.to_le_bytes());

        // Serialize children
        if child_count > 0 {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    self.serialize_node_binary(&cursor.node(), output);
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }
}

/// Simple JSON serialization for parse trees
///
/// This provides a minimal JSON representation suitable for debugging and testing.
/// For more complex serialization needs, use the TreeSerializer above.
///
/// # Errors
///
/// Returns an error when the node nests deeper than 1,024 levels. Dropping a
/// much deeper [`Value`] would overflow the stack. Cloning one near the limit
/// can need more than 2 MB of stack in a debug build.
#[cfg(feature = "serialization")]
pub fn node_to_json(
    node: &crate::pure_parser::ParsedNode,
    src: &[u8],
    lang: &crate::pure_parser::TSLanguage,
) -> Result<Value, serde_json::Error> {
    // Names and spans come from the node and language alone.
    let _ = src;
    build_nested(
        node,
        |_| true,
        |node, children| {
            // Move the children in. `json!` would copy them recursively.
            let mut object = serde_json::Map::new();
            object.insert("kind".into(), get_symbol_name(lang, node.symbol).into());
            object.insert("start_byte".into(), node.start_byte.into());
            object.insert("end_byte".into(), node.end_byte.into());
            object.insert("children".into(), Value::Array(children));
            Value::Object(object)
        },
    )
}

/// Convert a tree to JSON (convenience wrapper)
///
/// # Errors
///
/// Returns an error when the tree nests deeper than 1,024 levels.
#[cfg(feature = "serialization")]
pub fn tree_to_json(
    root: &crate::pure_parser::ParsedNode,
    src: &[u8],
    lang: &crate::pure_parser::TSLanguage,
) -> Result<Value, serde_json::Error> {
    node_to_json(root, src, lang)
}

/// Get symbol name from language tables
#[cfg(feature = "serialization")]
fn get_symbol_name(lang: &crate::pure_parser::TSLanguage, symbol: u16) -> String {
    // SAFETY: `symbol_names` is a static array of `symbol_count` C-string pointers
    // from the TSLanguage. `symbol` is bounds-checked before indexing. The
    // resulting pointer is null-checked before calling `CStr::from_ptr`.
    unsafe {
        if lang.symbol_names.is_null() || symbol as u32 >= lang.symbol_count {
            return format!("UNKNOWN_{}", symbol);
        }

        let symbol_names =
            std::slice::from_raw_parts(lang.symbol_names, lang.symbol_count as usize);

        let name_ptr = symbol_names[symbol as usize];
        if name_ptr.is_null() {
            return format!("NULL_{}", symbol);
        }

        // Convert C string to Rust string
        std::ffi::CStr::from_ptr(name_ptr as *const i8)
            .to_string_lossy()
            .into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_serialized_node_creation() {
        let node = SerializedNode {
            kind: "identifier".to_string(),
            is_named: true,
            field_name: None,
            start_position: (0, 0),
            end_position: (0, 5),
            start_byte: 0,
            end_byte: 5,
            text: Some("hello".to_string()),
            children: vec![],
            is_error: false,
            is_missing: false,
        };

        assert_eq!(node.kind, "identifier");
        assert_eq!(node.text, Some("hello".to_string()));
    }

    #[test]
    fn test_compact_node_serialization() {
        let node = CompactNode {
            kind: "id".to_string(),
            start: None,
            end: None,
            field: None,
            children: vec![],
            text: Some("test".to_string()),
        };

        let json = serde_json::to_string(&node).unwrap();
        assert!(json.contains("\"t\":\"id\""));
        assert!(json.contains("\"x\":\"test\""));
    }

    #[test]
    fn test_s_expression_format() {
        // Test would use actual Tree-sitter nodes
        // This is a placeholder showing the expected format
        let expected = "(program (function_declaration name: (identifier \"main\")))";
        assert!(expected.contains("function_declaration"));
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn parse_sexpr_accepts_serialized_leaf_text_escaped_by_tree_serializer() {
        let source = b"quote\" slash\\\n\t";
        let leaf = Node::builder(0, vec![], 0, source.len()).build();
        let rendered = SExpressionSerializer::new(source).serialize_node(&leaf);

        assert_eq!(rendered, "\"quote\\\" slash\\\\\\n\\t\"");
        assert_eq!(
            parse_sexpr(&rendered).unwrap(),
            SExpr::atom("quote\" slash\\\n\t")
        );
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn parse_sexpr_accepts_empty_serialized_leaf_text() {
        let leaf = Node::builder(0, vec![], 0, 0).build();
        let rendered = SExpressionSerializer::new(b"").serialize_node(&leaf);

        assert_eq!(rendered, "\"\"");
        assert_eq!(parse_sexpr(&rendered).unwrap(), SExpr::atom(""));
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn sexpr_field_label_precedes_child_parens_not_inside() {
        // Canonical tree-sitter form is `field: (Kind ...)`, as emitted by
        // ts_compat::Node::write_sexp, not `(field: Kind ...)`.
        let source = b"ab";
        let inner_leaf = Node::builder(0, vec![], 0, 1).build();
        let fielded_internal = Node::builder(5, vec![inner_leaf], 0, 1)
            .field_id(Some(3))
            .build();
        let fielded_leaf = Node::builder(0, vec![], 1, 2).field_id(Some(4)).build();
        let parent = Node::builder(5, vec![fielded_internal, fielded_leaf], 0, 2).build();

        let rendered = SExpressionSerializer::new(source).serialize_node(&parent);

        assert_eq!(
            rendered,
            "(Expression field_3: (Expression \"a\") field_4: \"b\")"
        );
        assert!(!rendered.contains("(field_"));
    }

    #[cfg(feature = "pure-rust")]
    fn serializer_test_language() -> &'static crate::pure_parser::TSLanguage {
        use crate::pure_parser::{ExternalScanner, TREE_SITTER_LANGUAGE_VERSION, TSLanguage};
        let symbol_names = Box::leak(Box::new([
            c"expr".as_ptr().cast::<u8>(),
            c"number".as_ptr().cast::<u8>(),
        ]));
        let field_names = Box::leak(Box::new([
            c"unused".as_ptr().cast::<u8>(),
            c"left".as_ptr().cast::<u8>(),
        ]));
        Box::leak(Box::new(TSLanguage {
            version: TREE_SITTER_LANGUAGE_VERSION,
            symbol_count: 2,
            alias_count: 0,
            token_count: 1,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 1,
            production_id_count: 0,
            field_count: 2,
            max_alias_sequence_length: 0,
            production_id_map: std::ptr::null(),
            parse_table: std::ptr::null(),
            small_parse_table: std::ptr::null(),
            small_parse_table_map: std::ptr::null(),
            parse_actions: std::ptr::null(),
            symbol_names: symbol_names.as_ptr(),
            field_names: field_names.as_ptr(),
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: std::ptr::null(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: std::ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
            production_lhs_index: std::ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
        }))
    }

    #[cfg(feature = "pure-rust")]
    fn fielded_test_tree() -> Node {
        let language = serializer_test_language();
        let mut leaf = Node::builder(1, vec![], 0, 1).build();
        leaf.language = Some(language);
        let mut child = Node::builder(0, vec![leaf], 0, 1).field_id(Some(1)).build();
        child.language = Some(language);
        let mut root = Node::builder(0, vec![child], 0, 1).build();
        root.language = Some(language);
        root
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn sexpr_field_label_omitted_for_root_and_nested_children() {
        // The entry-point node has no parent, so its own field_id is never
        // emitted; labels belong to children at every depth.
        let source = b"abcd";
        let leaf = Node::builder(0, vec![], 0, 1).field_id(Some(9)).build();
        let mid = Node::builder(5, vec![leaf], 0, 1).field_id(Some(3)).build();
        let root = Node::builder(5, vec![mid], 0, 4).field_id(Some(7)).build();

        let rendered = SExpressionSerializer::new(source).serialize_node(&root);
        assert_eq!(
            rendered,
            "(Expression field_3: (Expression field_9: \"a\"))"
        );
        assert!(!rendered.contains("field_7"));

        let positioned = SExpressionSerializer::new(source)
            .with_positions()
            .serialize_node(&root);
        assert!(positioned.contains("field_3: (Expression"), "{positioned}");
        assert!(!positioned.contains("(field_"), "{positioned}");
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn tree_serializer_preserves_resolved_kind_and_field_names() {
        let root = fielded_test_tree();
        let serialized = TreeSerializer::new(b"7").serialize_node(&root).unwrap();

        assert_eq!(serialized.kind, "expr");
        let child = &serialized.children[0];
        assert_eq!(child.kind, "expr");
        assert_eq!(child.field_name.as_deref(), Some("left"));
        assert_eq!(child.children[0].kind, "number");
        assert_eq!(child.children[0].text.as_deref(), Some("7"));

        let json = serde_json::to_string(&serialized).unwrap();
        let restored: SerializedNode = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&restored).unwrap(), json);
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn compact_and_sexpr_serializers_preserve_resolved_field_names() {
        let root = fielded_test_tree();
        let compact = CompactSerializer::new(b"7").serialize_node(&root).unwrap();
        assert_eq!(compact.children[0].field.as_deref(), Some("left"));

        let rendered = SExpressionSerializer::new(b"7").serialize_node(&root);
        assert_eq!(rendered, "(expr left: (expr \"7\"))");
        assert_eq!(
            parse_sexpr(&rendered).unwrap(),
            SExpr::list(vec![
                SExpr::atom("expr"),
                SExpr::atom("left:"),
                SExpr::list(vec![SExpr::atom("expr"), SExpr::atom("7")]),
            ])
        );
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn tree_serializer_keeps_field_id_placeholder_without_language() {
        let node = Node::builder(0, vec![], 0, 0).field_id(Some(2)).build();
        let serialized = TreeSerializer::new(b"").serialize_node(&node).unwrap();
        assert_eq!(serialized.field_name.as_deref(), Some("field_2"));
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn parse_sexpr_accepts_multibyte_serialized_leaf_text() {
        let source = "λ7".as_bytes();
        let leaf = Node::builder(0, vec![], 0, source.len()).build();
        let rendered = SExpressionSerializer::new(source).serialize_node(&leaf);

        assert_eq!(rendered, "\"λ7\"");
        assert_eq!(parse_sexpr(&rendered).unwrap(), SExpr::atom("λ7"));

        let serialized = TreeSerializer::new(source)
            .with_max_text_length(None)
            .serialize_node(&leaf)
            .unwrap();
        assert_eq!(serialized.text.as_deref(), Some("λ7"));
    }

    #[test]
    fn test_serialized_node_construction() {
        let node = SerializedNode {
            kind: "identifier".to_string(),
            is_named: true,
            field_name: Some("name".to_string()),
            start_position: (0, 0),
            end_position: (0, 4),
            start_byte: 0,
            end_byte: 4,
            text: Some("test".to_string()),
            children: vec![],
            is_error: false,
            is_missing: false,
        };

        assert_eq!(node.kind, "identifier");
        assert!(node.is_named);
        assert_eq!(node.field_name, Some("name".to_string()));
        assert_eq!(node.text, Some("test".to_string()));
        assert!(node.children.is_empty());
        assert!(!node.is_error);
        assert!(!node.is_missing);
    }

    #[test]
    fn test_tree_serializer_configuration() {
        let source = b"test source code";
        let serializer = TreeSerializer::new(source)
            .with_unnamed_nodes()
            .with_max_text_length(Some(50));

        assert!(serializer.include_unnamed);
        assert_eq!(serializer.max_text_length, Some(50));
        assert_eq!(serializer.source, source);
    }

    #[test]
    #[ignore] // TODO: TreeStatistics type needs to be defined
    fn test_tree_statistics() {
        // TODO: TreeStatistics type needs to be defined - this test is incomplete
        // When TreeStatistics is implemented, uncomment and fix the test below:
        //
        // let mut stats = TreeStatistics::default();
        // assert_eq!(stats.total_nodes, 0);
        // assert_eq!(stats.named_nodes, 0);
        // assert_eq!(stats.max_depth, 0);
        // assert!(stats.node_types.is_empty());
        //
        // // Simulate adding some statistics
        // stats.total_nodes = 10;
        // stats.named_nodes = 7;
        // stats.error_nodes = 1;
        // stats.max_depth = 3;
        // stats.node_types.insert("identifier".to_string(), 4);
        // stats.node_types.insert("function".to_string(), 2);
        //
        // assert_eq!(stats.total_nodes, 10);
        // assert_eq!(stats.named_nodes, 7);
        // assert_eq!(stats.error_nodes, 1);
        // assert_eq!(stats.max_depth, 3);
        // assert_eq!(stats.node_types.len(), 2);
        // assert_eq!(stats.node_types.get("identifier"), Some(&4));
    }

    #[test]
    fn test_serialized_node_with_children() {
        let child1 = SerializedNode {
            kind: "identifier".to_string(),
            is_named: true,
            field_name: None,
            start_position: (0, 0),
            end_position: (0, 3),
            start_byte: 0,
            end_byte: 3,
            text: Some("foo".to_string()),
            children: vec![],
            is_error: false,
            is_missing: false,
        };

        let child2 = SerializedNode {
            kind: "identifier".to_string(),
            is_named: true,
            field_name: None,
            start_position: (0, 4),
            end_position: (0, 7),
            start_byte: 4,
            end_byte: 7,
            text: Some("bar".to_string()),
            children: vec![],
            is_error: false,
            is_missing: false,
        };

        let parent = SerializedNode {
            kind: "binary_expression".to_string(),
            is_named: true,
            field_name: None,
            start_position: (0, 0),
            end_position: (0, 7),
            start_byte: 0,
            end_byte: 7,
            text: None,
            children: vec![child1, child2],
            is_error: false,
            is_missing: false,
        };

        assert_eq!(parent.children.len(), 2);
        assert_eq!(parent.children[0].text, Some("foo".to_string()));
        assert_eq!(parent.children[1].text, Some("bar".to_string()));
    }

    #[test]
    fn test_max_text_length_truncation() {
        let long_text = "This is a very long text that should be truncated";
        let truncated = text::truncate(long_text, Some(20));

        assert_eq!(truncated, "This is a very long ...");
        assert!(truncated.ends_with("..."));
        assert_eq!(truncated.len(), 23); // 20 chars + "..."
    }

    #[test]
    fn test_max_text_length_truncation_respects_utf8_boundaries() {
        let unicode_text = "ééééé";
        let truncated = text::truncate(unicode_text, Some(3));
        assert_eq!(truncated, "é...");
    }

    #[test]
    fn test_max_text_length_truncation_without_limit() {
        let text = "unchanged";
        assert_eq!(text::truncate(text, None), text);
    }

    #[test]
    fn test_error_node_serialization() {
        let error_node = SerializedNode {
            kind: "ERROR".to_string(),
            is_named: false,
            field_name: None,
            start_position: (1, 5),
            end_position: (1, 10),
            start_byte: 15,
            end_byte: 20,
            text: Some("invalid".to_string()),
            children: vec![],
            is_error: true,
            is_missing: false,
        };

        assert!(error_node.is_error);
        assert_eq!(error_node.kind, "ERROR");
        assert!(!error_node.is_named);
    }

    #[test]
    fn test_missing_node_serialization() {
        let missing_node = SerializedNode {
            kind: "identifier".to_string(),
            is_named: true,
            field_name: Some("name".to_string()),
            start_position: (2, 0),
            end_position: (2, 0),
            start_byte: 30,
            end_byte: 30,
            text: None,
            children: vec![],
            is_error: false,
            is_missing: true,
        };

        assert!(missing_node.is_missing);
        assert!(!missing_node.is_error);
        assert_eq!(missing_node.start_byte, missing_node.end_byte);
    }
}
