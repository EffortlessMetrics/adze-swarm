//! Storage receipts for the canonical flat document (#901).
//!
//! `gate_b_engine_document.rs` shows that a deep document can be cloned and
//! dropped. These rows pin what that test cannot see.
//!
//! - Clone and drop: deep `Complete` and `Recovered` documents on both
//!   engines, and `Failed` documents on both engines. A failed parse of deep
//!   input keeps a root and one error leaf, so those two are long sources
//!   with a two-record tree. A clone allocates nothing and its root record is
//!   the same record; dropping a clone frees nothing.
//! - Native traversal, JSON text and the ts-compat view: the same six
//!   documents. Native traversal and JSON text yield every document node id
//!   exactly once. The ts-compat preorder is matched position by position
//!   against the native records on kind, range, child count and error flag;
//!   it is not compared by id.
//! - Document query: the deep `Complete` deterministic document only.
//!
//! Typed AST and typed CST extraction are not run here: generated AST types
//! are recursive user types and are outside this claim. Allocation is counted
//! per thread, so the rows do not depend on wall time or on other tests.

#![cfg(all(
    test,
    feature = "pure-rust",
    feature = "glr",
    feature = "ts-compat",
    feature = "serialization"
))]

use adze::document::{AdzeDocument, ParseOutcome};
use adze::ts_compat::{Language, Tree};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
    static FREED: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call is forwarded unchanged to the system allocator. The
// counters are plain thread-local cells that never allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get() + layout.size()));
        // SAFETY: the caller upholds the `GlobalAlloc::alloc` contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        let _ = FREED.try_with(|bytes| bytes.set(bytes.get() + layout.size()));
        // SAFETY: `pointer` came from `System` through `alloc` or `realloc`.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get() + new_size));
        let _ = FREED.try_with(|bytes| bytes.set(bytes.get() + layout.size()));
        // SAFETY: the caller upholds the `GlobalAlloc::realloc` contract.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Bytes this thread allocated and freed while `work` ran.
fn counted<T>(work: impl FnOnce() -> T) -> (T, usize, usize) {
    let before = (ALLOCATED.get(), FREED.get());
    let value = work();
    (value, ALLOCATED.get() - before.0, FREED.get() - before.1)
}

const DEPTH: usize = 1_500;

/// The zero readings below mean something only if the counter sees work.
#[test]
fn counter_sees_this_thread_allocate_and_free() {
    let (buffer, allocated, freed) = counted(|| vec![0_u8; 4096]);
    assert_eq!((allocated, freed), (4096, 0));
    let ((), allocated, freed) = counted(|| drop(buffer));
    assert_eq!((allocated, freed), (0, 4096));
    // A second parse of the same text is a second tree, unlike a clone.
    let (document, allocated, _) = counted(|| deterministic(""));
    assert!(allocated > document.tree().node_count());
}

fn chain(terms: usize, tail: &str) -> String {
    let mut source = String::from("1");
    for _ in 1..terms {
        source.push_str("+1");
    }
    source.push_str(tail);
    source
}

fn nested_if(depth: usize) -> String {
    let mut source = "if a then ".repeat(depth);
    source.push_str("other");
    source
}

type Language0 = &'static adze::pure_parser::TSLanguage;

fn deterministic(tail: &str) -> AdzeDocument {
    adze_example::typed_ast_contract::grammar::parse_document(&chain(DEPTH, tail)).unwrap()
}

fn streaming(source: &str) -> AdzeDocument {
    adze_example::dangling_else::grammar::parse_document(source).unwrap()
}

/// The six documents of this file: label, expected outcome, document and
/// the language its ts-compat view needs.
fn documents() -> Vec<(&'static str, ParseOutcome, AdzeDocument, Language0)> {
    let lr = adze_example::typed_ast_contract::grammar::language();
    let glr = adze_example::dangling_else::grammar::language();
    let unfinished = "if a then ".repeat(DEPTH);
    vec![
        ("lr complete", ParseOutcome::Complete, deterministic(""), lr),
        // An unexpected token after a complete deep expression.
        (
            "lr recovered",
            ParseOutcome::Recovered,
            deterministic(" x"),
            lr,
        ),
        // No token at all leaves no usable tree.
        (
            "lr failed",
            ParseOutcome::Failed,
            adze_example::typed_ast_contract::grammar::parse_document("@").unwrap(),
            lr,
        ),
        (
            "glr complete",
            ParseOutcome::Complete,
            streaming(&nested_if(DEPTH)),
            glr,
        ),
        // Input that ends inside the innermost `if`.
        (
            "glr recovered",
            ParseOutcome::Recovered,
            streaming(&unfinished),
            glr,
        ),
        (
            "glr failed",
            ParseOutcome::Failed,
            streaming(&format!("{} then", nested_if(DEPTH))),
            glr,
        ),
    ]
}

/// Deepest root-to-leaf path, walked without recursion.
fn depth(document: &AdzeDocument) -> usize {
    let mut deepest = 0;
    let mut pending = vec![(document.tree().root(), 1)];
    while let Some((node, level)) = pending.pop() {
        deepest = deepest.max(level);
        pending.extend((0..node.child_count()).map(|i| (node.child(i).unwrap(), level + 1)));
    }
    deepest
}

fn assert_clone_shares_the_snapshot(document: AdzeDocument, outcome: ParseOutcome, label: &str) {
    assert_eq!(document.outcome(), outcome, "{label}");
    assert_eq!(
        document.diagnostics().is_empty(),
        outcome == ParseOutcome::Complete,
        "{label}"
    );
    let nodes = document.tree().node_count();
    // A failed document keeps only its root and one error leaf.
    if outcome == ParseOutcome::Failed {
        assert_eq!(nodes, 2, "{label}");
    } else {
        assert!(nodes >= DEPTH, "{label}: {nodes} nodes");
        assert!(depth(&document) >= DEPTH, "{label}: tree is not deep");
    }

    // A clone is a handle: no tree, source or diagnostic bytes are copied,
    // and its root is the very same record.
    let (clone, allocated, freed) = counted(|| document.clone());
    assert_eq!((allocated, freed), (0, 0), "{label}: clone allocation");
    assert!(
        std::ptr::eq(
            clone.tree().root().record(),
            document.tree().root().record()
        ),
        "{label}: clone root record"
    );
    assert_eq!(
        clone.source_text().as_ptr(),
        document.source_text().as_ptr(),
        "{label}: clone source storage"
    );
    assert_eq!(
        clone.diagnostics().as_ptr(),
        document.diagnostics().as_ptr(),
        "{label}: clone diagnostic storage"
    );
    assert_eq!(clone.tree().node_count(), nodes, "{label}");
    assert_eq!(clone.outcome(), outcome, "{label}");

    // Dropping one of two handles releases nothing; the other still reads.
    let ((), allocated, freed) = counted(|| drop(clone));
    assert_eq!((allocated, freed), (0, 0), "{label}: clone drop");
    assert_eq!(document.tree().node_count(), nodes, "{label}");

    // The last handle releases the snapshot and builds no helper structure
    // to do so. The freed total covers source, records, metadata and
    // diagnostics together; it is a lower bound, not a per-node figure.
    let source_len = document.source_text().len();
    let ((), allocated, freed) = counted(|| drop(document));
    assert_eq!(allocated, 0, "{label}: last drop allocation");
    assert!(
        freed >= source_len,
        "{label}: last drop freed {freed} bytes"
    );
}

#[test]
fn clones_share_one_snapshot_in_every_outcome() {
    for (label, outcome, document, _) in documents() {
        assert_clone_shares_the_snapshot(document, outcome, label);
    }
}

/// Native traversal and JSON text yield every node id exactly once, in the
/// document's own preorder, so a duplicate cannot stand in for an omission.
/// The ts-compat preorder has the same length and the same record facts at
/// each position.
fn assert_views_reach_every_record(document: &AdzeDocument, language: Language0, label: &str) {
    let nodes = document.tree().node_count();
    assert_eq!(document.tree().edge_count() + 1, nodes, "{label}");

    // Native traversal: ids are the preorder positions 0..nodes, and each
    // child names its parent.
    let mut native = Vec::with_capacity(nodes);
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        assert_eq!(
            node.node_id().as_usize(),
            native.len(),
            "{label}: preorder id"
        );
        for index in (0..node.child_count()).rev() {
            let child = node.child(index).unwrap();
            assert_eq!(
                child.parent().map(|parent| parent.node_id()),
                Some(node.node_id()),
                "{label}"
            );
            pending.push(child);
        }
        native.push(node);
    }
    assert_eq!(native.len(), nodes, "{label}: native traversal");

    // JSON text: node objects open with their id, in the same order.
    let rendered = document.to_json_string();
    let ids: Vec<usize> = rendered
        .split("{\"id\":")
        .skip(1)
        .map(|rest| {
            let digits = rest.split(|c: char| !c.is_ascii_digit()).next().unwrap();
            digits.parse().unwrap()
        })
        .collect();
    assert_eq!(
        ids,
        (0..nodes).collect::<Vec<_>>(),
        "{label}: JSON node ids"
    );

    // ts-compat: the same preorder, compared with the native record at each
    // position.
    let shared = Arc::new(Language::from_ts_language(
        document.language().name(),
        language,
    ));
    let tree = Tree::from_document(shared, document);
    let mut position = 0;
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        let record = native
            .get(position)
            .unwrap_or_else(|| panic!("{label}: ts-compat has more than {nodes} nodes"));
        assert_eq!(node.kind(), record.kind_name().unwrap_or(""), "{label}");
        assert_eq!(node.byte_range(), record.byte_range(), "{label}");
        assert_eq!(node.child_count(), record.child_count(), "{label}");
        assert_eq!(node.is_error(), record.is_error(), "{label}");
        position += 1;
        pending.extend(
            (0..node.child_count())
                .rev()
                .map(|index| node.child(index).unwrap()),
        );
    }
    assert_eq!(position, nodes, "{label}: ts-compat traversal");
}

#[test]
fn views_reach_every_record_in_every_outcome() {
    for (label, outcome, document, language) in documents() {
        assert_eq!(document.outcome(), outcome, "{label}");
        assert_views_reach_every_record(&document, language, label);
    }
}

/// A ts-compat tree is a view: what it allocates does not grow with the
/// document. A two-term and a 1,500-term document cost the same bytes.
#[test]
fn ts_compat_view_allocation_is_independent_of_size() {
    let language = adze_example::typed_ast_contract::grammar::language();
    let cost = |document: &AdzeDocument| {
        let shared = Arc::new(Language::from_ts_language(
            document.language().name(),
            language,
        ));
        let (tree, allocated, _) = counted(|| Tree::from_document(shared, document));
        assert_eq!(
            tree.root_node().byte_range(),
            document.tree().root().byte_range()
        );
        allocated
    };
    let small = adze_example::typed_ast_contract::grammar::parse_document("1+1").unwrap();
    let deep = deterministic("");
    assert!(deep.tree().node_count() > 100 * small.tree().node_count());
    assert_eq!(cost(&deep), cost(&small));
}

#[cfg(feature = "query")]
#[test]
fn deep_complete_query_captures_are_document_ids() {
    use adze::query::compile_query_for_document;

    let document = deterministic("");
    let query = compile_query_for_document("(Expr_Add) @sum", &document).unwrap();
    let matches = query.matches_document(&document).unwrap();
    assert_eq!(matches.len(), DEPTH - 1);
    for found in &matches {
        let node = document.tree().node(found.captures[0].node_id).unwrap();
        assert_eq!(node.kind_name(), Some("Expr_Add"));
    }
}
