// Query AST representation
use super::schema_identity::QuerySchemaIdentity;
use adze_ir::SymbolId;
use indexmap::IndexMap;
use std::collections::{BTreeMap, HashMap};
use thiserror::Error;

/// A compiled tree-sitter query
#[derive(Debug, Clone)]
pub struct Query {
    /// The source query string
    pub source: String,
    /// Compiled patterns
    pub patterns: Vec<Pattern>,
    /// Capture names mapped to indices
    pub capture_names: HashMap<String, u32>,
    /// Property settings of all patterns, in written order
    pub property_settings: Vec<PropertySetting>,
    /// Property predicates of all patterns, in written order
    pub property_predicates: Vec<PropertyPredicate>,
    /// Resolved subtype targets per supertype symbol, from the canonical
    /// schema (node-types `subtypes`). A pattern naming a supertype matches
    /// any node whose kind is listed here for that supertype. A kind that is
    /// not a supertype lists the other kinds that the tree shows under its
    /// name.
    pub subtype_targets: HashMap<SymbolId, Vec<SymbolId>>,
    /// Identity of the language schema this query was compiled against.
    ///
    /// [`compile_query`](crate::query::compile_query) records it. A query
    /// parsed without binding (or hand-built) leaves it `None`, and
    /// schema-bound document matching then refuses with
    /// [`QuerySchemaError::UnboundQuery`](crate::query::QuerySchemaError)
    /// instead of returning an empty capture list.
    pub schema_identity: Option<QuerySchemaIdentity>,
    /// Node-kind names recorded at compile time for every symbol a pattern
    /// references, plus every resolved subtype target.
    ///
    /// Symbol ids alone cannot detect an id-space change between two schemas
    /// that declare the same names, so these names are part of the recorded
    /// binding: an execution-time entry compares them with the document's own
    /// id-to-kind mapping.
    pub kind_names: BTreeMap<SymbolId, String>,
}

/// A single pattern in a query
#[derive(Debug, Clone)]
pub struct Pattern {
    /// The root node of the pattern
    pub root: PatternNode,
    /// Predicates associated with this pattern
    pub predicates: Vec<Predicate>,
    /// Start byte offset in the query source
    pub start_byte: usize,
}

/// What the node at a [`PatternNode`] has to be.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum NodeTest {
    /// The kind in [`PatternNode::symbol`], or one of its subtypes.
    #[default]
    Kind,
    /// Any named node, written `(_)`.
    AnyNamed,
    /// Any node, written `_`.
    Any,
    /// An anonymous token with this text, written `"text"`.
    Token(String),
    /// What any one of these patterns matches, written `[...]`.
    OneOf(Vec<PatternChild>),
    /// Text that the parser could not read, written `(ERROR)`.
    Error,
    /// No node of its own: [`PatternNode::children`] are siblings under any
    /// node, written `((a) (b))` or `(a)+` at the top of a query.
    Siblings,
}

/// A node in a query pattern
#[derive(Debug, Clone)]
pub struct PatternNode {
    /// What the node has to be. Every test but [`NodeTest::Kind`] leaves
    /// `symbol` unused.
    pub test: NodeTest,
    /// Symbol ID (node type)
    pub symbol: SymbolId,
    /// Child patterns, in written sequence order. Field assertions added
    /// through [`PatternNode::add_field`] appear here as
    /// [`PatternChild::Field`], interleaved with unfielded children exactly
    /// as written, so sequence matching preserves field/child order.
    pub children: Vec<PatternChild>,
    /// Field assertions in written (insertion) order, mirroring the
    /// [`PatternChild::Field`] entries in `children`. Kept for field-only
    /// lookups; matchers skip entries already sequenced in `children`.
    /// Re-adding a field replaces its pattern but keeps its first position.
    /// Fields inside a mirrored pattern appear only in its `children`. A
    /// full mirror at every level would double the pattern at each one.
    pub fields: IndexMap<String, PatternNode>,
    /// Fields that the node must not have, written `!name`.
    pub absent_fields: Vec<String>,
    /// The supertype that the node has to stand for in its place, written
    /// `(supertype/kind)`.
    pub supertype: Option<SymbolId>,
    /// Capture name (if this node is captured)
    pub capture: Option<u32>,
    /// Further capture names of the same node, as in `(comment) @a @b`.
    pub more_captures: Vec<u32>,
    /// Whether this is a named node
    pub is_named: bool,
    /// Quantifier
    pub quantifier: Quantifier,
}

/// Child pattern (can be a node or anonymous token)
#[derive(Debug, Clone)]
pub enum PatternChild {
    Node(PatternNode),
    /// A quoted token without a capture or quantifier. With one it is a
    /// [`PatternChild::Node`] whose test is [`NodeTest::Token`].
    Token(String),
    Anchor,
    /// A `name: (node)` field assertion in sequence position: it matches
    /// only a child carrying that field name, at this point in the child
    /// sequence, rather than anywhere among the node's children.
    Field {
        /// Required field name on the matched child.
        name: String,
        /// Pattern the field child must match.
        node: Box<PatternNode>,
    },
}

/// One way to fill the place of a pattern node.
#[derive(Clone, Copy)]
pub(crate) enum Branch<'a> {
    /// A node, with the field that its branch names.
    Node(Option<&'a str>, &'a PatternNode),
    /// A quoted token, with the field that its branch names.
    Token(Option<&'a str>),
}

/// Quantifiers for pattern nodes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantifier {
    One,      // Default
    Optional, // ?
    Plus,     // +
    Star,     // *
}

/// Predicates that can be used in patterns
#[derive(Debug, Clone)]
pub enum Predicate {
    /// #eq? predicate
    Eq {
        capture1: u32,
        capture2: Option<u32>,
        value: Option<String>,
    },
    /// #not-eq? predicate
    NotEq {
        capture1: u32,
        capture2: Option<u32>,
        value: Option<String>,
    },
    /// #match? predicate
    Match { capture: u32, regex: String },
    /// #not-match? predicate
    NotMatch { capture: u32, regex: String },
    /// #set! directive
    Set {
        property: String,
        capture: Option<u32>,
        value: Option<String>,
    },
    /// #is? predicate
    Is {
        property: String,
        capture: Option<u32>,
        value: Option<String>,
    },
    /// #is-not? predicate
    IsNot {
        property: String,
        capture: Option<u32>,
        value: Option<String>,
    },
    /// #any-of? predicate
    AnyOf { capture: u32, values: Vec<String> },
    /// Custom predicates
    Custom {
        name: String,
        args: Vec<PredicateArg>,
    },
}

/// Argument to a predicate
#[derive(Debug, Clone)]
pub enum PredicateArg {
    Capture(u32),
    String(String),
}

/// Property settings from #set! directives
#[derive(Debug, Clone)]
pub struct PropertySetting {
    /// The index of the pattern that it stands in, from 0.
    pub pattern_index: usize,
    pub key: String,
    pub value: Option<String>,
    pub capture: Option<u32>,
}

/// Property predicates from #is? and #is-not? directives
#[derive(Debug, Clone)]
pub struct PropertyPredicate {
    /// The index of the pattern that it stands in, from 0.
    pub pattern_index: usize,
    pub key: String,
    pub value: Option<String>,
    pub capture: Option<u32>,
    pub is_positive: bool,
}

/// Errors that can occur during query compilation or execution
#[derive(Debug, Error)]
pub enum QueryError {
    #[error("Syntax error at position {position}: {message}")]
    SyntaxError { position: usize, message: String },

    #[error("Undefined node type: {0}")]
    UndefinedNodeType(String),

    #[error("Invalid field name: {0}")]
    InvalidField(String),

    #[error("Node type {child} is not an admitted child of {owner}")]
    InvalidChild { owner: String, child: String },

    #[error(
        "Quantifier {quantifier} on {child} requires {requirement} in {owner}",
        requirement = if *.quantifier == "?" { "an optional child or field" } else { "a repeated child or field" }
    )]
    InvalidQuantifier {
        owner: String,
        child: String,
        quantifier: &'static str,
    },

    #[error("Invalid capture name: {0}")]
    InvalidCapture(String),

    #[error("Invalid predicate: {0}")]
    InvalidPredicate(String),

    #[error("Invalid regex at position {position}: {message} (pattern: {pattern:?})")]
    RegexError {
        position: usize,
        pattern: String,
        message: String,
    },

    #[error("Capture index out of bounds: {0}")]
    CaptureIndexOutOfBounds(u32),
}

impl Query {
    /// Create a new empty query
    pub fn new() -> Self {
        Query {
            source: String::new(),
            patterns: Vec::new(),
            capture_names: HashMap::new(),
            property_settings: Vec::new(),
            property_predicates: Vec::new(),
            subtype_targets: HashMap::new(),
            schema_identity: None,
            kind_names: BTreeMap::new(),
        }
    }

    /// Get the index for a capture name
    pub fn capture_index(&self, name: &str) -> Option<u32> {
        self.capture_names.get(name).copied()
    }

    /// Get all capture names
    pub fn capture_names(&self) -> Vec<&str> {
        let mut names: Vec<_> = self.capture_names.iter().collect();
        names.sort_by_key(|&(_, &index)| index);
        names.into_iter().map(|(name, _)| name.as_str()).collect()
    }

    /// Get the number of captures
    pub fn capture_count(&self) -> u32 {
        self.capture_names.len() as u32
    }

    /// Get the number of patterns
    pub fn pattern_count(&self) -> usize {
        self.patterns.len()
    }
}

impl PatternNode {
    /// Create a new pattern node
    pub fn new(symbol: SymbolId, is_named: bool) -> Self {
        PatternNode {
            test: NodeTest::Kind,
            symbol,
            children: Vec::new(),
            fields: IndexMap::new(),
            absent_fields: Vec::new(),
            supertype: None,
            capture: None,
            more_captures: Vec::new(),
            is_named,
            quantifier: Quantifier::One,
        }
    }

    /// Create a pattern node with a test other than a node kind.
    pub fn matching(test: NodeTest) -> Self {
        let is_named = !matches!(test, NodeTest::Any | NodeTest::Token(_));
        PatternNode {
            test,
            ..Self::new(SymbolId(0), is_named)
        }
    }

    /// The patterns that can take this node's place: the branches of a
    /// `[...]`, or the node itself. Nested lists are flattened.
    pub(crate) fn branches(&self) -> Vec<Branch<'_>> {
        let mut found = Vec::new();
        let mut pending = vec![Branch::Node(None, self)];
        while let Some(branch) = pending.pop() {
            let Branch::Node(field, node) = branch else {
                found.push(branch);
                continue;
            };
            let NodeTest::OneOf(patterns) = &node.test else {
                found.push(branch);
                continue;
            };
            pending.extend(patterns.iter().rev().filter_map(|pattern| match pattern {
                PatternChild::Node(node) => Some(Branch::Node(field, node)),
                PatternChild::Field { name, node } => Some(Branch::Node(Some(name), node)),
                PatternChild::Token(_) => Some(Branch::Token(field)),
                PatternChild::Anchor => None,
            }));
        }
        found
    }

    /// Set the capture for this node
    pub fn with_capture(mut self, capture: u32) -> Self {
        self.capture = Some(capture);
        self
    }

    /// Set the quantifier
    pub fn with_quantifier(mut self, quantifier: Quantifier) -> Self {
        self.quantifier = quantifier;
        self
    }

    /// Add a child pattern
    pub fn add_child(&mut self, child: PatternChild) {
        self.children.push(child);
    }

    /// Copy this pattern without the `fields` entries its `children` repeat.
    fn without_nested_mirrors(&self) -> PatternNode {
        let strip = |children: &[PatternChild]| -> Vec<_> {
            children
                .iter()
                .map(|child| match child {
                    PatternChild::Node(node) => PatternChild::Node(node.without_nested_mirrors()),
                    PatternChild::Field { name, node } => PatternChild::Field {
                        name: name.clone(),
                        node: Box::new(node.without_nested_mirrors()),
                    },
                    PatternChild::Token(_) | PatternChild::Anchor => child.clone(),
                })
                .collect()
        };
        let children = strip(&self.children);
        // The branches of a list can hold fields of their own.
        let test = match &self.test {
            NodeTest::OneOf(branches) => NodeTest::OneOf(strip(branches)),
            test => test.clone(),
        };
        // Entries inserted directly into `fields` have no other copy.
        let fields = self
            .fields
            .iter()
            .filter(|(field, _)| {
                !children.iter().any(
                    |child| matches!(child, PatternChild::Field { name, .. } if name == *field),
                )
            })
            .map(|(field, node)| (field.clone(), node.without_nested_mirrors()))
            .collect();
        PatternNode {
            test,
            symbol: self.symbol,
            children,
            fields,
            absent_fields: self.absent_fields.clone(),
            supertype: self.supertype,
            capture: self.capture,
            more_captures: self.more_captures.clone(),
            is_named: self.is_named,
            quantifier: self.quantifier,
        }
    }

    /// Add a field assertion at the current sequence position: it is
    /// mirrored in `fields` and sequenced in `children` as
    /// [`PatternChild::Field`], interleaved with any unfielded children
    /// added before or after it.
    pub fn add_field(&mut self, field_name: String, node: PatternNode) {
        self.fields
            .insert(field_name.clone(), node.without_nested_mirrors());
        self.children.push(PatternChild::Field {
            name: field_name,
            node: Box::new(node),
        });
    }
}

impl Default for Query {
    fn default() -> Self {
        Self::new()
    }
}
