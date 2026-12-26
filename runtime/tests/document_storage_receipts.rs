//! Storage receipts for the canonical flat document (#901).
//!
//! `gate_b_engine_document.rs` shows that a deep document can be cloned and
//! dropped. These rows pin what that test cannot see: a clone shares the one
//! snapshot and allocates nothing, dropping a clone frees nothing, and every
//! document-backed projection of a deep tree reaches every record without a
//! second selected tree. Allocation is counted per thread, so the rows do not
//! depend on wall time or on other tests in this binary.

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

fn deterministic(tail: &str) -> AdzeDocument {
    adze_example::typed_ast_contract::grammar::parse_document(&chain(DEPTH, tail)).unwrap()
}

fn streaming() -> AdzeDocument {
    adze_example::dangling_else::grammar::parse_document(&nested_if(DEPTH)).unwrap()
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

    // A clone is a handle: no tree, source or diagnostic bytes are copied.
    let (clone, allocated, freed) = counted(|| document.clone());
    assert_eq!((allocated, freed), (0, 0), "{label}: clone allocation");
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

    // The last handle owns the records: its drop frees at least one byte per
    // node and allocates nothing, so disposal builds no helper structure.
    let source_len = document.source_text().len();
    let ((), allocated, freed) = counted(|| drop(document));
    assert_eq!(allocated, 0, "{label}: last drop allocation");
    assert!(
        freed >= source_len + nodes,
        "{label}: last drop freed {freed} bytes for {nodes} nodes"
    );
}

#[test]
fn deterministic_clone_shares_one_snapshot() {
    assert_clone_shares_the_snapshot(deterministic(""), ParseOutcome::Complete, "complete");
}

#[test]
fn streaming_clone_shares_one_snapshot() {
    assert_clone_shares_the_snapshot(streaming(), ParseOutcome::Complete, "streaming");
}

#[test]
fn recovered_clones_share_one_snapshot() {
    // An unexpected token after a complete deep expression.
    assert_clone_shares_the_snapshot(deterministic(" x"), ParseOutcome::Recovered, "recovered");
    // Input that ends inside the innermost `if`, on the streaming engine.
    let unfinished = "if a then ".repeat(DEPTH);
    let document = adze_example::dangling_else::grammar::parse_document(&unfinished).unwrap();
    assert_clone_shares_the_snapshot(document, ParseOutcome::Recovered, "streaming recovered");
}

#[test]
fn failed_clone_shares_one_snapshot() {
    // A trailing operator leaves no usable tree: the document is `Failed`.
    assert_clone_shares_the_snapshot(deterministic("+"), ParseOutcome::Failed, "failed");
}

/// Every projection that reads the document reaches each record of a deep
/// tree, and none of them needs a recursive copy of the selected tree.
fn assert_deep_projections_reach_every_record(
    document: &AdzeDocument,
    language: &'static adze::pure_parser::TSLanguage,
    label: &str,
) {
    let nodes = document.tree().node_count();
    assert_eq!(document.tree().edge_count() + 1, nodes, "{label}");

    // Native traversal: each record once, each parent link consistent.
    let mut seen = 0;
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        seen += 1;
        for index in 0..node.child_count() {
            let child = node.child(index).unwrap();
            assert_eq!(
                child.parent().map(|parent| parent.node_id()),
                Some(node.node_id()),
                "{label}"
            );
            pending.push(child);
        }
    }
    assert_eq!(seen, nodes, "{label}: native traversal");

    // JSON text: one object per record.
    let rendered = document.to_json_string();
    assert_eq!(
        rendered.matches("\"grammar_kind\":").count(),
        nodes,
        "{label}: JSON nodes"
    );

    // ts-compat: built from the document, same shape.
    let tree = Tree::from_document(
        Arc::new(Language::from_ts_language(
            document.language().name(),
            language,
        )),
        document,
    );
    let mut seen = 0;
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        seen += 1;
        pending.extend((0..node.child_count()).map(|index| node.child(index).unwrap()));
    }
    assert_eq!(seen, nodes, "{label}: ts-compat traversal");
    drop(tree);
    assert_eq!(document.tree().node_count(), nodes, "{label}");
}

#[test]
fn deep_documents_project_every_record() {
    assert_deep_projections_reach_every_record(
        &deterministic(""),
        adze_example::typed_ast_contract::grammar::language(),
        "deterministic",
    );
    assert_deep_projections_reach_every_record(
        &streaming(),
        adze_example::dangling_else::grammar::language(),
        "streaming",
    );
}

/// A ts-compat tree is a view: it adds no per-node copy of the document.
#[test]
fn ts_compat_view_does_not_copy_the_tree() {
    let document = deterministic("");
    let nodes = document.tree().node_count();
    let language = Arc::new(Language::from_ts_language(
        document.language().name(),
        adze_example::typed_ast_contract::grammar::language(),
    ));
    let (tree, allocated, _) = counted(|| Tree::from_document(language, &document));
    assert!(
        allocated < nodes,
        "ts-compat view allocated {allocated} bytes for {nodes} nodes"
    );
    assert_eq!(
        tree.root_node().byte_range(),
        document.tree().root().byte_range()
    );
}

#[cfg(feature = "query")]
#[test]
fn deep_query_captures_are_document_ids() {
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
