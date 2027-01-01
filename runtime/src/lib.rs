// Runtime crate needs unsafe for FFI bindings and performance-critical operations
#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(private_interfaces)]
#![cfg_attr(feature = "strict_api", deny(unreachable_pub))]
#![cfg_attr(not(feature = "strict_api"), warn(unreachable_pub))]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), allow(missing_docs))]
#![allow(
    clippy::missing_safety_doc,
    reason = "FFI safety invariants are documented at the module boundary for generated/runtime entry points"
)] // Many FFI functions - safety documented at module level
#![allow(
    clippy::needless_range_loop,
    reason = "parser and table code uses index-based loops where positions are part of the checked behavior"
)] // Sometimes clearer than iterators
#![allow(
    clippy::only_used_in_recursion,
    reason = "recursive parser helpers keep method receivers for cohesive state-oriented implementation"
)] // Recursive algorithms in parsers

//! Write a grammar as Rust types, and get a parser that returns those types.
//!
//! Annotate a Rust module with `#[adze::grammar]`. Cargo generates its parser
//! at build time. Then use `grammar::parse` for a typed Rust value. With the
//! default `pure-rust` backend, use `grammar::parse_document` for the source,
//! syntax tree, byte ranges and diagnostics. These functions live in your
//! grammar module. The runtime crate supplies their shared types.
//!
//! # Starting a project
//!
//! The `adze-cli` package creates a project with a grammar and tests. Use a
//! directory where `calc` does not exist yet.
//!
//! ```sh
//! cargo install adze-cli --locked
//! adze init calc
//! cd ./calc
//! cargo run --example parse -- "1 + 2 * 3"
//! ```
//!
//! The result is `Add(Number(1), (), Mul(Number(2), (), Number(3)))`.
//! In your own Rust code, call `calc::grammar::parse("42")` for a number
//! or `calc::grammar::parse_document("42")` to inspect the syntax. See the
//! [crate README](https://crates.io/crates/adze) for the grammar and a complete
//! `examples/inspect.rs` you can run in `calc`.
//!
//! Check the outcome and diagnostics before using a document. A recovered
//! tree can contain errors, and a syntactically complete number can still
//! overflow the requested Rust type.
//!
//! # Locating an error
//!
//! Diagnostic positions count lines and byte columns from one. Convert a
//! byte offset such as the start of an unexpected token with
//! [`errors::SourcePosition`].
//!
//! ```
//! use adze::errors::SourcePosition;
//!
//! let source = "1 +\n  @";
//! let offset = source.find('@').unwrap();
//! let position = SourcePosition::from_byte_offset(source.as_bytes(), offset);
//! assert_eq!((position.line, position.column), (2, 3));
//! ```
//!
//! # Adding a grammar to an existing crate
//!
//! Add `adze` as a dependency and `adze-tool` as a build dependency, and
//! forward your crate's default `pure-rust` feature:
//!
//! ```toml
//! [dependencies]
//! adze = "0.10.0"
//!
//! [build-dependencies]
//! adze-tool = "0.10.0"
//!
//! [features]
//! default = ["pure-rust"]
//! pure-rust = ["adze/pure-rust"]
//! ```
//!
//! In `build.rs`, name the file that holds your grammar. Cargo then generates
//! the files used by `#[adze::grammar]`.
//!
//! ```ignore
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
//!     adze_tool::try_build_parsers(std::path::Path::new("src/lib.rs"))?;
//!     Ok(())
//! }
//! ```
//!
//! # Public entry points and features
//!
//! - The default `pure-rust` profile supports generated typed parsing.
//!   [`Extract`] converts nodes into values and [`Spanned`] adds source spans.
//!   A failed conversion can produce an [`errors::ParseError`].
//! - The native document API is stabilizing. `ts-compat` enables `pure-rust`
//!   and adds a Tree-sitter compatibility view. For document-backed queries,
//!   enable `query` alongside `pure-rust`. The `query` feature alone does
//!   not enable the native backend.
//! - For a Tree-sitter runtime, select one of `tree-sitter-standard` and
//!   `tree-sitter-c2rust` with default features disabled.
//! - `serialization` enables tree projections and forwards the feature to
//!   `adze-glr-core`. The stable serialization contract covers core parse tables.
//!
//! Generated pure-Rust entry points select the engine from the decoded table.
//! The lower-level parser modules expose implementation details. Most callers
//! can use the generated functions without constructing a table or choosing
//! a parser engine.
//!
//! # Friendly ABI names
//!
//! ABI wrapper types keep their Tree-sitter `TS`-prefixed names, and each
//! also has a friendly alias at the same public path (for example
//! [`ffi::Symbol`], [`pure_parser::Language`], and [`ts_format::ActionTag`]).
//! Both names denote the same type; new code may prefer the friendly names.

/// Private implementation details exposed for macro use only.
#[doc(hidden)]
pub mod __private;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
pub mod ambiguity_budget;
/// Concurrency caps for thread pools and parallel operations
#[doc(hidden)]
pub mod concurrency_caps;
/// Formatting helpers for parser diagnostics.
pub(crate) mod diagnostic_format;
/// External scanner interface for custom tokenization.
pub mod external_scanner;
/// FFI bindings for external scanners.
pub mod external_scanner_ffi;
pub mod extract_budget;
/// FFI bindings and types for Tree-sitter compatibility.
pub mod ffi;
/// Field mapping support for parse trees.
#[doc(hidden)]
pub mod field_tree;
/// Lexer abstraction for TokenSource trait
#[doc(hidden)]
pub mod lex;
/// Line and column position tracking utilities.
pub mod linecol;
/// Memory pool for efficient allocation and reuse
#[doc(hidden)]
pub mod pool;
/// Tree-sitter format constants and helpers
pub mod ts_format;

// Compatibility names for the C-shaped symbol type.
pub use ffi::TSSymbol;
/// Type alias for symbol identifiers.
pub type SymbolId = TSSymbol;

// These report which Cargo features were enabled. Generated parsers pick
// their engine from the decoded table, so these are not a way to learn or
// choose the engine. Hidden for 0.10.0, still callable (#871).
/// Parser backend selection, feature profiles, and governance utilities.
#[doc(hidden)]
pub use parser_selection::{
    ParserBackend, ParserFeatureProfile, bdd_progress_report_for_current_profile,
    bdd_status_line_for_current_profile, current_backend_for, parser_feature_profile_for_runtime,
    runtime_governance_snapshot,
};

/// GLR incremental parsing types (requires `pure-rust` feature).
#[cfg(feature = "pure-rust")]
pub use glr_incremental::{Edit, GLRToken, IncrementalGLRParser};

/// The syntax node that [`Extract`] and the [`visitor`] traits receive in
/// the pure-Rust profiles, and a builder for constructing one in tests.
///
/// Import these from the crate root when you implement [`Extract`] by hand.
/// `pure_parser::ParsedNode` and `tree_sitter::Node` name the same type and
/// keep working.
///
/// ```
/// use adze::{Extract, ParsedNode, ParsedNodeBuilder};
///
/// struct Number;
///
/// impl Extract<u32> for Number {
///     type LeafFn = ();
///
///     fn extract(
///         node: Option<&ParsedNode>,
///         source: &[u8],
///         _last_idx: usize,
///         _leaf_fn: Option<&Self::LeafFn>,
///     ) -> u32 {
///         node.and_then(|node| node.utf8_text(source).ok())
///             .and_then(|text| text.parse().ok())
///             .unwrap_or_default()
///     }
/// }
///
/// let node = ParsedNodeBuilder::new(1, Vec::new(), 4, 6).build();
/// assert_eq!(Number::extract(Some(&node), b"1 + 42", 0, None), 42);
/// ```
#[cfg(feature = "pure-rust")]
pub use pure_parser::{ParsedNode, ParsedNodeBuilder};

/// Lexer implementation and token types.
#[doc(hidden)]
pub mod lexer;
/// Registry for managing external scanners.
pub mod scanner_registry;
/// Built-in scanner implementations.
pub mod scanners;
/// Compatibility alias for the `parser_v4` document-tree substrate.
/// It is not the generated engine dispatch: `__private::parse` /
/// `parse_document` select the deterministic LR or streaming GLR
/// engine from the decoded table (#895/#896).
#[cfg(feature = "pure-rust")]
pub mod parser {
    pub use super::parser_v4::*;
}
/// Error recovery strategies for parsing.
#[doc(hidden)]
pub mod error_recovery;
/// Error reporting utilities.
#[doc(hidden)]
pub mod error_reporting;
/// GLR parse forest representation.
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub mod glr_forest;
/// Incremental parsing support for GLR.
#[cfg(feature = "pure-rust")]
pub mod glr_incremental;
/// Lexer specialized for GLR parsing.
#[doc(hidden)]
pub mod glr_lexer;
/// Legacy GLR parser for direct and incremental callers. Generated
/// entry points use the core driver, including for synthetic languages
/// without a generated lexer.
#[doc(hidden)]
pub mod glr_parser;
/// Query support for GLR parse forests.
#[doc(hidden)]
pub mod glr_query;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
#[doc(hidden)]
pub mod glr_streaming_external_scanner;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
#[doc(hidden)]
pub mod glr_streaming_internal_lexer;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
#[doc(hidden)]
pub mod glr_streaming_lex_contract;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
#[doc(hidden)]
pub mod glr_streaming_runtime;
/// Bridge between GLR parser and Tree-sitter trees.
#[doc(hidden)]
pub mod glr_tree_bridge;
/// Validation utilities for GLR parsing.
#[doc(hidden)]
pub mod glr_validation;
/// Bridge for converting between parse representations.
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub mod tree_bridge;
// pub mod glr_visualization; // TODO: Update for new GLRStack structure
/// Decoder for compressed parse tables.
#[cfg(feature = "pure-rust")]
pub mod decoder;
/// Native parse document alpha.
#[cfg(feature = "pure-rust")]
pub mod document;

/// Authoritative native identity for checked generated entrypoints.
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub mod generated_identity;
/// Co-generated Rust language metadata outside the native ABI.
#[doc(hidden)]
pub mod generated_schema;
/// JSON grammar format support.
#[cfg(feature = "pure-rust")]
pub mod grammar_json;
/// Performance optimizations for parsing.
pub mod optimizations;

// Current parser version
/// Arena allocator for parse tree nodes.
#[doc(hidden)]
pub mod arena_allocator;
/// Arena-allocated parse tree node.
pub mod node;
/// Parser backend selection logic.
#[doc(hidden)]
pub mod parser_selection;
/// Version 4 parser: a separate LR engine that generated parsers never run,
/// and the `ParseNode` tree that documents and queries are built from.
/// It refuses tables with conflicts, which `adze_glr_core::Driver` parses.
#[cfg(feature = "pure-rust")]
pub mod parser_v4;
/// Action ranking helpers for the version 4 parser.
#[cfg(feature = "pure-rust")]
mod parser_v4_action_utils;
/// External-scanner setup helpers for the version 4 parser.
#[cfg(feature = "pure-rust")]
mod parser_v4_external_setup;
/// Pure Rust incremental parsing support.
pub mod pure_incremental;
/// Pure Rust parser implementation.
pub mod pure_parser;
/// Query language support for pattern matching.
#[cfg(feature = "pure-rust")]
pub mod query;
/// Stack pooling for efficient parsing.
#[doc(hidden)]
pub mod stack_pool;
/// Tree node data structure for arena allocation.
#[doc(hidden)]
pub mod tree_node_data;
// #[cfg(feature = "serialization")]
/// Tree serialization utilities.
#[cfg(feature = "serialization")]
pub mod serialization;
/// SIMD-accelerated lexer module.
#[doc(hidden)]
#[path = "simd_lexer_v2.rs"]
pub mod simd_lexer;
/// Subtree representation and utilities.
#[doc(hidden)]
pub mod subtree;
/// Tree visitor pattern implementations.
pub mod visitor;

// Tree-sitter compatibility API
#[cfg(feature = "ts-compat")]
pub mod ts_compat;

// Re-export IR and GLR core for ts-compat language construction
/// Tree-sitter compatibility: re-exported GLR core.
#[cfg(feature = "ts-compat")]
pub use adze_glr_core;
/// Tree-sitter compatibility: re-exported IR types.
#[cfg(feature = "ts-compat")]
pub use adze_ir;

#[cfg(all(
    feature = "pure-rust",
    not(feature = "tree-sitter-standard"),
    not(feature = "tree-sitter-c2rust")
))]
mod tree_sitter_compat;
#[cfg(all(
    not(feature = "tree-sitter-standard"),
    not(feature = "tree-sitter-c2rust"),
    not(feature = "pure-rust")
))]
pub mod tree_sitter_compat;

use std::ops::Deref;

pub use adze_macro::*;

#[cfg(all(
    feature = "tree-sitter-standard",
    not(feature = "tree-sitter-c2rust"),
    not(feature = "pure-rust")
))]
pub use tree_sitter_runtime_standard as tree_sitter;

#[cfg(all(feature = "tree-sitter-c2rust", not(feature = "pure-rust")))]
pub use tree_sitter_runtime_c2rust as tree_sitter;

#[cfg(all(
    not(feature = "tree-sitter-standard"),
    not(feature = "tree-sitter-c2rust"),
    not(feature = "pure-rust")
))]
pub use tree_sitter_compat as tree_sitter;

/// Tree-sitter compatibility module for pure-Rust implementation.
#[cfg(feature = "pure-rust")]
pub mod tree_sitter {
    // Re-export pure-Rust types with Tree-sitter compatible names
    pub use crate::pure_incremental::{Edit, Tree};
    pub use crate::pure_parser::Point;
    pub use crate::pure_parser::{ParseResult, ParsedNode as Node};
    pub use crate::pure_parser::{Parser, TSLanguage as Language};

    // Re-export constants
    /// Language ABI version this runtime targets (Tree-sitter compatible).
    pub const LANGUAGE_VERSION: u32 = 15;
    /// Minimum compatible language ABI version.
    pub const MIN_COMPATIBLE_LANGUAGE_VERSION: u32 = 13;
}

/// Deprecated no-op marker retained for source compatibility.
///
/// This module was introduced to seal [`Extract`], but [`Sealed`](sealed::Sealed)
/// carries a blanket `impl<T> Sealed for T {}`, so every type already satisfies
/// it and it never prevented a downstream implementation. [`Extract`] no longer
/// names it as a supertrait.
///
/// It is kept only so existing `T: adze::sealed::Sealed` bounds keep compiling,
/// and is scheduled for removal in a later pre-1.0 release. See
/// `docs/adr/ADZE-ADR-0008-extract-is-an-open-trait.md`.
#[deprecated(
    since = "0.10.0",
    note = "`Extract` is an open trait; this marker never prevented downstream implementations and will be removed"
)]
pub mod sealed {
    /// Blanket-implemented marker that seals nothing.
    ///
    /// Every type implements this trait. It carries no stability guarantee and
    /// exists only so pre-existing bounds naming it keep compiling.
    pub trait Sealed {}

    impl<T> Sealed for T {}
}

/// Defines the logic used to convert a node in a Tree Sitter tree to
/// the corresponding Rust type.
///
/// # This trait is open
///
/// `Extract` is intentionally implementable outside this crate. The
/// `#[adze::grammar]` attribute depends on that: it expands in the caller's
/// crate and emits `Extract` implementations for the caller's own types.
/// Hand-written downstream implementations are supported for the same reason.
///
/// # Trait evolution rule
///
/// Because downstream implementations are supported, every item added to this
/// trait must carry a default — as [`HAS_CONFLICTS`](Extract::HAS_CONFLICTS)
/// and the grammar constants do. Adding a *required* item is a breaking change
/// and may only land in a pre-1.0 breaking release, never in a patch or minor
/// release.
///
/// See `docs/adr/ADZE-ADR-0008-extract-is-an-open-trait.md` for the decision
/// record, and `runtime/tests/extract_open_contract.rs` for the compile-pass
/// proof that a crate outside `adze` can implement this trait.
pub trait Extract<Output> {
    /// Associated function type for leaf node extraction.
    type LeafFn: ?Sized;

    /// Whether a positional field can represent absence with an empty
    /// anonymous child. Only optional fields opt in. Wrappers that preserve
    /// the field (such as `Spanned` and `Box`) forward the inner setting.
    #[cfg(feature = "pure-rust")]
    const OPTIONAL_TUPLE_SLOT: bool = false;

    /// Whether the type itself is named `source_file`. The document then has
    /// no wrapper of that name around it.
    #[cfg(feature = "pure-rust")]
    #[doc(hidden)]
    const IS_SOURCE_FILE: bool = false;

    /// Optional conflict hint, which defaults to `false`.
    ///
    /// A default value says nothing about conflicts in the decoded table.
    /// The generated pure-Rust entry points inspect the table when selecting
    /// an engine. Leave that choice to the generated functions.
    ///
    /// ```
    /// use adze::Extract;
    ///
    /// fn hint<T: Extract<T>>() -> bool {
    ///     T::HAS_CONFLICTS
    /// }
    ///
    /// assert!(!hint::<String>());
    /// ```
    const HAS_CONFLICTS: bool = false;

    /// Grammar name metadata for a generated type. The default is `"unknown"`.
    ///
    /// The macro records the name from `#[adze::grammar("name")]`. If you
    /// register an external scanner, use the language name passed to the
    /// parser. Overriding this constant does not configure the scanner.
    ///
    /// A plain string has no generated grammar name. For a generated root
    /// type, see the `language.rs` example in the crate README.
    ///
    /// ```
    /// use adze::Extract;
    ///
    /// assert_eq!(<String as Extract<String>>::GRAMMAR_NAME, "unknown");
    /// ```
    #[cfg(feature = "pure-rust")]
    const GRAMMAR_NAME: &'static str = "unknown";

    /// Optional metadata supplied by the implementation. Defaults to the
    /// empty JSON object `"{}"`.
    ///
    /// Generated parsers use the tables emitted at build time. Setting this
    /// constant does not load a grammar or select a parsing engine.
    #[cfg(feature = "pure-rust")]
    const GRAMMAR_JSON: &'static str = "{}";

    /// Extracts a Rust value from a Tree-sitter node.
    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Output;

    /// Extracts a Rust value from a pure-Rust parse node.
    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Output;

    /// Fallible extraction: same contract as [`extract`](Self::extract),
    /// but leaf conversion failures surface as a structured
    /// [`ParseError`](crate::errors::ParseError) instead of panicking.
    ///
    /// The default implementation wraps the infallible extraction, so
    /// existing implementations remain source-compatible (ADR-0008 trait
    /// evolution rule). All generated grammars enforce the typed
    /// [depth limit](crate::extract_budget) and report missing nodes.
    /// Leaves with `#[adze::leaf(try_transform = ...)]`
    /// propagate conversion failures with the failing token's byte range.
    #[cfg(not(feature = "pure-rust"))]
    fn try_extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Output, crate::errors::ParseError> {
        Ok(Self::extract(node, source, last_idx, leaf_fn))
    }

    /// Extract a native value. Generated implementations enforce the typed
    /// [depth limit](crate::extract_budget), propagate leaf conversion failures
    /// and report missing required nodes. The default calls `extract` for
    /// compatibility with handwritten implementations.
    #[cfg(feature = "pure-rust")]
    fn try_extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Output, crate::errors::ParseError> {
        Ok(Self::extract(node, source, last_idx, leaf_fn))
    }

    // Generated parents drive children on an explicit stack. The default
    // remains synchronous so downstream implementations need no changes.
    #[doc(hidden)]
    fn __adze_extract<'tree>(
        _stack: &crate::__private::extraction::Stack<'tree>,
        node: Option<crate::__private::extraction::Node<'tree>>,
        source: &'tree [u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> impl core::future::Future<Output = Result<Output, crate::errors::ParseError>> {
        std::future::ready(Self::try_extract(node, source, last_idx, leaf_fn))
    }
}

/// Provides a default extraction path for types that have a natural default.
///
/// Types implementing this trait can produce a value even when the
/// corresponding parse node is absent (e.g., an optional field that was not
/// matched).
pub trait ExtractDefault<Output>: Extract<Output> {
    /// Returns the default value to use when the parse node is absent.
    fn extract_default(last_idx: usize) -> Output;
}

/// Helper struct for specifying custom leaf extraction logic.
///
/// Use `WithLeaf<L>` when a leaf token needs a user-supplied transform
/// function to produce the output type `L`. The transform is provided via
/// the `#[adze::leaf(transform = ...)]` attribute.
pub struct WithLeaf<L> {
    _phantom: std::marker::PhantomData<L>,
}

impl<L> Extract<L> for WithLeaf<L> {
    type LeafFn = dyn Fn(&str) -> L;

    fn try_extract(
        node: Option<crate::__private::extraction::Node<'_>>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<L, crate::errors::ParseError> {
        let (text, start, end) = checked_leaf(node, source, last_idx)?;
        match leaf_fn {
            Some(f) => Ok(f(text)),
            None => Err(conversion_error(
                "no transform function provided for type that requires one".to_string(),
                start,
                end,
            )),
        }
    }

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        _last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> L {
        let text = node
            .and_then(|n| n.utf8_text(source).ok())
            .unwrap_or_default();
        if let Some(f) = leaf_fn {
            f(text)
        } else {
            panic!(
                "Leaf extraction failed: no transform function provided for type that requires one."
            )
        }
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        _last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> L {
        let text = node
            .and_then(|n| pure_node_leaf_text(n, source))
            .unwrap_or_default();

        if let Some(f) = leaf_fn {
            f(text)
        } else {
            panic!(
                "Leaf extraction failed: no transform function provided for type that requires one."
            )
        }
    }
}

/// Maximum byte length of a conversion-failure message retained in a
/// structured diagnostic. Longer conversion errors are truncated on a
/// UTF-8 boundary so diagnostics stay bounded.
const MAX_CONVERSION_MESSAGE_BYTES: usize = 256;

fn bounded_conversion_message(message: String) -> String {
    if message.len() <= MAX_CONVERSION_MESSAGE_BYTES {
        return message;
    }
    let mut end = MAX_CONVERSION_MESSAGE_BYTES - 3;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &message[..end])
}

fn conversion_error(message: String, start: usize, end: usize) -> crate::errors::ParseError {
    crate::errors::ParseError {
        reason: crate::errors::ParseErrorReason::ConversionFailed(bounded_conversion_message(
            message,
        )),
        start,
        end,
        expected: Vec::new(),
    }
}

#[cfg(feature = "pure-rust")]
fn pure_node_leaf_span(node: &crate::pure_parser::ParsedNode) -> (usize, usize) {
    let end = node
        .children
        .iter()
        .filter(|child| child.is_extra)
        .map(|child| child.start_byte)
        .min()
        .unwrap_or(node.end_byte);
    (node.start_byte, end)
}

/// Byte span reported for a [`Spanned`] wrapper on the pure-Rust route
/// (#1062).
///
/// Token nodes absorb trailing extras into their byte range (e.g. the `1` in
/// `"1 2"` spans `0..2` with the space attached inside). Reporting that raw
/// range would let whitespace corrupt token spans even though the converted
/// leaf text is clean, so tokens (nodes without non-extra children) report
/// the trimmed leaf span. Containers keep their full range, matching the
/// tree-sitter route: a node with no non-extra bytes of its own (a container
/// holding only extras) keeps its full range instead of collapsing to empty.
///
/// An absent optional or empty list is recorded at the next token, and so is
/// the empty rest of a list with one element. A container ending in one stops
/// at its last token instead, so the skipped whitespace before that next token
/// is not part of the value.
#[cfg(feature = "pure-rust")]
fn pure_node_span(node: &crate::pure_parser::ParsedNode) -> (usize, usize) {
    if node.children.iter().any(|child| !child.is_extra) {
        let end = end_of_last_token(node).unwrap_or(node.end_byte);
        return (node.start_byte, end);
    }
    let (start, end) = pure_node_leaf_span(node);
    if end == start && node.end_byte > start {
        return (node.start_byte, node.end_byte);
    }
    (start, end.max(start))
}

/// Where the last token ends in a container. `None` means that it has no token
/// at all and therefore no better position than its own.
///
/// The end of the container says nothing about this. A document drops the empty
/// rest of a list from the tree, but the nodes around the list still reach the
/// position where it was recorded.
#[cfg(feature = "pure-rust")]
fn end_of_last_token(node: &crate::pure_parser::ParsedNode) -> Option<usize> {
    let mut current = node;
    while let Some(last) = current
        .children
        .iter()
        .rev()
        .find(|child| !child.is_extra && child.end_byte > child.start_byte)
    {
        current = last;
    }
    (!std::ptr::eq(current, node)).then(|| pure_node_leaf_span(current).1)
}

/// Helper struct for fallible leaf extraction logic.
///
/// Use `WithTryLeaf<L>` when a leaf token needs a user-supplied fallible
/// transform to produce the output type `L`. The transform is provided via
/// the `#[adze::leaf(try_transform = ...)]` attribute and returns
/// `Result<L, E>`; conversion failures become structured
/// [`ConversionFailed`](crate::errors::ParseErrorReason::ConversionFailed)
/// diagnostics carrying the token's byte range instead of panicking.
pub struct WithTryLeaf<L> {
    _phantom: std::marker::PhantomData<L>,
}

impl<L> Extract<L> for WithTryLeaf<L> {
    type LeafFn = dyn Fn(&str) -> Result<L, String>;

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> L {
        Self::try_extract(node, source, last_idx, leaf_fn).unwrap_or_else(|error| {
            panic!(
                "Leaf conversion failed at bytes {}..{}: {}",
                error.start, error.end, error.reason
            )
        })
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> L {
        Self::try_extract(node, source, last_idx, leaf_fn).unwrap_or_else(|error| {
            panic!(
                "Leaf conversion failed at bytes {}..{}: {}",
                error.start, error.end, error.reason
            )
        })
    }

    fn try_extract(
        node: Option<crate::__private::extraction::Node<'_>>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<L, crate::errors::ParseError> {
        let (text, start, end) = checked_leaf(node, source, last_idx)?;
        match leaf_fn {
            Some(f) => f(text).map_err(|message| {
                let message = integer_range_message::<L>(text, &message).unwrap_or(message);
                conversion_error(message, start, end)
            }),
            None => Err(conversion_error(
                "no try_transform function provided for type that requires one".to_string(),
                start,
                end,
            )),
        }
    }
}

/// Name the integer type and its limits when a number is outside them.
///
/// The standard message says only that the number doesn't fit "in target type".
/// The leaf's text must itself overflow the output type, so the new message is
/// true for any converter. One that reads a narrower type first keeps its
/// message for a number that would fit the leaf's own type. A converter that
/// adds its own text always keeps it.
fn integer_range_message<L>(text: &str, message: &str) -> Option<String> {
    fn describe<T>(text: &str, message: &str, min: T, max: T) -> Option<String>
    where
        T: std::str::FromStr<Err = std::num::ParseIntError> + std::fmt::Display,
    {
        use std::num::IntErrorKind::{NegOverflow, PosOverflow};
        let error = text.parse::<T>().err()?;
        let size = match error.kind() {
            PosOverflow => "large",
            NegOverflow => "small",
            _ => return None,
        };
        (error.to_string() == message).then(|| {
            let name = std::any::type_name::<T>();
            format!("number too {size} for `{name}` ({min} to {max})")
        })
    }
    macro_rules! integers {
        ($($name:ident)*) => {
            match std::any::type_name::<L>() {
                $(stringify!($name) => describe(text, message, $name::MIN, $name::MAX),)*
                _ => None,
            }
        };
    }
    integers!(u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize)
}

/// Read the same token bytes for all checked leaf adapters. Absence has
/// historically supplied empty text. A present node must decode successfully.
fn checked_leaf<'a>(
    node: Option<crate::__private::extraction::Node<'_>>,
    source: &'a [u8],
    last_idx: usize,
) -> Result<(&'a str, usize, usize), crate::errors::ParseError> {
    let Some(node) = node else {
        return Ok(("", last_idx, last_idx));
    };
    #[cfg(feature = "pure-rust")]
    {
        let start = node.start_byte;
        let mut end = node.end_byte;
        let invalid = || {
            conversion_error(
                "leaf token or trailing extra is outside its source range".to_string(),
                start,
                node.end_byte,
            )
        };
        if start > end || end > source.len() {
            return Err(invalid());
        }
        // Every removed byte must belong to an ordered, contiguous suffix.
        // A minimum start alone lets a broken extra hide invalid token bytes.
        let mut saw_content = false;
        for child in node.children.iter().rev() {
            if child.is_extra {
                if saw_content
                    || child.end_byte != end
                    || !(start..=end).contains(&child.start_byte)
                {
                    return Err(invalid());
                }
                end = child.start_byte;
            } else {
                if end != node.end_byte && child.end_byte > end {
                    return Err(invalid());
                }
                saw_content = true;
            }
        }
        let text = source
            .get(start..end)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(|| {
                conversion_error(
                    "leaf token text is not valid UTF-8 or is out of source range".to_string(),
                    start,
                    end,
                )
            })?;
        Ok((text, start, end))
    }
    #[cfg(not(feature = "pure-rust"))]
    {
        let start = node.start_byte();
        let end = node.end_byte();
        let bytes = source.get(start..end).ok_or_else(|| {
            conversion_error(
                "leaf token is outside the source range".to_string(),
                start,
                end,
            )
        })?;
        let text = std::str::from_utf8(bytes).map_err(|_| {
            conversion_error("leaf token text is not valid UTF-8".to_string(), start, end)
        })?;
        Ok((text, start, end))
    }
}

#[cfg(feature = "pure-rust")]
fn pure_node_leaf_text<'a>(
    node: &crate::pure_parser::ParsedNode,
    source: &'a [u8],
) -> Option<&'a str> {
    let (start, end) = pure_node_leaf_span(node);
    let text = source.get(start..end)?;
    std::str::from_utf8(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_valid_span() {
        let source = "hello world";
        let span = Spanned {
            value: (),
            span: (0, 5),
        };
        assert_eq!(&source[span], "hello");
    }

    #[test]
    fn index_edge_cases() {
        let source = "hello";

        // Empty span at start
        let span = Spanned {
            value: (),
            span: (0, 0),
        };
        assert_eq!(&source[span], "");

        // Empty span at end
        let span = Spanned {
            value: (),
            span: (5, 5),
        };
        assert_eq!(&source[span], "");

        // Full string
        let span = Spanned {
            value: (),
            span: (0, 5),
        };
        assert_eq!(&source[span], "hello");
    }

    #[test]
    #[should_panic(expected = "Invalid span")]
    fn index_invalid_span_panics() {
        let source = "hello";
        let span = Spanned {
            value: (),
            span: (0, 10),
        };
        let _ = &source[span];
    }

    #[test]
    fn index_mut_valid_span() {
        let mut source = String::from("hello world");
        let span = Spanned {
            value: (),
            span: (6, 11),
        };
        source.as_mut_str()[span].make_ascii_uppercase();
        assert_eq!(source, "hello WORLD");
    }

    #[test]
    #[should_panic(expected = "Invalid span")]
    fn index_mut_invalid_span_panics() {
        let mut source = String::from("hello");
        let span = Spanned {
            value: (),
            span: (6, 7),
        };
        let s = source.as_mut_str();
        let _ = &mut s[span];
    }

    // New comprehensive span validation tests

    #[test]
    fn validate_span_valid() {
        assert!(validate_span((0, 5), 10).is_ok());
        assert!(validate_span((0, 0), 5).is_ok());
        assert!(validate_span((5, 5), 5).is_ok());
        assert!(validate_span((2, 8), 10).is_ok());
    }

    #[test]
    fn validate_span_start_greater_than_end() {
        let result = validate_span((5, 3), 10);
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.reason, SpanErrorReason::StartGreaterThanEnd);
        assert_eq!(error.span, (5, 3));
        assert_eq!(error.source_len, 10);
    }

    #[test]
    fn validate_span_start_out_of_bounds() {
        let result = validate_span((11, 12), 10);
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.reason, SpanErrorReason::StartOutOfBounds);
        assert_eq!(error.span, (11, 12));
        assert_eq!(error.source_len, 10);
    }

    #[test]
    fn validate_span_end_out_of_bounds() {
        let result = validate_span((5, 11), 10);
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.reason, SpanErrorReason::EndOutOfBounds);
        assert_eq!(error.span, (5, 11));
        assert_eq!(error.source_len, 10);
    }

    #[test]
    fn span_error_display() {
        let error = SpanError {
            span: (5, 3),
            source_len: 10,
            reason: SpanErrorReason::StartGreaterThanEnd,
        };
        assert_eq!(error.to_string(), "Invalid span 5..3: start (5) > end (3)");

        let error = SpanError {
            span: (11, 12),
            source_len: 10,
            reason: SpanErrorReason::StartOutOfBounds,
        };
        assert_eq!(
            error.to_string(),
            "Invalid span 11..12: start (11) > source length (10)"
        );

        let error = SpanError {
            span: (5, 11),
            source_len: 10,
            reason: SpanErrorReason::EndOutOfBounds,
        };
        assert_eq!(
            error.to_string(),
            "Invalid span 5..11: end (11) > source length (10)"
        );
    }

    #[test]
    #[should_panic(expected = "Invalid span: Invalid span 12..15: start (12) > source length (5)")]
    fn index_start_out_of_bounds_detailed_error() {
        let source = "hello";
        let span = Spanned {
            value: (),
            span: (12, 15),
        };
        let _ = &source[span];
    }

    #[test]
    #[should_panic(expected = "Invalid span: Invalid span 2..10: end (10) > source length (5)")]
    fn index_end_out_of_bounds_detailed_error() {
        let source = "hello";
        let span = Spanned {
            value: (),
            span: (2, 10),
        };
        let _ = &source[span];
    }

    #[test]
    #[should_panic(expected = "Invalid span: Invalid span 5..3: start (5) > end (3)")]
    fn index_start_greater_than_end_detailed_error() {
        let source = "hello world";
        let span = Spanned {
            value: (),
            span: (5, 3),
        };
        let _ = &source[span];
    }

    #[test]
    #[should_panic(expected = "Invalid span: Invalid span 7..9: start (7) > source length (5)")]
    fn index_mut_start_out_of_bounds_detailed_error() {
        let mut source = String::from("hello");
        let span = Spanned {
            value: (),
            span: (7, 9),
        };
        let s = source.as_mut_str();
        let _ = &mut s[span];
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn collect_parsing_errors_pure_rust_unexpected_token_preserves_span() {
        let source = b"abc";
        let node = crate::pure_parser::ParsedNode {
            symbol: 1,
            children: vec![],
            start_byte: 1,
            end_byte: 2,
            start_point: crate::pure_parser::Point { row: 0, column: 1 },
            end_point: crate::pure_parser::Point { row: 0, column: 2 },
            is_extra: false,
            is_error: true,
            is_missing: false,
            is_named: false,
            field_id: None,
            display_alias: None,
            language: None,
            reuse: None,
        };

        let mut errors = vec![];
        crate::errors::collect_parsing_errors(&node, source, &mut errors);

        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].start, 1);
        assert_eq!(errors[0].end, 2);
        assert!(matches!(
            errors[0].reason,
            crate::errors::ParseErrorReason::UnexpectedToken(_)
        ));
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn collect_parsing_errors_pure_rust_missing_token_uses_kind() {
        let node = crate::pure_parser::ParsedNode {
            symbol: 999,
            children: vec![],
            start_byte: 3,
            end_byte: 3,
            start_point: crate::pure_parser::Point { row: 0, column: 3 },
            end_point: crate::pure_parser::Point { row: 0, column: 3 },
            is_extra: false,
            is_error: false,
            is_missing: true,
            is_named: false,
            field_id: None,
            display_alias: None,
            language: None,
            reuse: None,
        };

        let mut errors = vec![];
        crate::errors::collect_parsing_errors(&node, b"", &mut errors);

        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].start, 3);
        assert_eq!(errors[0].end, 3);
        assert!(matches!(
            &errors[0].reason,
            crate::errors::ParseErrorReason::MissingToken(kind) if kind == "unknown"
        ));
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn with_try_leaf_invalid_present_node_text_fails_without_calling_converter() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use crate::errors::ParseErrorReason;

        // 0xFF is never valid UTF-8, so a present node spanning these
        // bytes has no decodable leaf text.
        let source = [0xFF, 0xFF];
        let node = crate::pure_parser::ParsedNode {
            symbol: 1,
            children: vec![],
            start_byte: 0,
            end_byte: 2,
            start_point: crate::pure_parser::Point { row: 0, column: 0 },
            end_point: crate::pure_parser::Point { row: 0, column: 2 },
            is_extra: false,
            is_error: false,
            is_missing: false,
            is_named: true,
            field_id: None,
            display_alias: None,
            language: None,
            reuse: None,
        };

        // 'static counter: WithTryLeaf::LeafFn is `dyn Fn...` ('static).
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        CALLS.store(0, Ordering::SeqCst);
        // Empty-accepting converter: returns success even for "". The old
        // `.unwrap_or_default()` path masked undecodable bytes as "" and
        // let this converter report success.
        let leaf_fn = |_: &str| -> Result<String, String> {
            CALLS.fetch_add(1, Ordering::SeqCst);
            Ok(String::new())
        };

        let error = <WithTryLeaf<String> as Extract<String>>::try_extract(
            Some(&node),
            &source,
            0,
            Some(&leaf_fn),
        )
        .expect_err("invalid present-node text must be a structured failure");
        assert_eq!(error.byte_span(), 0..2);
        assert!(
            matches!(error.reason, ParseErrorReason::ConversionFailed(_)),
            "invalid leaf text must be ConversionFailed, got: {:?}",
            error.reason
        );
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            0,
            "converter must not be invoked for undecodable leaf text"
        );
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn with_try_leaf_absent_node_still_reaches_converter() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // None (absent/epsilon) keeps its legitimate empty-text semantics:
        // the converter is still invoked with "".
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        CALLS.store(0, Ordering::SeqCst);
        let leaf_fn = |text: &str| -> Result<String, String> {
            CALLS.fetch_add(1, Ordering::SeqCst);
            Ok(text.to_string())
        };

        let value =
            <WithTryLeaf<String> as Extract<String>>::try_extract(None, b"", 7, Some(&leaf_fn))
                .expect("absent node must still reach the converter");
        assert_eq!(value, "");
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    }
}

impl Extract<()> for () {
    type LeafFn = ();

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        _node: Option<crate::tree_sitter::Node>,
        _source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) {
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        _node: Option<&crate::pure_parser::ParsedNode>,
        _source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) {
    }

    #[cfg(not(feature = "pure-rust"))]
    fn try_extract(
        _node: Option<crate::tree_sitter::Node>,
        _source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<(), crate::errors::ParseError> {
        Ok(())
    }

    #[cfg(feature = "pure-rust")]
    fn try_extract(
        _node: Option<&crate::pure_parser::ParsedNode>,
        _source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<(), crate::errors::ParseError> {
        Ok(())
    }
}

impl<T: Extract<U>, U> Extract<Option<U>> for Option<T> {
    type LeafFn = T::LeafFn;

    #[cfg(feature = "pure-rust")]
    const OPTIONAL_TUPLE_SLOT: bool = true;

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Option<U> {
        node.map(|n| T::extract(Some(n), source, last_idx, leaf_fn))
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Option<U> {
        node.map(|n| T::extract(Some(n), source, last_idx, leaf_fn))
    }

    #[cfg(not(feature = "pure-rust"))]
    fn try_extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Option<U>, crate::errors::ParseError> {
        node.map(|n| T::try_extract(Some(n), source, last_idx, leaf_fn))
            .transpose()
    }

    #[cfg(feature = "pure-rust")]
    fn try_extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Option<U>, crate::errors::ParseError> {
        node.map(|n| T::try_extract(Some(n), source, last_idx, leaf_fn))
            .transpose()
    }

    #[doc(hidden)]
    async fn __adze_extract<'tree>(
        stack: &crate::__private::extraction::Stack<'tree>,
        node: Option<crate::__private::extraction::Node<'tree>>,
        source: &'tree [u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Option<U>, crate::errors::ParseError> {
        let Some(node) = node else { return Ok(None) };
        T::__adze_extract(stack, Some(node), source, last_idx, leaf_fn)
            .await
            .map(Some)
    }
}

impl<T: Extract<U>, U> Extract<Box<U>> for Box<T> {
    type LeafFn = T::LeafFn;

    #[cfg(feature = "pure-rust")]
    const OPTIONAL_TUPLE_SLOT: bool = T::OPTIONAL_TUPLE_SLOT;

    #[cfg(feature = "pure-rust")]
    const IS_SOURCE_FILE: bool = T::IS_SOURCE_FILE;

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Box<U> {
        Box::new(T::extract(node, source, last_idx, leaf_fn))
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Box<U> {
        Box::new(T::extract(node, source, last_idx, leaf_fn))
    }

    #[cfg(not(feature = "pure-rust"))]
    fn try_extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Box<U>, crate::errors::ParseError> {
        Ok(Box::new(T::try_extract(node, source, last_idx, leaf_fn)?))
    }

    #[cfg(feature = "pure-rust")]
    fn try_extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Box<U>, crate::errors::ParseError> {
        Ok(Box::new(T::try_extract(node, source, last_idx, leaf_fn)?))
    }

    #[doc(hidden)]
    async fn __adze_extract<'tree>(
        stack: &crate::__private::extraction::Stack<'tree>,
        node: Option<crate::__private::extraction::Node<'tree>>,
        source: &'tree [u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Box<U>, crate::errors::ParseError> {
        T::__adze_extract(stack, node, source, last_idx, leaf_fn)
            .await
            .map(Box::new)
    }
}

/// Selection of a direct child of a repeat-contents node during pure-Rust
/// [`Vec`] flattening (#1062).
#[cfg(feature = "pure-rust")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum RepeatChild {
    /// A repeat element: extract it.
    Element,
    /// An extra, empty sentinel, or other non-element: skip it.
    Skip,
    /// An anonymous container (delimited `_repeat_aux_*` tail): descend into
    /// it with strict selection.
    Descend,
}

/// Classify a direct child of a repeat-contents node (#1062).
///
/// The tree-sitter route keeps `field_name().is_some() || n.is_named()`. The
/// pure tables tag the first element slot but leave later repeat slots and
/// delimited tail containers untagged, so selection is positional on top of
/// the field filter. Extras are never elements (whitespace tokens are named,
/// so the extra check comes first). Anonymous tokens in element position are
/// elements; anonymous containers holding non-extra children (delimited tails)
/// descend with strict selection so delimiters never reach the element
/// transform, while element tokens that merely carry trailing extras extract
/// whole (leaf text already trims extras).
#[cfg(feature = "pure-rust")]
fn repeat_child_select(node: &crate::pure_parser::ParsedNode) -> RepeatChild {
    if node.is_extra {
        return RepeatChild::Skip;
    }
    if node.field_id.is_some() || node.is_named {
        return RepeatChild::Element;
    }
    if node.start_byte == node.end_byte {
        return RepeatChild::Skip;
    }
    if node.children.iter().any(|child| !child.is_extra) {
        return RepeatChild::Descend;
    }
    RepeatChild::Element
}

/// The generated rule `X_vec_contents` labels each of its elements
/// `X_vec_element`. Both names must agree: a separator can bring a field of its
/// own, and an independent grammar can label its elements in any way. A label
/// has no `r#`, but the rule of a raw Rust name keeps it.
fn is_generated_element(list: &str, field: Option<&str>) -> bool {
    let Some(list) = list.strip_suffix("_vec_contents") else {
        return false;
    };
    field
        .and_then(|name| name.strip_suffix("_vec_element"))
        .is_some_and(|mut label| {
            list.split("r#").all(|part| {
                let rest = label.strip_prefix(part);
                label = rest.unwrap_or(label);
                rest.is_some()
            }) && label.is_empty()
        })
}

/// Selection inside a generated list. A separator can be a named node, and a
/// hidden wrapper around it can leave its own field on that node. Neither
/// makes it an element.
#[cfg(feature = "pure-rust")]
fn generated_child_select(node: &crate::pure_parser::ParsedNode, element: u16) -> RepeatChild {
    if node.is_extra {
        RepeatChild::Skip
    } else if node.field_id == Some(element) {
        RepeatChild::Element
    } else if !node.is_named && node.children.iter().any(|child| !child.is_extra) {
        RepeatChild::Descend
    } else {
        RepeatChild::Skip
    }
}

#[cfg(feature = "pure-rust")]
fn generated_element(node: &crate::pure_parser::ParsedNode) -> Option<u16> {
    node.children
        .iter()
        .find(|child| !child.is_extra && is_generated_element(node.kind(), child.field_name()))
        .and_then(|child| child.field_id)
}

/// Strict selection inside a delimited tail container (#1062): only fielded
/// or named non-extra children are elements; delimiters, extras and empty
/// sentinels are skipped; nested tails descend further.
#[cfg(feature = "pure-rust")]
fn repeat_tail_child_select(node: &crate::pure_parser::ParsedNode) -> RepeatChild {
    if node.is_extra {
        return RepeatChild::Skip;
    }
    if node.field_id.is_some() || node.is_named {
        return RepeatChild::Element;
    }
    if node.start_byte == node.end_byte {
        return RepeatChild::Skip;
    }
    if node.children.iter().any(|child| !child.is_extra) {
        return RepeatChild::Descend;
    }
    RepeatChild::Skip
}

/// A lowered BLANK has no source bytes, children or named payload.
/// An empty recovery node still carries information and is never a BLANK.
#[cfg(feature = "pure-rust")]
fn is_blank_occurrence(node: &crate::pure_parser::ParsedNode) -> bool {
    !node.is_named
        && node.start_byte == node.end_byte
        && node.children.is_empty()
        && !node.is_extra
        && !node.is_error
        && !node.is_missing
}

/// Preserve the fielded empty occurrence emitted for an absent optional
/// repeated element. Named empty values remain present, while unfielded
/// empty-repeat sentinels are excluded by the child selectors above.
#[cfg(feature = "pure-rust")]
fn repeat_element_input(
    node: &crate::pure_parser::ParsedNode,
    last_idx: usize,
) -> (Option<&crate::pure_parser::ParsedNode>, usize) {
    if node.field_id.is_some() && is_blank_occurrence(node) {
        return (None, node.start_byte);
    }
    // The ambiguous parser keeps the anonymous choice around an optional
    // element that is present. The plain parser returns what is inside it.
    let mut element = node;
    while !element.is_named {
        let mut semantic = element.children.iter().filter(|child| !child.is_extra);
        let (Some(only), None) = (semantic.next(), semantic.next()) else {
            break;
        };
        element = only;
    }
    (Some(element), last_idx)
}

/// Iterate in source order without recursing down the REPEAT1 spine or
/// delimited tails. Both shapes can be arbitrarily deep for a flat list.
/// Only pending siblings need storage, and a failed transform stops the walk.
#[cfg(feature = "pure-rust")]
fn repeat_inputs(
    node: Option<&crate::pure_parser::ParsedNode>,
    last_idx: usize,
) -> impl Iterator<Item = (Option<&crate::pure_parser::ParsedNode>, usize)> {
    use crate::pure_parser::ParsedNode;

    enum Work<'a> {
        Contents(&'a ParsedNode, usize),
        Siblings(&'a [ParsedNode], usize, Selection),
    }
    #[derive(Clone, Copy)]
    enum Selection {
        Top,
        Tail,
        /// Holds the field of the list's elements.
        Generated(u16),
    }

    let mut pending = Vec::new();
    if let Some(node) = node {
        pending.push(Work::Contents(node, last_idx));
    }

    std::iter::from_fn(move || {
        while let Some(work) = pending.pop() {
            match work {
                Work::Contents(node, at) => {
                    // REPEAT1 -> REPEAT1 element. Extras can occur between
                    // either semantic child and its container boundary.
                    let mut semantic = node.children.iter().filter(|n| !n.is_extra);
                    match (semantic.next(), semantic.next(), semantic.next()) {
                        (Some(first), Some(second), None) if first.symbol == node.symbol => {
                            pending.push(Work::Siblings(
                                std::slice::from_ref(second),
                                first.end_byte,
                                Selection::Top,
                            ));
                            pending.push(Work::Contents(first, at));
                        }
                        // The ambiguous parser keeps the anonymous choice
                        // around a list that can be empty.
                        (Some(list), None, None)
                            if !node.is_named
                                && list.field_id.is_none()
                                && generated_element(list).is_some() =>
                        {
                            pending.push(Work::Contents(list, at));
                        }
                        _ => {
                            let selection = generated_element(node)
                                .map_or(Selection::Top, Selection::Generated);
                            pending.push(Work::Siblings(&node.children, at, selection));
                        }
                    }
                }
                Work::Siblings(children, at, selection) => {
                    let Some((child, rest)) = children.split_first() else {
                        continue;
                    };
                    let action = match selection {
                        Selection::Top => repeat_child_select(child),
                        Selection::Tail => repeat_tail_child_select(child),
                        Selection::Generated(element) => generated_child_select(child, element),
                    };
                    if !rest.is_empty() {
                        // A skipped delimiter or extra never changes the
                        // location supplied to an absent tail element.
                        let next = if child.is_extra
                            || (!matches!(selection, Selection::Top) && action == RepeatChild::Skip)
                        {
                            at
                        } else {
                            child.end_byte
                        };
                        pending.push(Work::Siblings(rest, next, selection));
                    }
                    match action {
                        RepeatChild::Element => return Some(repeat_element_input(child, at)),
                        RepeatChild::Descend => {
                            let inside = match selection {
                                Selection::Top | Selection::Tail => Selection::Tail,
                                generated => generated,
                            };
                            pending.push(Work::Siblings(&child.children, at, inside));
                        }
                        RepeatChild::Skip => {}
                    }
                }
            }
        }
        None
    })
}

#[cfg(not(feature = "pure-rust"))]
fn repeat_inputs(
    node: Option<crate::tree_sitter::Node<'_>>,
    mut last_idx: usize,
) -> impl Iterator<Item = (Option<crate::tree_sitter::Node<'_>>, usize)> {
    let mut cursor = node.map(|n| n.walk());
    let mut more = cursor.as_mut().is_some_and(|c| c.goto_first_child());
    let mut generated = false;
    std::iter::from_fn(move || {
        let c = cursor.as_mut()?;
        while more {
            let child = c.node();
            // A generated list starts with an element. From there on, a named
            // node without the element field is a separator.
            let field = c.field_name();
            let element = node.is_some_and(|list| is_generated_element(list.kind(), field));
            generated |= element;
            let keep = !child.is_extra()
                && (element || (!generated && (field.is_some() || child.is_named())));
            let at = last_idx;
            last_idx = child.end_byte();
            more = c.goto_next_sibling();
            if keep {
                return Some((Some(child), at));
            }
        }
        None
    })
}

impl<T: Extract<U>, U> Extract<Vec<U>> for Vec<T> {
    type LeafFn = T::LeafFn;

    fn extract(
        node: Option<crate::__private::extraction::Node<'_>>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Vec<U> {
        repeat_inputs(node, last_idx)
            .map(|(input, at)| T::extract(input, source, at, leaf_fn))
            .collect()
    }

    fn try_extract(
        node: Option<crate::__private::extraction::Node<'_>>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Vec<U>, crate::errors::ParseError> {
        repeat_inputs(node, last_idx)
            .map(|(input, at)| T::try_extract(input, source, at, leaf_fn))
            .collect()
    }

    #[doc(hidden)]
    async fn __adze_extract<'tree>(
        stack: &crate::__private::extraction::Stack<'tree>,
        node: Option<crate::__private::extraction::Node<'tree>>,
        source: &'tree [u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Vec<U>, crate::errors::ParseError> {
        let mut values = Vec::new();
        for (input, at) in repeat_inputs(node, last_idx) {
            values.push(T::__adze_extract(stack, input, source, at, leaf_fn).await?);
        }
        Ok(values)
    }
}

/// A wrapper that pairs a parsed value with its byte-offset span in the source.
///
/// `Spanned<T>` implements [`Deref<Target = T>`](std::ops::Deref) so the
/// inner value can be accessed transparently. The span can also be used to
/// index into the original source string.
///
/// # Examples
///
/// ```
/// use adze::Spanned;
///
/// let spanned = Spanned { value: 42, span: (0, 2) };
/// // Deref to the inner value:
/// assert_eq!(*spanned, 42);
/// // Use the span to slice source text:
/// let source = "42 + 1";
/// assert_eq!(&source[spanned], "42");
/// ```
///
/// Two spanned values are equal when both the value and the span are equal,
/// so a grammar type with a `Spanned` field can derive `PartialEq`, `Eq` and
/// `Hash`. Compare `.value` to ignore the position.
///
/// ```
/// use adze::Spanned;
///
/// let first = Spanned { value: "x", span: (0, 1) };
/// let later = Spanned { value: "x", span: (4, 5) };
/// assert_ne!(first, later);
/// assert_eq!(first.value, later.value);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Spanned<T> {
    /// The underlying parsed value.
    pub value: T,
    /// Byte-offset span `(start, end)` where `start` is inclusive and `end` is
    /// exclusive.
    pub span: (usize, usize),
}

impl<T> Deref for Spanned<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Extract<U>, U> Extract<Spanned<U>> for Spanned<T> {
    type LeafFn = T::LeafFn;

    #[cfg(feature = "pure-rust")]
    const OPTIONAL_TUPLE_SLOT: bool = T::OPTIONAL_TUPLE_SLOT;

    #[cfg(feature = "pure-rust")]
    const IS_SOURCE_FILE: bool = T::IS_SOURCE_FILE;

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Spanned<U> {
        Spanned {
            value: T::extract(node, source, last_idx, leaf_fn),
            span: node
                .map(|n| (n.start_byte(), n.end_byte()))
                .unwrap_or((last_idx, last_idx)),
        }
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Spanned<U> {
        Spanned {
            value: T::extract(node, source, last_idx, leaf_fn),
            span: node.map(pure_node_span).unwrap_or((last_idx, last_idx)),
        }
    }

    #[cfg(not(feature = "pure-rust"))]
    fn try_extract(
        node: Option<crate::tree_sitter::Node>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Spanned<U>, crate::errors::ParseError> {
        Ok(Spanned {
            value: T::try_extract(node, source, last_idx, leaf_fn)?,
            span: node
                .map(|n| (n.start_byte(), n.end_byte()))
                .unwrap_or((last_idx, last_idx)),
        })
    }

    #[cfg(feature = "pure-rust")]
    fn try_extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Spanned<U>, crate::errors::ParseError> {
        Ok(Spanned {
            value: T::try_extract(node, source, last_idx, leaf_fn)?,
            span: node.map(pure_node_span).unwrap_or((last_idx, last_idx)),
        })
    }

    #[doc(hidden)]
    async fn __adze_extract<'tree>(
        stack: &crate::__private::extraction::Stack<'tree>,
        node: Option<crate::__private::extraction::Node<'tree>>,
        source: &'tree [u8],
        last_idx: usize,
        leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<Spanned<U>, crate::errors::ParseError> {
        #[cfg(feature = "pure-rust")]
        let span = node.map(pure_node_span);
        #[cfg(not(feature = "pure-rust"))]
        let span = node.map(|n| (n.start_byte(), n.end_byte()));
        Ok(Spanned {
            value: T::__adze_extract(stack, node, source, last_idx, leaf_fn).await?,
            span: span.unwrap_or((last_idx, last_idx)),
        })
    }
}

/// Error type for invalid span operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanError {
    /// The invalid span that was used.
    pub span: (usize, usize),
    /// The length of the source being indexed.
    pub source_len: usize,
    /// Detailed description of what went wrong.
    pub reason: SpanErrorReason,
}

/// Specific reasons for span validation failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpanErrorReason {
    /// Start position is greater than end position.
    StartGreaterThanEnd,
    /// Start position exceeds source length.
    StartOutOfBounds,
    /// End position exceeds source length.
    EndOutOfBounds,
}

impl std::fmt::Display for SpanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (start, end) = self.span;
        match self.reason {
            SpanErrorReason::StartGreaterThanEnd => {
                write!(
                    f,
                    "Invalid span {start}..{end}: start ({start}) > end ({end})"
                )
            }
            SpanErrorReason::StartOutOfBounds => {
                write!(
                    f,
                    "Invalid span {start}..{end}: start ({start}) > source length ({})",
                    self.source_len
                )
            }
            SpanErrorReason::EndOutOfBounds => {
                write!(
                    f,
                    "Invalid span {start}..{end}: end ({end}) > source length ({})",
                    self.source_len
                )
            }
        }
    }
}

impl std::error::Error for SpanError {}

/// Validates a span against a source of given length.
///
/// Performs comprehensive bounds checking before any memory access.
/// Returns `Ok(())` if the span is valid, or `Err(SpanError)` with detailed
/// error information if the span is invalid.
fn validate_span(span: (usize, usize), source_len: usize) -> Result<(), SpanError> {
    let (start, end) = span;

    // Check if start > end
    if start > end {
        return Err(SpanError {
            span,
            source_len,
            reason: SpanErrorReason::StartGreaterThanEnd,
        });
    }

    // Check if start > source_len
    if start > source_len {
        return Err(SpanError {
            span,
            source_len,
            reason: SpanErrorReason::StartOutOfBounds,
        });
    }

    // Check if end > source_len
    if end > source_len {
        return Err(SpanError {
            span,
            source_len,
            reason: SpanErrorReason::EndOutOfBounds,
        });
    }

    Ok(())
}

impl<T> std::ops::Index<Spanned<T>> for str {
    type Output = str;

    fn index(&self, span: Spanned<T>) -> &Self::Output {
        let (start, end) = span.span;
        let source_len = self.len();

        // Proactive span validation before any memory access
        if let Err(error) = validate_span(span.span, source_len) {
            panic!("Invalid span: {}", error);
        }

        // Safe to access since we've validated the span
        // Using direct indexing here is safe because we've already validated bounds
        &self[start..end]
    }
}

impl<T> std::ops::IndexMut<Spanned<T>> for str {
    fn index_mut(&mut self, span: Spanned<T>) -> &mut Self::Output {
        let (start, end) = span.span;
        let source_len = self.len();

        // Proactive span validation before any memory access
        if let Err(error) = validate_span(span.span, source_len) {
            panic!("Invalid span: {}", error);
        }

        // Safe to access since we've validated the span
        // Using direct indexing here is safe because we've already validated bounds
        &mut self[start..end]
    }
}

impl Extract<String> for String {
    type LeafFn = ();

    fn try_extract(
        node: Option<crate::__private::extraction::Node<'_>>,
        source: &[u8],
        last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> Result<String, crate::errors::ParseError> {
        checked_leaf(node, source, last_idx).map(|(text, _, _)| text.to_owned())
    }

    #[cfg(not(feature = "pure-rust"))]
    fn extract(
        node: Option<tree_sitter::Node>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> String {
        node.and_then(|n| n.utf8_text(source).ok())
            .unwrap_or_default()
            .to_string()
    }

    #[cfg(feature = "pure-rust")]
    fn extract(
        node: Option<&crate::pure_parser::ParsedNode>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> String {
        node.and_then(|n| pure_node_leaf_text(n, source))
            .unwrap_or_default()
            .to_string()
    }
}

macro_rules! impl_extract_for_primitive {
    ($t:ty) => {
        impl Extract<$t> for $t {
            type LeafFn = ();

            // Preserve the legacy infallible adapter below. Generated typed
            // paths use try_extract, including through the default stack
            // hook. Give built-in FromStr the same checked token range and
            // diagnostic boundary as an explicit try_transform.
            fn try_extract(
                node: Option<crate::__private::extraction::Node<'_>>,
                source: &[u8],
                last_idx: usize,
                _leaf_fn: Option<&Self::LeafFn>,
            ) -> Result<$t, crate::errors::ParseError> {
                WithTryLeaf::<$t>::try_extract(
                    node,
                    source,
                    last_idx,
                    Some(&|text| {
                        text.parse::<$t>()
                            .map_err(|err| format!("expected {}: {err}", stringify!($t)))
                    }),
                )
            }

            #[cfg(not(feature = "pure-rust"))]
            fn extract(
                node: Option<crate::tree_sitter::Node>,
                source: &[u8],
                _last_idx: usize,
                _leaf_fn: Option<&Self::LeafFn>,
            ) -> $t {
                node.and_then(|n| n.utf8_text(source).ok())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default()
            }

            #[cfg(feature = "pure-rust")]
            fn extract(
                node: Option<&crate::pure_parser::ParsedNode>,
                source: &[u8],
                _last_idx: usize,
                _leaf_fn: Option<&Self::LeafFn>,
            ) -> $t {
                node.and_then(|n| pure_node_leaf_text(n, source))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default()
            }
        }
    };
}

impl_extract_for_primitive!(i8);
impl_extract_for_primitive!(i16);
impl_extract_for_primitive!(i32);
impl_extract_for_primitive!(i64);
impl_extract_for_primitive!(i128);
impl_extract_for_primitive!(isize);
impl_extract_for_primitive!(u8);
impl_extract_for_primitive!(u16);
impl_extract_for_primitive!(u32);
impl_extract_for_primitive!(u64);
impl_extract_for_primitive!(u128);
impl_extract_for_primitive!(usize);
impl_extract_for_primitive!(f32);
impl_extract_for_primitive!(f64);
impl_extract_for_primitive!(bool);

/// Error types returned when parsing fails.
///
/// The primary type is [`ParseError`](errors::ParseError), which contains a
/// [`ParseErrorReason`](errors::ParseErrorReason) describing what went wrong
/// together with the byte-offset range of the error in the source.
pub mod errors {
    // Note: All tree_sitter types are accessed via crate::tree_sitter::
    // The crate-level re-exports handle the feature-gated backend selection.

    /// Payload of [`ParseErrorReason::InvalidLanguageIdentity`].
    #[cfg(feature = "pure-rust")]
    pub use crate::generated_identity::NativeIdentityError;

    /// The deterministic LR parser exhausted its credit without admitted progress.
    ///
    /// One unit is an LR loop body. Credit resets only when the maximum consumed
    /// input position advances or the semantic stack reaches a new minimum depth
    /// at that same input frontier. The payload does not claim an infinite loop was
    /// proved: a sufficiently long same-depth unary reduction chain may also be
    /// refused. The containing error carries a zero-width source checkpoint.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ParserWorkLimit {
        /// Maximum loop bodies admitted between the declared progress events.
        pub limit: usize,
        /// Bodies completed since progress; excludes the next, refused body.
        pub completed_iterations: usize,
    }

    #[derive(Debug)]
    /// An explanation for an error that occurred during parsing.
    #[non_exhaustive]
    pub enum ParseErrorReason {
        /// Parsing stopped at a work limit rather than an unexpected input token.
        ParserWorkLimit(ParserWorkLimit),
        /// A generated LR callback reported success with an invalid terminal
        /// or byte range. The zero-width checkpoint marks the invocation.
        #[cfg(feature = "pure-rust")]
        InvalidLexerResult(&'static str),
        /// Streaming GLR refused to retain more ambiguity. The span is a
        /// zero-width byte checkpoint. The input may be valid.
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        GlrStackLimit {
            /// The driver bound that was reached, either
            /// `Driver::MAX_ACTIVE_STACKS` or `Driver::MAX_SHARED_LINKS`.
            /// The second one grows with input over 1,024 tokens, and
            /// [`with_ambiguity_limit`](crate::ambiguity_budget::with_ambiguity_limit)
            /// can set a lower one.
            limit: usize,
        },
        /// The conflicted language has a lexer but no compatible streaming
        /// configuration. No parser was started and no input was consumed.
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        UnsupportedConflictedTable,
        /// The streaming lexer, driver or forest could not produce a
        /// trustworthy syntax result. The zero-width span marks the last
        /// input checkpoint. The source itself may be valid.
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        GlrRuntimeFailure(String),
        /// Constructing the next generated value would exceed the typed
        /// [depth limit](crate::extract_budget). The syntax may still be valid.
        RecursionLimit {
            /// First refused depth below the root.
            depth: usize,
            /// Maximum depth admitted, inclusive.
            limit: usize,
        },
        /// Generated native language identity failed before parsing.
        #[cfg(feature = "pure-rust")]
        InvalidLanguageIdentity(crate::generated_identity::NativeIdentityError),
        /// The parser did not expect to see some token.
        UnexpectedToken(String),
        /// The parser reached the end of input while expecting more tokens.
        /// Expected token names, when available, are in
        /// [`ParseError::expected`].
        UnexpectedEof,
        /// Tree Sitter failed to parse a specific intermediate node.
        /// The underlying failures are in the vector.
        FailedNode(Vec<ParseError>),
        /// The parser expected a specific token, but it was not found.
        MissingToken(String),
        /// A leaf value matched its token pattern but failed the
        /// user-supplied fallible conversion (`try_transform`). The
        /// message is the conversion error's `Display` text, bounded in
        /// length by the runtime.
        ConversionFailed(String),
    }

    #[derive(Debug)]
    /// An error that occurred during parsing.
    pub struct ParseError {
        /// The reason for the parse error.
        pub reason: ParseErrorReason,
        /// Inclusive start of the error.
        pub start: usize,
        /// Exclusive end of the error.
        pub end: usize,
        /// Structured list of expected token names at the error position.
        ///
        /// This is populated by the pure-rust parsing path and contains
        /// human-readable token names (not opaque symbol IDs). The list
        /// is sorted and deduplicated. It may be empty when expected-token
        /// information is not available (e.g. tree-sitter backend errors).
        pub expected: Vec<String>,
    }

    /// One-indexed source position for a parse diagnostic.
    ///
    /// Columns count bytes. Only LF starts a new line, matching document
    /// points. A lone CR occupies one byte on the current line.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SourcePosition {
        /// Byte offset in the original source.
        pub byte: usize,
        /// One-indexed line number.
        pub line: usize,
        /// One-indexed byte column within the line.
        pub column: usize,
    }

    impl SourcePosition {
        /// Compute a source position from a byte offset.
        #[must_use]
        pub fn from_byte_offset(source: &[u8], byte: usize) -> Self {
            let byte = byte.min(source.len());
            let (row, column) = crate::linecol::document_point_at(source, byte);
            Self {
                byte,
                line: row + 1,
                column: column + 1,
            }
        }
    }

    impl std::fmt::Display for SourcePosition {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{}:{}", self.line, self.column)
        }
    }

    /// One-indexed source range for a parse diagnostic.
    ///
    /// The end position is exclusive, matching [`ParseError::end`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SourceSpan {
        /// Inclusive start position.
        pub start: SourcePosition,
        /// Exclusive end position.
        pub end: SourcePosition,
    }

    impl ParseError {
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        pub(crate) fn glr_stack_limit(byte: usize, limit: usize) -> Self {
            Self {
                reason: ParseErrorReason::GlrStackLimit { limit },
                start: byte,
                end: byte,
                expected: Vec::new(),
            }
        }

        /// Return the byte span covered by this parse error.
        #[must_use]
        pub fn byte_span(&self) -> std::ops::Range<usize> {
            self.start..self.end
        }

        /// Compute a line/column span for this error in `source`.
        ///
        /// Out-of-range byte offsets are clamped to the end of `source` so
        /// diagnostics remain printable for malformed parser output.
        #[must_use]
        pub fn source_span(&self, source: &[u8]) -> SourceSpan {
            SourceSpan {
                start: SourcePosition::from_byte_offset(source, self.start),
                end: SourcePosition::from_byte_offset(source, self.end),
            }
        }

        /// Return a formatter that includes line/column and source context.
        ///
        /// Locations use byte columns. The marker covers the visible part of
        /// the span on its first line, with tabs expanded to eight-cell stops.
        #[must_use]
        pub fn display_with_source<'a>(&'a self, source: &'a str) -> ParseErrorWithSource<'a> {
            ParseErrorWithSource {
                error: self,
                source,
            }
        }
    }

    impl std::fmt::Display for ParseErrorReason {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                ParseErrorReason::RecursionLimit { depth, limit } => write!(
                    f,
                    "typed extraction depth {depth} exceeds the limit of {limit}"
                ),
                ParseErrorReason::ParserWorkLimit(limit) => write!(
                    f,
                    "parser work limit reached after {} LR iterations without input-frontier or stack-minimum progress (limit {})",
                    limit.completed_iterations, limit.limit
                ),
                #[cfg(all(feature = "pure-rust", feature = "glr"))]
                ParseErrorReason::GlrStackLimit { limit } => {
                    write!(f, "GLR active stack limit ({limit}) exceeded")
                }
                #[cfg(all(feature = "pure-rust", feature = "glr"))]
                ParseErrorReason::UnsupportedConflictedTable => {
                    f.write_str("conflicted generated grammar requires a compatible streaming lexer configuration")
                }
                #[cfg(all(feature = "pure-rust", feature = "glr"))]
                ParseErrorReason::GlrRuntimeFailure(detail) => {
                    write!(f, "streaming GLR failed: {detail}")
                }
                #[cfg(feature = "pure-rust")]
                ParseErrorReason::InvalidLexerResult(detail) => {
                    write!(f, "invalid generated lexer result ({detail})")
                }
                #[cfg(feature = "pure-rust")]
                ParseErrorReason::InvalidLanguageIdentity(error) => {
                    std::fmt::Display::fmt(error, f)
                }
                ParseErrorReason::UnexpectedToken(token) => {
                    if token == "end of input" {
                        write!(f, "unexpected end of input")
                    } else if let Some((token, expected)) = token.split_once("; expected one of: ")
                    {
                        if token == "end of input" {
                            write!(f, "unexpected end of input, expected one of: {expected}")
                        } else {
                            write!(f, "unexpected token {token:?}, expected one of: {expected}")
                        }
                    } else {
                        write!(f, "unexpected token {token:?}")
                    }
                }
                ParseErrorReason::UnexpectedEof => {
                    write!(f, "unexpected end of input")
                }
                ParseErrorReason::FailedNode(errors) if errors.is_empty() => {
                    write!(f, "failed to parse node")
                }
                ParseErrorReason::FailedNode(errors) => {
                    write!(
                        f,
                        "failed to parse node with {} nested errors",
                        errors.len()
                    )
                }
                ParseErrorReason::MissingToken(token) => write!(f, "missing token {token:?}"),
                ParseErrorReason::ConversionFailed(message) => {
                    write!(f, "leaf conversion failed: {message}")
                }
            }
        }
    }

    pub(crate) fn needs_quoted_names(expected: &[String]) -> bool {
        expected.iter().any(|name| {
            name.is_empty()
                || name.trim() != name
                || name.contains(',')
                || name.starts_with(':')
                || name.ends_with(':')
                || name.chars().any(char::is_control)
        })
    }

    impl ParseError {
        fn summary(&self) -> String {
            if self.expected.is_empty() {
                return self.reason.to_string();
            }
            let joined = self.expected.join(", ");
            let unexpected = match &self.reason {
                ParseErrorReason::UnexpectedToken(token) => {
                    // The native reason can carry the legacy flattened list.
                    // Only strip a suffix that matches the structured names.
                    let found = token
                        .strip_suffix(&format!("; expected one of: {joined}"))
                        .unwrap_or(token);
                    if found == "end of input" {
                        "unexpected end of input".to_owned()
                    } else {
                        format!("unexpected token {found:?}")
                    }
                }
                ParseErrorReason::UnexpectedEof => self.reason.to_string(),
                _ => return self.reason.to_string(),
            };
            // Keep ordinary names readable. Quote the entire list if a name
            // could be mistaken for the sentence's own punctuation or
            // disappear in the output.
            let names = if needs_quoted_names(&self.expected) {
                self.expected
                    .iter()
                    .map(|name| format!("{name:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                joined
            };
            format!("{unexpected}, expected one of: {names}")
        }

        pub(crate) fn write_summary(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.summary())
        }
    }

    impl std::fmt::Display for ParseError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.write_summary(f)?;
            write!(f, " at bytes {}..{}", self.start, self.end)
        }
    }

    impl std::error::Error for ParseError {}

    /// Display helper returned by [`ParseError::display_with_source`].
    pub struct ParseErrorWithSource<'a> {
        error: &'a ParseError,
        source: &'a str,
    }

    impl std::fmt::Display for ParseErrorWithSource<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let span = self.error.source_span(self.source.as_bytes());
            let reason_text = self.error.summary();
            let heading = format!(
                "{} at {} (bytes {}..{})",
                reason_text, span.start, self.error.start, self.error.end
            );
            crate::diagnostic_format::write_with_source(
                f,
                &heading,
                self.source,
                self.error.byte_span(),
            )
        }
    }

    mod collect;

    /// Append syntax errors from this tree in source order.
    ///
    /// Traversal uses an explicit stack, independently of the typed extraction
    /// limit. Up to 32 nested error groups are retained. Failures below that
    /// depth share the innermost group, preserving their order and byte spans.
    #[cfg(not(feature = "pure-rust"))]
    pub fn collect_parsing_errors(
        node: &crate::tree_sitter::Node,
        source: &[u8],
        errors: &mut Vec<ParseError>,
    ) {
        collect::collect(*node, source, errors);
    }

    /// Append syntax errors from this tree in source order.
    ///
    /// Traversal uses an explicit stack, independently of the typed extraction
    /// limit. Up to 32 nested error groups are retained. Failures below that
    /// depth share the innermost group, preserving their order and byte spans.
    #[cfg(feature = "pure-rust")]
    pub fn collect_parsing_errors(
        node: &crate::pure_parser::ParsedNode,
        source: &[u8],
        errors: &mut Vec<ParseError>,
    ) {
        collect::collect(node, source, errors);
    }
}
