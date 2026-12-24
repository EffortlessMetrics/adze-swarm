//! Shared harness for the W4 bounded runtime reliability campaign (#1071 → #879).
//!
//! Each `reliability_*.rs` test target includes this module with
//! `#[path = "support/reliability_harness.rs"] mod harness;`. Everything here
//! is deliberately independent of production projections:
//!
//! * point ranges are recomputed from the source bytes, not taken from the
//!   document's own conversion;
//! * the flat-document checker walks the public `AdzeDocument` accessors only;
//! * fingerprints are assembled from public node/edge facts, so two runs can be
//!   compared without blessing production serialization as the oracle.
//!
//! Runs that select none of these helpers are compile-checked by the calling
//! test crate, so `dead_code` is allowed per target.

#![allow(dead_code)]

use adze::document::{AdzeDocument, NodeId, ParseOutcome};
use adze::pure_parser::ParsedNode;
use adze::subtree::Subtree;
use std::collections::BTreeMap;
use std::ops::Range;

/// Checked-in replay seed for the bounded campaign. The "randomness" is a tiny
/// LCG that only permutes a fixed corpus, so every run replays the same order.
pub const REPLAY_SEED: u64 = 0x1071_5EED_2026_1215_u64;

/// Number of repeated executions used for determinism claims.
pub const DETERMINISM_RUNS: usize = 8;

/// Wall-clock bound asserted by the bounded campaign tests. Chosen well above
/// observed debug-build cost (single-digit milliseconds per case) so it only
/// fails on a genuine hang or pathological blow-up.
pub const TIME_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

/// Deterministic Fisher-Yates permutation driven by [`REPLAY_SEED`].
pub fn replay_order(len: usize) -> Vec<usize> {
    let mut state = REPLAY_SEED;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize
    };
    let mut order: Vec<usize> = (0..len).collect();
    for i in (1..len).rev() {
        let j = next() % (i + 1);
        order.swap(i, j);
    }
    order
}

/// FNV-1a over the exact source bytes. Retained in receipts so a seed is
/// identified by its bytes, never by a lossy conversion.
pub fn digest(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Independent point conversion: row is the number of preceding LFs, column is
/// the number of bytes since the last LF. This intentionally does not call the
/// production point conversion to verify itself.
pub fn independent_point_at(source: &str, byte: usize) -> (u32, u32) {
    let mut row = 0u32;
    let mut column = 0u32;
    for &b in &source.as_bytes()[..byte.min(source.len())] {
        if b == b'\n' {
            row += 1;
            column = 0;
        } else {
            column += 1;
        }
    }
    (row, column)
}

/// Counters retained by the invariant checker so a caller can prove nonzero
/// execution instead of relying on "the test did not panic".
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DocumentStats {
    pub nodes: usize,
    pub edges: usize,
    pub diagnostics: usize,
    pub zero_width: usize,
    pub fielded_edges: usize,
    pub aliased_nodes: usize,
    pub extras: usize,
    pub errors: usize,
    pub missing: usize,
    /// Whether the production required-child validator accepts this document.
    /// The generated campaign asserts this on every Complete document.
    /// Other targets also exercise recovery and ABI-only documents.
    pub children_valid: bool,
    /// Whether the production field validator accepts this document. A
    /// constructed fixture language without a field-schema sidecar fails
    /// closed with `SchemaUnavailable`; that is recorded, not asserted.
    pub fields_valid: bool,
}

/// Assert the flat-document invariant set on one document and return counters.
///
/// Checked facts:
/// 1. the input identity is preserved exactly (text and bytes);
/// 2. node ids are dense `0..node_count`, the root is the public `source_file`
///    root, and only the root lacks a parent;
/// 3. every node span is source-bounded, ordered, on UTF-8 char boundaries and
///    independently point-consistent;
/// 4. children lie inside parents in both byte and point space;
/// 5. parent/child/edge records are mutually consistent (reverse links,
///    `child_index`, `EdgeRecord::child_index`, field ids, `edge_range`);
/// 6. no node is byte-for-byte identical to a sibling record
///    (parent, visible symbol, span, field, child count) — the "no duplicate
///    spans" invariant;
/// 7. every field edge points at a real child and a declared field id;
/// 8. zero-width nodes are only whole empty subtrees (aux/missing/root), never
///    a visible node that silently swallowed real children;
/// 9. outcome and diagnostics agree, and diagnostics are source-bounded,
///    ordered and char-boundary aligned.
pub fn assert_document_invariants(doc: &AdzeDocument, source: &str, label: &str) -> DocumentStats {
    assert_document_invariants_with_root(doc, source, label, Some("source_file"))
}

/// Same invariant set, with an explicit expected root kind. Generated documents
/// keep the public `source_file` root; a bare streaming/constructed forest
/// materializes its declared start symbol instead.
pub fn assert_document_invariants_with_root(
    doc: &AdzeDocument,
    source: &str,
    label: &str,
    expected_root_kind: Option<&str>,
) -> DocumentStats {
    assert_eq!(doc.source_text(), source, "{label}: source text identity");
    assert_eq!(
        doc.source_bytes(),
        source.as_bytes(),
        "{label}: source bytes identity"
    );

    let tree = doc.tree();
    assert_eq!(
        tree.validate_structure(),
        Ok(()),
        "{label}: validate_structure"
    );
    let node_count = tree.node_count();
    let edge_count = tree.edge_count();
    assert!(node_count > 0, "{label}: non-empty tree");
    assert_eq!(
        edge_count,
        node_count - 1,
        "{label}: one parent edge per non-root node"
    );

    let root_id = tree.root_id();
    let root = tree.root();
    assert_eq!(root.node_id(), root_id, "{label}: root id");
    assert_eq!(root.parent_id(), None, "{label}: root has no parent");
    if let Some(expected_root_kind) = expected_root_kind {
        assert_eq!(
            root.kind_name(),
            Some(expected_root_kind),
            "{label}: expected root kind preserved"
        );
    }
    assert_eq!(root.record().edge_range().len(), root.child_count());

    let mut stats = DocumentStats {
        nodes: node_count,
        edges: edge_count,
        ..DocumentStats::default()
    };

    // Dense ids: every index resolves, and one past the end does not.
    for raw in 0..node_count {
        assert!(
            tree.node(NodeId::new(raw)).is_some(),
            "{label}: node id {raw} resolves"
        );
    }
    assert!(
        tree.node(NodeId::new(node_count)).is_none(),
        "{label}: node id space ends at node_count"
    );

    let mut duplicate_records: BTreeMap<String, Vec<usize>> = BTreeMap::new();

    for raw in 0..node_count {
        let id = NodeId::new(raw);
        let node = tree
            .node(id)
            .unwrap_or_else(|| panic!("{label}: node {raw}"));
        let record = node.record();
        let span = node.byte_range();

        assert!(
            span.start <= span.end && span.end <= source.len(),
            "{label}: node {raw} span {span:?} bounded by {source:?}"
        );
        assert!(
            source.is_char_boundary(span.start) && source.is_char_boundary(span.end),
            "{label}: node {raw} span {span:?} on UTF-8 char boundaries"
        );
        assert_eq!(
            doc.source_slice(span.clone()),
            source.get(span.clone()),
            "{label}: node {raw} span slices the original source"
        );
        let points = node.point_range();
        assert_eq!(
            (points.start.row, points.start.column),
            independent_point_at(source, span.start),
            "{label}: node {raw} start point is independently recomputed"
        );
        assert_eq!(
            (points.end.row, points.end.column),
            independent_point_at(source, span.end),
            "{label}: node {raw} end point is independently recomputed"
        );

        if record.flags().is_extra() {
            stats.extras += 1;
        }
        if record.flags().is_error() {
            stats.errors += 1;
        }
        if record.flags().is_missing() {
            stats.missing += 1;
        }
        if node.identity().alias_symbol_id().is_some() || node.identity().has_alias() {
            stats.aliased_nodes += 1;
            assert_eq!(
                record.alias_symbol_id(),
                node.identity().alias_symbol_id(),
                "{label}: node {raw} alias record agrees with node identity"
            );
        } else {
            assert_eq!(
                node.identity().visible_id(),
                node.identity().grammar_id(),
                "{label}: node {raw} without alias keeps grammar identity visible"
            );
            assert_eq!(
                node.identity().visible_name(),
                node.identity().grammar_name(),
                "{label}: node {raw} without alias keeps the grammar name visible"
            );
            assert_eq!(
                node.identity().visible_is_named(),
                node.identity().grammar_is_named(),
                "{label}: node {raw} without alias keeps the grammar named flag"
            );
            assert_eq!(
                record.alias_symbol_id(),
                None,
                "{label}: node {raw} alias record absent"
            );
        }

        if span.is_empty() {
            stats.zero_width += 1;
            for child_index in 0..node.child_count() {
                let child = node.child(child_index).unwrap();
                assert!(
                    child.byte_range().is_empty(),
                    "{label}: zero-width node {raw} has a non-empty child"
                );
            }
        }

        let key = format!(
            "{:?}|{:?}|{:?}|{:?}|{}",
            node.parent_id(),
            record.visible_id(),
            span,
            node.field_name(),
            node.child_count()
        );
        duplicate_records.entry(key).or_default().push(raw);

        assert_eq!(
            node.child_count(),
            record.edge_range().len(),
            "{label}: node {raw} child count matches its edge range"
        );
        let fielded_in_node = (0..node.child_count())
            .filter(|&i| node.field_id_for_child(i).is_some())
            .count();
        stats.fielded_edges += fielded_in_node;

        let mut first_by_field = BTreeMap::new();
        for child_index in 0..node.child_count() {
            let child = node
                .child(child_index)
                .unwrap_or_else(|| panic!("{label}: node {raw} child {child_index}"));
            let child_span = child.byte_range();
            let child_points = child.point_range();
            assert_eq!(
                child.parent_id(),
                Some(id),
                "{label}: child {child_index} of {raw} links back"
            );
            assert_eq!(
                child.child_index(),
                Some(child_index),
                "{label}: child {child_index} of {raw} reports its index"
            );
            assert!(
                span.start <= child_span.start && child_span.end <= span.end,
                "{label}: child {child_index} span {child_span:?} inside parent span {span:?}"
            );
            assert!(
                (points.start.row, points.start.column)
                    <= (child_points.start.row, child_points.start.column),
                "{label}: child {child_index} start point contained"
            );
            assert!(
                (child_points.end.row, child_points.end.column)
                    <= (points.end.row, points.end.column),
                "{label}: child {child_index} end point contained"
            );
            let edge = node
                .child_edge(child_index)
                .unwrap_or_else(|| panic!("{label}: edge {child_index} of {raw}"));
            assert_eq!(
                edge.child_id(),
                child.node_id(),
                "{label}: edge {child_index} of {raw} points at the child"
            );
            assert_eq!(
                edge.parent_id(),
                id,
                "{label}: edge {child_index} of {raw} records the parent"
            );
            assert_eq!(
                edge.child_index(),
                child_index,
                "{label}: edge {child_index} of {raw} records its index"
            );
            assert_eq!(
                edge.field_id(),
                child.field_id(),
                "{label}: edge {child_index} field id agrees with the child"
            );
            assert_eq!(
                node.field_name_for_child(child_index),
                edge.field_name(),
                "{label}: field name accessors agree"
            );
            if let Some(field_name) = edge.field_name() {
                // Singular accessors promise the first occurrence. Every
                // occurrence, including a repeated element, still has its
                // own independently checked child edge and source position.
                let first = *first_by_field.entry(field_name).or_insert(child.node_id());
                assert_eq!(
                    node.child_by_field_name(field_name)
                        .map(|found| found.node_id()),
                    Some(first),
                    "{label}: child_by_field_name({field_name:?}) finds the first child"
                );
                assert_eq!(
                    edge.field_id()
                        .and_then(|id| node.child_by_field_id(id))
                        .map(|found| found.node_id()),
                    Some(first),
                    "{label}: the public field id finds the same first child"
                );
            }
        }

        if id != root_id {
            let parent = node
                .parent()
                .unwrap_or_else(|| panic!("{label}: non-root node {raw} has a parent"));
            let parent_span = parent.byte_range();
            assert!(
                parent_span.start <= span.start && span.end <= parent_span.end,
                "{label}: non-root node {raw} span inside its parent"
            );
            let parent_edge = node
                .parent_edge()
                .unwrap_or_else(|| panic!("{label}: non-root node {raw} has an edge"));
            assert_eq!(parent_edge.parent_id(), parent.node_id());
            assert_eq!(parent_edge.child_id(), id);
            assert_eq!(
                parent.child(parent_edge.child_index()).map(|c| c.node_id()),
                Some(id),
                "{label}: node {raw} edge index resolves back through its parent"
            );
        }
    }

    for (key, ids) in duplicate_records {
        assert_eq!(
            ids.len(),
            1,
            "{label}: duplicate flat node records share {key}: {ids:?}"
        );
    }

    for edge_index in 0..edge_count {
        let edge = tree
            .edge_record(edge_index)
            .unwrap_or_else(|| panic!("{label}: edge {edge_index}"));
        let parent = tree
            .node(edge.parent_id())
            .unwrap_or_else(|| panic!("{label}: edge {edge_index} parent exists"));
        let child = tree
            .node(edge.child_id())
            .unwrap_or_else(|| panic!("{label}: edge {edge_index} child exists"));
        assert_eq!(
            parent.child(edge.child_index()).map(|c| c.node_id()),
            Some(child.node_id()),
            "{label}: edge {edge_index} child_index resolves"
        );
        assert!(
            parent
                .record()
                .edge_range()
                .as_range()
                .contains(&edge_index),
            "{label}: edge {edge_index} falls inside its parent's edge range"
        );
        assert_eq!(
            edge.field_id(),
            child.field_id(),
            "{label}: parent edge {edge_index} field id agrees"
        );
        if let Some(field_id) = edge.field_id() {
            assert!(
                tree.language().field_name_for_id(field_id.get()).is_some(),
                "{label}: edge {edge_index} field id {field_id:?} is declared"
            );
        }
    }

    let fields = doc.validate_fields();
    stats.fields_valid = fields.is_ok();
    if doc.language().field_schema_availability()
        != adze::document::FieldSchemaAvailability::Unavailable
    {
        assert_eq!(fields, Ok(()), "{label}: validate_fields");
    }

    // Sibling record duplication is also reachable through the tree-level edge
    // / node record accessors; they must agree with the node accessors.
    for raw in 0..node_count {
        let id = NodeId::new(raw);
        let node = tree.node(id).unwrap();
        let record = tree
            .node_record(id)
            .unwrap_or_else(|| panic!("{label}: node record {raw}"));
        assert_eq!(record.byte_range(), node.byte_range());
        assert_eq!(record.point_range(), node.point_range());
        assert_eq!(record.edge_range(), node.record().edge_range());
        assert_eq!(record.visible_id(), node.identity().visible_id());
        assert_eq!(record.grammar_id(), node.identity().grammar_id());
        assert_eq!(record.alias_symbol_id(), node.identity().alias_symbol_id());
    }

    // Outcome, diagnostics and error flags must agree with each other.
    let outcome = doc.outcome();
    stats.diagnostics = doc.diagnostics().len();
    stats.children_valid = doc.validate_children().is_ok();
    match outcome {
        ParseOutcome::Complete => {
            assert!(
                doc.diagnostics().is_empty(),
                "{label}: Complete carries no diagnostics"
            );
            assert!(!tree.has_errors(), "{label}: Complete carries no errors");
            assert_eq!(tree.error_count(), 0, "{label}: Complete error count");
        }
        ParseOutcome::Recovered | ParseOutcome::Failed => {
            assert!(
                !doc.diagnostics().is_empty(),
                "{label}: non-Complete outcome ({outcome:?}) carries diagnostics"
            );
        }
    }
    assert_eq!(
        tree.has_errors(),
        tree.error_count() > 0,
        "{label}: error flag agrees with error count"
    );

    let mut previous: Option<Range<usize>> = None;
    for diagnostic in doc.diagnostics() {
        let span = diagnostic.byte_span();
        assert!(
            span.start <= span.end && span.end <= source.len(),
            "{label}: diagnostic span {span:?} bounded"
        );
        assert!(
            source.is_char_boundary(span.start) && source.is_char_boundary(span.end),
            "{label}: diagnostic span {span:?} on char boundaries"
        );
        let points = diagnostic.point_range;
        assert_eq!(
            (points.start.row, points.start.column),
            independent_point_at(source, span.start),
            "{label}: diagnostic start {span:?}"
        );
        assert_eq!(
            (points.end.row, points.end.column),
            independent_point_at(source, span.end),
            "{label}: diagnostic end {span:?}"
        );
        for &related in &diagnostic.related_nodes {
            assert!(
                tree.node(related).is_some(),
                "{label}: diagnostic node {related:?}"
            );
        }
        if let Some(previous) = &previous {
            assert!(
                previous.start <= span.start,
                "{label}: diagnostics are ordered ({previous:?} then {span:?})"
            );
        }
        previous = Some(span);
    }

    stats
}

/// Canonical structural fingerprint built only from public document facts.
/// Includes node ids, identities, spans, points, parent/field links, flags and
/// ordered child ids, so a single differing fact changes the fingerprint.
pub fn document_fingerprint(doc: &AdzeDocument) -> String {
    let tree = doc.tree();
    let mut out = String::new();
    out.push_str(&format!(
        "outcome={:?};nodes={};edges={};root={:?};diags={:?};amb={:?}|",
        doc.outcome(),
        tree.node_count(),
        tree.edge_count(),
        tree.root_id(),
        doc.diagnostics()
            .iter()
            .map(|d| (d.byte_span(), d.found.clone(), d.expected.clone()))
            .collect::<Vec<_>>(),
        doc.ambiguities()
            .iter()
            .map(|a| (a.span.clone(), a.selected, a.selection_reason))
            .collect::<Vec<_>>(),
    ));
    for raw in 0..tree.node_count() {
        let id = NodeId::new(raw);
        let node = match tree.node(id) {
            Some(node) => node,
            None => {
                out.push_str(&format!("{raw}=<missing>|"));
                continue;
            }
        };
        let identity = node.identity();
        let span = node.byte_range();
        let points = node.point_range();
        out.push_str(&format!(
            "{raw}({:?},{:?},{:?};{span:?};{}:{}-{}:{};{:?},{:?},{:?},{:?},{:?};children=[",
            identity.visible_id(),
            identity.grammar_id(),
            identity.alias_symbol_id(),
            points.start.row,
            points.start.column,
            points.end.row,
            points.end.column,
            node.parent_id(),
            node.field_name(),
            node.is_extra(),
            node.is_error(),
            node.is_missing(),
        ));
        for child_index in 0..node.child_count() {
            let child = node.child(child_index).unwrap();
            out.push_str(&format!(
                "{}:{:?},",
                child.node_id().as_usize(),
                child.field_name()
            ));
        }
        out.push_str("])|");
    }
    out
}

/// Structural fingerprint for a streaming-driver subtree, including child edge
/// field ids. Symbol ids are language-local, so this is only compared within a
/// single language.
pub fn subtree_fingerprint(root: &Subtree) -> String {
    fn push(subtree: &Subtree, out: &mut String) {
        out.push('(');
        out.push_str(&format!(
            "{:?}[{:?}]{}",
            subtree.node.symbol_id,
            subtree.node.byte_range,
            if subtree.node.is_error { "E" } else { "" }
        ));
        for edge in &subtree.children {
            out.push_str(&format!("f{}", edge.field_id));
            push(&edge.subtree, out);
        }
        out.push(')');
    }
    let mut out = String::new();
    push(root, &mut out);
    out
}

/// Recursive fingerprint of a deterministic-engine parse tree.
pub fn parsed_node_fingerprint(root: &ParsedNode) -> String {
    fn push(node: &ParsedNode, out: &mut String) {
        out.push('(');
        out.push_str(&format!(
            "{}[{:?}:{}:{:?}:{:?}:{:?}{}{}{}]",
            node.symbol,
            node.field_id,
            node.is_named,
            (node.start_byte, node.end_byte),
            (node.start_point.row, node.start_point.column),
            (node.end_point.row, node.end_point.column),
            if node.is_extra { "X" } else { "" },
            if node.is_error { "E" } else { "" },
            if node.is_missing { "M" } else { "" },
        ));
        for child in &node.children {
            push(child, out);
        }
        out.push(')');
    }
    let mut out = String::new();
    push(root, &mut out);
    out
}

/// Print one receipt line per executed case. The lane's receipts are the test
/// output itself: command, seed and counts are recorded in the test body.
pub fn receipt_line(case: &str, stats: DocumentStats) {
    eprintln!(
        "w4-receipt case={case} nodes={} edges={} diagnostics={} zero_width={} fielded_edges={} aliased={} extras={} errors={} missing={}",
        stats.nodes,
        stats.edges,
        stats.diagnostics,
        stats.zero_width,
        stats.fielded_edges,
        stats.aliased_nodes,
        stats.extras,
        stats.errors,
        stats.missing,
    );
}
