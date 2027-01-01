//! The generated constructor is a small state machine. Rust supplies its
//! suspended locals via `async`, but extraction is entirely synchronous.
//! A constructor can suspend only to request one child. The driver polls
//! that child *after* the parent returns, so neither polling nor cancelling
//! a deep chain involves recursive calls. No executor or thread-local state.

use crate::Extract;
use crate::errors::{ParseError, ParseErrorReason};
use crate::extract_budget::depth_limit;
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[cfg(feature = "pure-rust")]
pub type Node<'tree> = &'tree crate::pure_parser::ParsedNode;
#[cfg(not(feature = "pure-rust"))]
pub type Node<'tree> = crate::tree_sitter::Node<'tree>;

type Constructor<'tree> = Pin<Box<dyn Future<Output = ()> + 'tree>>;

pub struct Stack<'tree> {
    next: Rc<Cell<Option<Constructor<'tree>>>>,
    depth: usize,
    limit: usize,
}

/// A concrete return type breaks the dependency between the sizes of
/// mutually recursive constructors. Only the result crosses this boundary.
pub struct Child<T>(Rc<Cell<Option<Result<T, ParseError>>>>);

impl<T> Future for Child<T> {
    type Output = Result<T, ParseError>;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        self.0.take().map_or(Poll::Pending, Poll::Ready)
    }
}

impl<'tree> Stack<'tree> {
    pub fn construct<T: 'tree, F>(
        &self,
        node: Option<Node<'tree>>,
        at: usize,
        build: impl FnOnce(Self) -> F,
    ) -> Child<T>
    where
        F: Future<Output = Result<T, ParseError>> + 'tree,
    {
        let result = Rc::new(Cell::new(None));
        if self.depth > self.limit {
            // The previous sibling can end before whitespace or extras.
            let at = node.map_or(at, |node| node.start_byte());
            result.set(Some(Err(ParseError {
                reason: ParseErrorReason::RecursionLimit {
                    depth: self.depth,
                    limit: self.limit,
                },
                start: at,
                end: at,
                expected: Vec::new(),
            })));
        } else {
            let output = Rc::clone(&result);
            let frame = build(Self {
                next: Rc::clone(&self.next),
                depth: self.depth + 1,
                limit: self.limit,
            });
            self.next.set(Some(Box::pin(async move {
                output.set(Some(frame.await));
            })));
        }
        Child(result)
    }
}

pub fn run<'tree, T: Extract<T>>(
    node: Option<Node<'tree>>,
    source: &'tree [u8],
    at: usize,
) -> Result<T, ParseError> {
    let stack = Stack {
        next: Rc::default(),
        depth: 0,
        limit: depth_limit(),
    };
    let mut root = std::pin::pin!(T::__adze_extract(&stack, node, source, at, None));
    let mut active: Vec<Constructor<'_>> = Vec::new();
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        #[cfg(feature = "pure-rust")]
        if let Some(stopped) = crate::parse_stop::requested_error() {
            return Err(stopped);
        }
        if let Some(frame) = active.last_mut() {
            if frame.as_mut().poll(&mut cx).is_ready() {
                active.pop();
                continue;
            }
        } else if let Poll::Ready(value) = root.as_mut().poll(&mut cx) {
            return value;
        }
        // A handwritten override of the hidden protocol must also make
        // progress. Never spin or panic on an unrelated pending future.
        let Some(child) = stack.next.take() else {
            return Err(ParseError {
                reason: ParseErrorReason::MissingToken(
                    "generated extractor suspended without a child".into(),
                ),
                start: at,
                end: at,
                expected: Vec::new(),
            });
        };
        active.push(child);
    }
}

/// A name and a spelling identify a token only within its own grammar.
#[cfg(feature = "pure-rust")]
#[inline]
pub fn same_language(node: Node<'_>, language: &'static crate::pure_parser::TSLanguage) -> bool {
    node.language == Some(std::ptr::from_ref(language))
}

/// An inline alternative can only interpret terminal columns from its own
/// grammar. A different language may use both the same enum name and the
/// same token spellings. Do not let it select a converter.
#[cfg(feature = "pure-rust")]
#[inline]
pub fn inline_children<'tree>(
    node: Node<'tree>,
    language: &'static crate::pure_parser::TSLanguage,
) -> impl Iterator<Item = Node<'tree>> {
    let valid =
        |child: Node<'_>| same_language(child, language) && !child.is_error && !child.is_missing;
    let paired = valid(node)
        && node
            .children
            .iter()
            .all(|child| child.is_extra || valid(child));
    node.children
        .iter()
        .filter(move |child| paired && !child.is_extra)
}

/// Whether the children of `node` are the parts of one inline variant, in order.
/// Each part has its field label, its node kind, and `false` when it may be
/// absent. The kinds keep variants apart that share labels.
#[cfg(not(feature = "pure-rust"))]
pub fn has_shape(node: Node<'_>, name: &str, parts: &[(&str, &str, bool)]) -> bool {
    if node.kind() != name {
        return false;
    }
    let mut parts = parts.iter();
    let mut cursor = node.walk();
    let mut more = cursor.goto_first_child();
    while more {
        if !cursor.node().is_extra() {
            let part = (cursor.field_name(), cursor.node().kind());
            let is_next = |(label, kind, _): &&(&str, &str, bool)| (Some(*label), *kind) == part;
            // Absent parts may be passed over, required ones may not.
            let Some(_) = parts
                .by_ref()
                .find(|next| next.2 || is_next(next))
                .filter(is_next)
            else {
                return false;
            };
        }
        more = cursor.goto_next_sibling();
    }
    parts.all(|(_, _, required)| !required)
}

/// Whether the next field has another node kind than `kind`. The cursor and
/// the position move past the extras before it.
#[cfg(not(feature = "pure-rust"))]
pub fn next_field_is_not(
    cursor: &mut Option<TreeCursor<'_>>,
    last_idx: &mut usize,
    kind: &str,
) -> bool {
    while let Some(at) = cursor {
        let node = at.node();
        if !node.is_extra() {
            return node.kind() != kind;
        }
        *last_idx = node.end_byte();
        if !at.goto_next_sibling() {
            *cursor = None;
        }
    }
    false
}

/// Strip syntax-only wrappers without recursion or per-level allocation.
#[inline]
pub fn variant_node<'tree>(node: Node<'tree>, name: &str) -> (Node<'tree>, &'tree str, usize) {
    unwrap_variant(node, name, true)
}

/// [`variant_node`] for an enum that is itself named `source_file`, in a tree
/// from a grammar that adze generated. The node of that name is no wrapper.
#[inline]
pub fn source_file_variant_node(node: Node<'_>) -> (Node<'_>, &str, usize) {
    unwrap_variant(node, "source_file", false)
}

#[inline]
fn unwrap_variant<'tree>(
    mut node: Node<'tree>,
    name: &str,
    source_file_wraps: bool,
) -> (Node<'tree>, &'tree str, usize) {
    loop {
        // The native ABI stores a C string. Resolve and validate it once for
        // both wrapper removal and all variant comparisons.
        let kind = node.kind();
        #[cfg(feature = "pure-rust")]
        let mut semantic = node.children.iter().filter(|n| !n.is_extra);
        #[cfg(not(feature = "pure-rust"))]
        let mut cursor = node.walk();
        #[cfg(not(feature = "pure-rust"))]
        let mut semantic = node.children(&mut cursor).filter(|n| !n.is_extra());

        let Some(first) = semantic.next() else {
            return (node, kind, 0);
        };
        let count = 1 + semantic.count();
        let wrapper = source_file_wraps && kind == "source_file";
        if wrapper || kind.starts_with('_') || (kind == name && count == 1) {
            node = first;
        } else {
            return (node, kind, count);
        }
    }
}

#[cfg(feature = "pure-rust")]
use super::{TreeCursor, fields::extract_field_with};
#[cfg(not(feature = "pure-rust"))]
use {super::extract_field_with, crate::tree_sitter::TreeCursor};

#[inline]
pub fn fields(node: Node<'_>) -> (Option<TreeCursor<'_>>, usize) {
    #[cfg(feature = "pure-rust")]
    let (mut cursor, at) = (TreeCursor::new(node), node.start_byte);
    #[cfg(not(feature = "pure-rust"))]
    let (mut cursor, at) = (node.walk(), node.start_byte());
    (cursor.goto_first_child().then_some(cursor), at)
}

/// Only generated Rust constructors know which optional carriers were
/// emitted alongside this language. Standalone cursors remain unbound.
#[cfg(feature = "pure-rust")]
#[inline]
pub fn fields_with_descriptor<'tree>(
    node: Node<'tree>,
    descriptor: &'tree crate::generated_schema::GeneratedLanguageDescriptorV2,
) -> (Option<TreeCursor<'tree>>, usize) {
    let (mut cursor, start) = fields(node);
    if let Some(cursor) = &mut cursor {
        cursor.descriptor = Some(descriptor);
    }
    (cursor, start)
}

/// Reuse the same field selection as the synchronous helpers. Advancing
/// this constructor's private cursor before awaiting the value is safe:
/// on failure the whole constructor is discarded.
#[inline]
pub fn field<'tree, LT: Extract<T>, T>(
    stack: &Stack<'tree>,
    cursor: &mut Option<TreeCursor<'tree>>,
    source: &'tree [u8],
    last_idx: &mut usize,
    name: &str,
    leaf: Option<&LT::LeafFn>,
) -> impl Future<Output = Result<T, ParseError>> {
    field_with_policy::<LT, T>(
        stack,
        cursor,
        source,
        last_idx,
        name,
        leaf,
        #[cfg(not(feature = "pure-rust"))]
        false,
    )
}

/// Select a nested value using the same provider policy as direct leaves.
#[inline]
pub fn field_with_policy<'tree, LT: Extract<T>, T>(
    stack: &Stack<'tree>,
    cursor: &mut Option<TreeCursor<'tree>>,
    source: &'tree [u8],
    last_idx: &mut usize,
    name: &str,
    leaf: Option<&LT::LeafFn>,
    #[cfg(not(feature = "pure-rust"))] generated_c: bool,
) -> impl Future<Output = Result<T, ParseError>> {
    let Ok((node, at)): Result<_, core::convert::Infallible> = extract_field_with(
        cursor,
        last_idx,
        name,
        #[cfg(not(feature = "pure-rust"))]
        generated_c,
        #[cfg(feature = "pure-rust")]
        LT::OPTIONAL_TUPLE_SLOT,
        |node, at| Ok((node, at)),
    );
    LT::__adze_extract(stack, node, source, at, leaf)
}
