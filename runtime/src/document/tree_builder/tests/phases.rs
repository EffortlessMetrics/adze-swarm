//! Construction measurements for #1068. Timings are advisory. The gates
//! are counts, traversal and shared ownership, independent of hardware.
use super::*;
use std::hint::black_box;
use std::time::{Duration, Instant};

const EDGES: usize = if cfg!(miri) { 64 } else { 4096 };
const SAMPLES: usize = if cfg!(miri) { 3 } else { 9 };
const COPIES: usize = 256;

fn fixture(source: &str, chain: bool) -> ParseNode {
    let mut root = leaf(1, 0, source.len());
    for i in 0..EDGES {
        if chain {
            let mut parent = leaf(1, 0, source.len());
            parent.children.push(root);
            root = parent;
        } else {
            root.children.push(leaf(1, 3 * i, 3 * i + 2));
        }
    }
    root
}

fn elapsed<T>(operation: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = black_box(operation());
    (value, start.elapsed())
}

#[test]
fn flat_document_phases_preserve_one_index_and_shared_clone_storage() {
    let source = "é\n".repeat(EDGES);
    let grammar = Grammar::new("index-test".to_owned());
    let table = ParseTable::default();
    for chain in [false, true] {
        let root = fixture(&source, chain);
        let mut samples = Vec::new();
        let before = index_build_stats();
        for _ in 0..SAMPLES {
            let language = test_language();
            let (positions, index) = elapsed(|| SourceLineIndex::new(&source));
            let (syntax, records) = elapsed(|| {
                build_from_index(
                    &SourceNodes::from_parse_node(&root),
                    &positions,
                    &language,
                    0,
                )
            });
            assert_eq!(syntax.node_count(), EDGES + 1);
            assert_eq!(syntax.edge_count(), EDGES);
            let document = AdzeDocument::from_parse_result_with_built_parts(
                &source,
                0,
                DocumentRuntime {
                    language_name: "index-test",
                    grammar: &grammar,
                    parse_table: &table,
                    field_schema: DocumentFieldSchema::Unavailable,
                    pure_language: None,
                    shared_metadata: None,
                },
                std::sync::Arc::new(language),
                syntax,
                Vec::new(),
                Vec::new(),
            );
            let (visited, traversal) = elapsed(|| {
                let tree = document.tree();
                let mut edges = 0;
                for i in 0..tree.node_count() {
                    let node = tree.node(NodeId::new(i)).unwrap();
                    for edge in node.child_edges() {
                        let child = edge.child().unwrap();
                        assert_eq!(child.parent_id(), Some(node.node_id()));
                        black_box(child.point_range());
                        edges += 1;
                    }
                }
                edges
            });
            assert_eq!(visited, EDGES);
            let mut copies = Vec::with_capacity(COPIES);
            let (_, clone) = elapsed(|| {
                for _ in 0..COPIES {
                    copies.push(black_box(document.clone()));
                }
            });
            assert!(
                copies
                    .iter()
                    .all(|d| Arc::ptr_eq(&d.snapshot, &document.snapshot))
            );
            let (_, release) = elapsed(|| drop(copies));
            assert_eq!(Arc::strong_count(&document.snapshot), 1);
            let (_, last) = elapsed(|| drop(document));
            samples.push([index, records, traversal, clone, release, last]);
        }
        let after = index_build_stats();
        assert_eq!(after.0 - before.0, SAMPLES);
        assert_eq!(after.1 - before.1, SAMPLES * source.len());
        let medians = std::array::from_fn::<_, 6, _>(|i| {
            samples.sort_unstable_by_key(|times| times[i]);
            samples[SAMPLES / 2][i].as_nanos()
        });
        eprintln!(
            "shape={} nodes={} bytes={} samples={SAMPLES} copies={COPIES} median_ns [index, records, traversal, clone_batch, drop_batch, drop_last]={medians:?}",
            if chain { "deep" } else { "wide" },
            EDGES + 1,
            source.len()
        );
    }
}
