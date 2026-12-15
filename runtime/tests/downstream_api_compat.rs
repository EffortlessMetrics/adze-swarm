//! Downstream compatibility witnesses for the open `Extract` contract (#1072).
//!
//! An integration test compiles as a crate *outside* `adze`, so everything here
//! is something an ordinary downstream consumer can do. Grammar expansion from a
//! real downstream crate is covered by `samples/downstream-demo`; this file
//! covers the hand-written half that the starter does not exercise:
//!
//! 1. overriding the fallible [`Extract::try_extract`] entry point with a
//!    structured [`ParseError`] carrying the failing token's byte range,
//! 2. the inherited default for implementations that only write `extract`,
//! 3. a downstream [`ExtractDefault`] implementation,
//! 4. [`WithTryLeaf`]'s fallible transform path, which generated
//!    `#[adze::leaf(try_transform = ...)]` grammars rely on, and
//! 5. the public accessors on a structured error produced downstream.
//!
//! Scope note: this file is `pure-rust` only because constructing a
//! [`ParsedNode`] requires that backend. The standard-backend node signature of
//! `Extract` is exercised by `runtime/tests/api_profile_inventory.rs`, which has
//! both cfg branches.

#![cfg(feature = "pure-rust")]

use adze::errors::{ParseError, ParseErrorReason};
use adze::pure_parser::{ParsedNode, ParsedNodeBuilder};
use adze::{Extract, ExtractDefault, WithTryLeaf};

/// A type declared outside `adze`, exactly like a downstream user's type.
struct FallibleLeaf;

/// Reads the node's own byte span as a decimal integer.
fn leaf_number(node: Option<&ParsedNode>, source: &[u8]) -> u32 {
    node.and_then(|node| source.get(node.start_byte()..node.end_byte()))
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

impl Extract<u32> for FallibleLeaf {
    type LeafFn = ();

    fn extract(
        node: Option<&ParsedNode>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> u32 {
        Self::try_extract(node, source, 0, None)
            .unwrap_or_else(|error| panic!("leaf conversion failed: {error:?}"))
    }

    /// The override a generated `try_transform` grammar emits, written by hand
    /// from outside the crate: failures are structured, not panics.
    fn try_extract(
        node: Option<&ParsedNode>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<u32, ParseError> {
        let Some(node) = node else {
            return Err(ParseError {
                reason: ParseErrorReason::MissingToken("number".to_string()),
                start: 0,
                end: 0,
                expected: vec!["number".to_string()],
            });
        };
        let (start, end) = (node.start_byte(), node.end_byte());
        let text = source
            .get(start..end)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(|| ParseError {
                reason: ParseErrorReason::ConversionFailed(
                    "leaf token text is not valid UTF-8".to_string(),
                ),
                start,
                end,
                expected: Vec::new(),
            })?;
        text.parse::<u32>().map_err(|error| ParseError {
            reason: ParseErrorReason::ConversionFailed(error.to_string()),
            start,
            end,
            expected: Vec::new(),
        })
    }
}

/// A downstream type that only writes the required `extract` method, so it
/// inherits the trait's default `try_extract` (ADR-0008 evolution rule).
struct InfallibleLeaf;

impl Extract<u32> for InfallibleLeaf {
    type LeafFn = ();

    fn extract(
        node: Option<&ParsedNode>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> u32 {
        leaf_number(node, source)
    }
}

/// A downstream type that names a natural default, like an optional field.
struct DefaultLeaf;

impl Extract<u32> for DefaultLeaf {
    type LeafFn = ();

    fn extract(
        node: Option<&ParsedNode>,
        source: &[u8],
        last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> u32 {
        match node {
            Some(node) => leaf_number(Some(node), source),
            None => Self::extract_default(last_idx),
        }
    }
}

impl ExtractDefault<u32> for DefaultLeaf {
    fn extract_default(_last_idx: usize) -> u32 {
        7
    }
}

fn number_node(source: &str) -> ParsedNode {
    ParsedNodeBuilder::new(1, Vec::new(), 0, source.len()).build()
}

#[test]
fn test_downstream_try_extract_override_returns_structured_conversion_failure() {
    let source = b"1 + 99999999999";
    // The node covers the overflowing token, not the whole input.
    let node = ParsedNodeBuilder::new(1, Vec::new(), 4, 15).build();
    let error = <FallibleLeaf as Extract<u32>>::try_extract(Some(&node), source, 0, None)
        .expect_err("an out-of-range integer must be a conversion failure");
    assert!(matches!(
        error.reason,
        ParseErrorReason::ConversionFailed(_)
    ));
    assert_eq!(error.byte_span(), 4..15);
}

#[test]
fn test_downstream_try_extract_override_leaves_infallible_extract_usable() {
    let node = number_node("42");
    assert_eq!(FallibleLeaf::extract(Some(&node), b"42", 0, None), 42);
}

#[test]
fn test_downstream_extract_without_override_keeps_ok_default() {
    let node = number_node("42");
    let value = <InfallibleLeaf as Extract<u32>>::try_extract(Some(&node), b"42", 0, None)
        .expect("the inherited default must not invent a failure");
    assert_eq!(value, 42);
    // Never-panicking absence path: the default wraps `extract`, which returns
    // the type's zero value for a missing node.
    assert_eq!(
        <InfallibleLeaf as Extract<u32>>::try_extract(None, b"", 0, None).unwrap(),
        0
    );
}

#[test]
fn test_downstream_extract_default_impl_is_usable() {
    assert_eq!(<DefaultLeaf as ExtractDefault<u32>>::extract_default(3), 7);
    assert_eq!(DefaultLeaf::extract(None, b"", 3, None), 7);
    let node = number_node("11");
    assert_eq!(DefaultLeaf::extract(Some(&node), b"11", 3, None), 11);
}

#[test]
fn test_downstream_with_try_leaf_transform_success_and_failure() {
    let ok_transform = |text: &str| text.parse::<i32>().map_err(|error| error.to_string());
    let transform: &<WithTryLeaf<i32> as Extract<i32>>::LeafFn = &ok_transform;
    let node = number_node("12");
    let value =
        <WithTryLeaf<i32> as Extract<i32>>::try_extract(Some(&node), b"12", 0, Some(transform))
            .expect("a valid transform must succeed");
    assert_eq!(value, 12);

    let source = b"2147483648";
    let node = number_node("2147483648");
    let error =
        <WithTryLeaf<i32> as Extract<i32>>::try_extract(Some(&node), source, 0, Some(transform))
            .expect_err("an overflowing transform must fail, not panic");
    assert!(matches!(
        error.reason,
        ParseErrorReason::ConversionFailed(_)
    ));
    assert_eq!(error.byte_span(), 0..10);
}

#[test]
fn test_downstream_structured_error_accessors_are_public() {
    let source = "1 + 99999999999";
    let node = ParsedNodeBuilder::new(1, Vec::new(), 4, 15).build();
    let error =
        <FallibleLeaf as Extract<u32>>::try_extract(Some(&node), source.as_bytes(), 0, None)
            .expect_err("the checked witness must fail");
    assert_eq!(error.byte_span(), 4..15);
    let span = error.source_span(source.as_bytes());
    assert_eq!(span.start.byte, 4);
    assert_eq!(span.end.byte, 15);
    let rendered = error.display_with_source(source).to_string();
    assert!(
        rendered.contains("bytes 4..15"),
        "downstream rendering should name the byte span, got: {rendered}"
    );
}
