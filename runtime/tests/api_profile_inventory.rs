//! Per-profile public API inventory and downstream `Extract` canary (#871/#1072).
//!
//! Integration tests build as a crate outside `adze`, so every path named
//! here is reachable by an ordinary downstream consumer under the feature
//! profile selected for this test run. This file is the checked inventory
//! for the separately advertised profiles below; it is not an all-features
//! substitute, and each profile must be run separately:
//!
//! ```text
//! cargo test -p adze --no-default-features --features ts-compat --test api_profile_inventory
//! cargo test -p adze --features pure-rust --test api_profile_inventory
//! ```
//!
//! Caveat (adversarial review): an in-package
//! `--no-default-features --features tree-sitter-standard` test run does
//! **not** isolate the standard-only profile. Building this package's tests
//! enables its dev-dependencies (e.g. `adze-example`, whose default features
//! pull in `adze/pure-rust`), so feature unification turns `pure-rust` back
//! on, the `not(pure-rust)` standard test below is compiled out, and the
//! tests that run are the pure-Rust ones. Standard-only proof therefore
//! comes from the library check (dev-dependencies excluded)
//! `cargo check -p adze --no-default-features --features tree-sitter-standard`
//! plus a standalone downstream crate depending on `adze` with only that
//! feature (verified in review with a hand-written `Extract` impl naming
//! `adze::tree_sitter::Node`), not from this file's test count under that
//! flag.
//!
//! Inventory (intended facade unless noted):
//! - every profile: `Extract`, `ExtractDefault`, `WithLeaf`, `WithTryLeaf`,
//!   `Spanned`, `SymbolId`, `errors::{ParseError, ParseErrorReason}`;
//! - `pure-rust`: `ParsedNode` and `ParsedNodeBuilder` at the crate root
//!   (also reachable as `pure_parser::ParsedNode`), `document::AdzeDocument`, and
//!   the pure-Rust `Extract::extract` node signature;
//! - `ts-compat`: `ts_compat::{Language, Parser, Tree}`. This profile is
//!   document-backed, so enabling it also enables `pure-rust`
//!   (`runtime/Cargo.toml`); before that dependency was declared it failed
//!   with `E0432`/`E0433` on `crate::document`/`crate::parser_v4` while
//!   `--all-features` masked the failure;
//! - `tree-sitter-standard` without `pure-rust`: `tree_sitter::Node` is the
//!   real `tree-sitter` crate's node type and `Extract::extract` names it.
//!   The crate root re-exports it as `adze::tree_sitter`; before the alias
//!   named the package-renamed dependency, this profile failed with
//!   `E0432: unresolved import crate::tree_sitter`.
//!
//! Experimental/implementation modules (`glr_*`, `parser_v4`, arenas, pools)
//! remain public-but-Unstable/Experimental per
//! `docs/status/API_STABILITY.md`; listing them here would ratify them as
//! facade, so they are deliberately absent from this inventory.

use adze::{Extract, Spanned, SymbolId};

/// Every-profile facade items must stay reachable.
#[test]
fn test_api_inventory_core_facade_reachable_in_selected_profile() {
    type _Symbol = SymbolId;
    type _Spanned = Spanned<u32>;
    let _error_type = std::any::type_name::<adze::errors::ParseError>();
    let _reason_type = std::any::type_name::<adze::errors::ParseErrorReason>();
    fn accepts_extractor<T: Extract<u32>>() {}
    accepts_extractor::<CoreLeaf>();
}

#[cfg(feature = "pure-rust")]
struct CoreLeaf;

#[cfg(feature = "pure-rust")]
impl Extract<u32> for CoreLeaf {
    type LeafFn = ();

    fn extract(
        node: Option<&adze::ParsedNode>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> u32 {
        node.and_then(|node| source.get(node.start_byte()..node.end_byte()))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.parse().ok())
            .unwrap_or_default()
    }
}

#[cfg(not(feature = "pure-rust"))]
struct CoreLeaf;

#[cfg(not(feature = "pure-rust"))]
impl Extract<u32> for CoreLeaf {
    type LeafFn = ();

    fn extract(
        node: Option<adze::tree_sitter::Node>,
        source: &[u8],
        _last_idx: usize,
        _leaf_fn: Option<&Self::LeafFn>,
    ) -> u32 {
        node.and_then(|node| node.utf8_text(source).ok())
            .and_then(|text| text.parse().ok())
            .unwrap_or_default()
    }
}

#[test]
fn test_api_inventory_custom_extract_defaults_hold_in_selected_profile() {
    // ADR-0008: downstream impls naming no added items still compile and the
    // defaulted items keep their documented values.
    const { assert!(!<CoreLeaf as Extract<u32>>::HAS_CONFLICTS) };
    assert!(matches!(
        <CoreLeaf as Extract<u32>>::try_extract(None, b"", 0, None),
        Ok(0)
    ));
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_api_inventory_custom_extract_reads_exact_span_pure_rust() {
    use adze::ParsedNodeBuilder;

    let source = b"1 + 42";
    let node = ParsedNodeBuilder::new(1, Vec::new(), 4, 6).build();
    assert_eq!(CoreLeaf::extract(Some(&node), source, 0, None), 42);
}

/// The root path, the engine path and the compatibility alias are one type,
/// so code written against any of them keeps compiling.
#[cfg(feature = "pure-rust")]
#[test]
fn test_api_inventory_root_node_path_is_the_extract_node_type() {
    fn span(node: &adze::ParsedNode) -> (usize, usize) {
        (node.start_byte(), node.end_byte())
    }

    let engine: adze::pure_parser::ParsedNode =
        adze::pure_parser::ParsedNodeBuilder::new(7, Vec::new(), 2, 5).build();
    let compat: &adze::tree_sitter::Node = &engine;
    assert_eq!(span(&engine), (2, 5));
    assert_eq!(span(compat), (2, 5));

    let root: adze::ParsedNode = adze::ParsedNodeBuilder::new(7, Vec::new(), 4, 6).build();
    assert_eq!(root.symbol(), 7);
    assert_eq!(CoreLeaf::extract(Some(&root), b"1 + 42", 0, None), 42);
    assert!(matches!(
        <CoreLeaf as Extract<u32>>::try_extract(Some(&root), b"1 + 42", 0, None),
        Ok(42)
    ));
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_api_inventory_pure_rust_document_surface_reachable() {
    type _Document = adze::document::AdzeDocument;
    type _NodeId = adze::document::NodeId;
    // `ADZE_DOCUMENT_JSON_SCHEMA` is additionally `serialization`-gated.
    #[cfg(feature = "serialization")]
    assert_eq!(
        adze::document::ADZE_DOCUMENT_JSON_SCHEMA,
        "adze.document.v1"
    );
}

#[cfg(feature = "ts-compat")]
#[test]
fn test_api_inventory_ts_compat_requires_and_reaches_document_backend() {
    // `ts_compat` is implemented over `crate::document`/`parser_v4`, so the
    // feature must pull in `pure-rust` instead of failing to compile alone.
    const { assert!(cfg!(feature = "pure-rust")) };
    type _Language = adze::ts_compat::Language;
    type _Parser = adze::ts_compat::Parser;
    type _Tree = adze::ts_compat::Tree;
    type _Document = adze::document::AdzeDocument;
}

#[cfg(all(feature = "tree-sitter-standard", not(feature = "pure-rust")))]
#[test]
fn test_api_inventory_tree_sitter_standard_reexports_real_node_type() {
    // The root re-export must denote the external crate's types, not the
    // pure-Rust compatibility shim.
    type _Node = adze::tree_sitter::Node;
    type _Language = adze::tree_sitter::Language;
    // The external crate names its node type without the shim's module path.
    assert!(
        std::any::type_name::<adze::tree_sitter::Node>().starts_with("tree_sitter::"),
        "unexpected node type: {}",
        std::any::type_name::<adze::tree_sitter::Node>()
    );
}
