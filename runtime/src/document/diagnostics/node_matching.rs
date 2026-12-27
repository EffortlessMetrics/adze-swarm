use super::*;

/// Document-local ids related to one diagnostic, derived from canonical
/// flat records.
///
/// Error-flagged nodes whose range touches the diagnostic win. Otherwise the
/// smallest covering node that contains an error is returned: a diagnostic
/// reported on a valid token (a trailing delimiter before a missing element)
/// then names the recovered construct holding both, not the clean token. Only
/// a tree without any covering error falls back to the smallest covering
/// node. Flat records are numbered in preorder, so ties keep the outermost
/// node and the selected ids match the historical numbering.
pub(in crate::document) fn attach_related_nodes(
    tree: &SyntaxTree,
    diagnostics: &mut [ParseDiagnostic],
) {
    // One scan per diagnostic is the cheapest choice for a handful. Input
    // with an error at every token needs both sides indexed once instead.
    if diagnostics.len() <= 4 {
        for diagnostic in diagnostics {
            diagnostic.related_nodes = related_nodes_for_diagnostic(tree, diagnostic);
        }
    } else {
        attach_related_nodes_indexed(tree, diagnostics);
    }
}

fn related_nodes_for_diagnostic(tree: &SyntaxTree, diagnostic: &ParseDiagnostic) -> Vec<NodeId> {
    let mut related_errors = Vec::new();
    // Smallest covering record, tracked separately for records that contain
    // an error and for all records.
    let mut best_with_error: Option<(NodeId, usize)> = None;
    let mut best: Option<(NodeId, usize)> = None;
    for (index, record) in tree.nodes.iter().enumerate() {
        let id = NodeId::new(index);
        if record.flags().is_error() && record_range_touches_diagnostic(record, diagnostic) {
            related_errors.push(id);
        } else if related_errors.is_empty() && record_covers_diagnostic(record, diagnostic) {
            let width = record.byte_range().len();
            if record.flags().has_error()
                && best_with_error.is_none_or(|(_, previous)| width < previous)
            {
                best_with_error = Some((id, width));
            }
            if best.is_none_or(|(_, previous)| width < previous) {
                best = Some((id, width));
            }
        }
    }
    if related_errors.is_empty()
        && let Some((id, _)) = best_with_error.or(best)
    {
        related_errors.push(id);
    }
    related_errors
}

/// Batch form of [`related_nodes_for_diagnostic`] with the same results.
fn attach_related_nodes_indexed(tree: &SyntaxTree, diagnostics: &mut [ParseDiagnostic]) {
    let errors = ErrorRanges::new(tree);
    let mut uncovered = Vec::new();
    for diagnostic in diagnostics {
        diagnostic.related_nodes = errors.touching(diagnostic);
        if diagnostic.related_nodes.is_empty() {
            uncovered.push(diagnostic);
        }
    }
    attach_smallest_covering(tree, uncovered);
}

/// Error records sorted by start byte, with the greatest end byte of every
/// subrange in an implicit binary tree.
struct ErrorRanges {
    /// `(start, end, node)` in start order.
    ranges: Vec<(usize, usize, NodeId)>,
    /// `max_end[i]` covers the children `2 * i` and `2 * i + 1`. Leaves
    /// begin at `leaves`.
    max_end: Vec<usize>,
    leaves: usize,
}

impl ErrorRanges {
    fn new(tree: &SyntaxTree) -> Self {
        let mut ranges: Vec<_> = tree
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, record)| record.flags().is_error())
            .map(|(index, record)| {
                let range = record.byte_range();
                (range.start, range.end, NodeId::new(index))
            })
            .collect();
        ranges.sort_unstable_by_key(|(start, _, id)| (*start, id.as_usize()));
        let leaves = ranges.len().next_power_of_two();
        let mut max_end = vec![0; leaves * 2];
        for (slot, (_, end, _)) in max_end.iter_mut().skip(leaves).zip(&ranges) {
            *slot = *end;
        }
        for index in (1..leaves).rev() {
            let children = max_end.iter().skip(index * 2).take(2);
            let greatest = children.copied().max().unwrap_or(0);
            if let Some(slot) = max_end.get_mut(index) {
                *slot = greatest;
            }
        }
        Self {
            ranges,
            max_end,
            leaves,
        }
    }

    /// Ids for which [`record_range_touches_diagnostic`] holds, ascending.
    fn touching(&self, diagnostic: &ParseDiagnostic) -> Vec<NodeId> {
        // Both forms of the overlap test bound the start from above and the
        // end from below.
        let (last_start, first_end) = if diagnostic.start_byte == diagnostic.end_byte {
            (diagnostic.start_byte, diagnostic.start_byte)
        } else if let Some(last) = diagnostic.end_byte.checked_sub(1) {
            (last, diagnostic.start_byte.saturating_add(1))
        } else {
            return Vec::new();
        };
        let limit = self
            .ranges
            .partition_point(|(start, _, _)| *start <= last_start);
        let mut found = Vec::new();
        // Each entry is a tree index, its first leaf and its leaf count.
        let mut pending = vec![(1, 0, self.leaves)];
        while let Some((index, first, width)) = pending.pop() {
            if first >= limit || self.max_end.get(index).is_none_or(|end| *end < first_end) {
                continue;
            }
            if width == 1 {
                found.extend(self.ranges.get(first).map(|(_, _, id)| *id));
            } else {
                let half = width / 2;
                pending.push((index * 2 + 1, first + half, half));
                pending.push((index * 2, first, half));
            }
        }
        found.sort_unstable_by_key(|id| id.as_usize());
        found
    }
}

/// Resolve the diagnostics that touch no error record. Sweep both sides by
/// start byte and keep the narrowest record seen for each end byte.
fn attach_smallest_covering(tree: &SyntaxTree, mut wanted: Vec<&mut ParseDiagnostic>) {
    if wanted.is_empty() {
        return;
    }
    let mut records: Vec<_> = tree.nodes.iter().enumerate().collect();
    records.sort_by_key(|(_, record)| record.byte_range().start);
    wanted.sort_by_key(|diagnostic| diagnostic.start_byte);
    let mut ends: Vec<_> = tree.nodes.iter().map(|r| r.byte_range().end).collect();
    ends.sort_unstable();
    ends.dedup();

    let mut any = NarrowestByEnd::new(ends.len());
    let mut with_error = NarrowestByEnd::new(ends.len());
    let mut records = records.into_iter().peekable();
    for diagnostic in wanted {
        while let Some((node, record)) =
            records.next_if(|(_, record)| record.byte_range().start <= diagnostic.start_byte)
        {
            let range = record.byte_range();
            let end = ends.partition_point(|end| *end < range.end);
            any.insert(end, (range.len(), node));
            if record.flags().has_error() {
                with_error.insert(end, (range.len(), node));
            }
        }
        let end = ends.partition_point(|end| *end < diagnostic.end_byte);
        if let Some((_, node)) = with_error.ending_from(end).or_else(|| any.ending_from(end)) {
            diagnostic.related_nodes.push(NodeId::new(node));
        }
    }
}

/// Fenwick tree over descending end positions. It answers "the narrowest
/// record ending at or after this position", with the lowest id on a tie.
struct NarrowestByEnd(Vec<Option<(usize, usize)>>);

impl NarrowestByEnd {
    fn new(ends: usize) -> Self {
        Self(vec![None; ends + 1])
    }

    fn insert(&mut self, end: usize, width_and_node: (usize, usize)) {
        let mut slot = self.0.len() - 1 - end;
        while let Some(best) = self.0.get_mut(slot) {
            if best.is_none_or(|previous| width_and_node < previous) {
                *best = Some(width_and_node);
            }
            slot += slot & slot.wrapping_neg();
        }
    }

    fn ending_from(&self, end: usize) -> Option<(usize, usize)> {
        let mut slot = self.0.len() - 1 - end;
        let mut best = None;
        while slot > 0 {
            let stored = self.0.get(slot).copied().flatten();
            best = [best, stored].into_iter().flatten().min();
            slot &= slot - 1;
        }
        best
    }
}

pub(in crate::document) fn is_error_parse_node(node: &ParseNode) -> bool {
    // Symbol 0 is the document error identity, for leaves and for error
    // nodes that still carry recovered children (#875/#898).
    node.symbol.0 == 0
}

fn record_range_touches_diagnostic(record: &NodeRecord, diagnostic: &ParseDiagnostic) -> bool {
    let range = record.byte_range();
    if diagnostic.start_byte == diagnostic.end_byte {
        range.start <= diagnostic.start_byte && diagnostic.start_byte <= range.end
    } else {
        range.start < diagnostic.end_byte && diagnostic.start_byte < range.end
    }
}

fn record_covers_diagnostic(record: &NodeRecord, diagnostic: &ParseDiagnostic) -> bool {
    let range = record.byte_range();
    if diagnostic.start_byte == diagnostic.end_byte {
        range.start <= diagnostic.start_byte && diagnostic.start_byte <= range.end
    } else {
        range.start <= diagnostic.start_byte && diagnostic.end_byte <= range.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tree_builder::build_flat_tree;

    fn flat_language() -> LanguageMetadata {
        LanguageMetadata {
            name: "related-nodes-test".to_string(),
            symbols: Vec::new(),
            fields: Vec::new(),
            field_semantics: Default::default(),
            child_semantics: Default::default(),
            subtypes: Default::default(),
            field_schema_availability: crate::document::FieldSchemaAvailability::Unavailable,
        }
    }

    fn leaf(symbol: u16, start: usize, end: usize) -> ParseNode {
        ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: start,
            end_byte: end,
            field_name: None,
            alias_symbol_id: None,
            children: Vec::new(),
        }
    }

    fn diagnostic_for(start: usize, end: usize) -> ParseDiagnostic {
        ParseDiagnostic {
            start_byte: start,
            end_byte: end,
            point_range: PointRange::default(),
            found: None,
            expected: Vec::new(),
            related_nodes: Vec::new(),
            message: String::new(),
        }
    }

    #[test]
    fn test_related_nodes_prefers_error_records_touching_the_diagnostic() {
        // root(0..8) > clean(0..3), errors(3..5, 5..8); diagnostic touches
        // only the second error span.
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 8,
            field_name: None,
            alias_symbol_id: None,
            children: vec![leaf(1, 0, 3), leaf(0, 3, 5), leaf(0, 5, 8)],
        };
        let language = flat_language();
        let tree = build_flat_tree(&root, "12345678", &language, 1);

        let diagnostic = diagnostic_for(6, 7);
        assert_eq!(
            related_nodes_for_diagnostic(&tree, &diagnostic),
            vec![NodeId::new(3)],
            "only the touching error record is related"
        );
    }

    #[test]
    fn test_related_nodes_falls_back_to_smallest_covering_record() {
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 8,
            field_name: None,
            alias_symbol_id: None,
            children: vec![leaf(1, 0, 3), leaf(1, 3, 8)],
        };
        let language = flat_language();
        let tree = build_flat_tree(&root, "12345678", &language, 0);

        let diagnostic = diagnostic_for(4, 5);
        assert_eq!(
            related_nodes_for_diagnostic(&tree, &diagnostic),
            vec![NodeId::new(2)],
            "smallest covering record wins when nothing is an error"
        );
    }

    #[test]
    fn test_related_nodes_prefers_covering_record_that_contains_the_error() {
        // list(0..3) > [item(0..1), tail(1..3) > [comma(1..2), missing(3..3)]].
        // A diagnostic presented on the valid comma touches no error record;
        // it must name the recovered tail, not the clean comma token.
        let tail = ParseNode {
            symbol: SymbolId(2),
            symbol_id: SymbolId(2),
            start_byte: 1,
            end_byte: 3,
            field_name: None,
            alias_symbol_id: None,
            children: vec![leaf(3, 1, 2), leaf(0, 3, 3)],
        };
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 3,
            field_name: None,
            alias_symbol_id: None,
            children: vec![leaf(1, 0, 1), tail],
        };
        let language = flat_language();
        let tree = build_flat_tree(&root, "a, ", &language, 1);
        assert!(!tree.nodes[3].flags().has_error(), "the comma is clean");

        let related = related_nodes_for_diagnostic(&tree, &diagnostic_for(1, 2));
        assert_eq!(related, vec![NodeId::new(2)], "smallest covering error");
        assert!(tree.nodes[2].flags().has_error());
    }

    /// Ranges in every relation to each other, including crossing, reversed
    /// and zero-width spans that a parser should not produce.
    #[test]
    fn test_indexed_related_nodes_match_the_scan() {
        let mut state = 0x2545_f491_u32;
        let mut next = |bound: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % bound
        };
        let source = "x".repeat(24);
        let (mut touched, mut covered) = (0, 0);
        for round in 0..400 {
            let mut root = leaf(1, 0, 24);
            for _ in 0..next(24) {
                // Keep some rounds free of errors to reach the fallback.
                let symbol = if round % 3 == 0 { 1 } else { next(4) as u16 };
                let mut node = leaf(symbol, next(25), next(25));
                node.children = vec![leaf(next(8) as u16, next(25), next(25))];
                root.children.push(node);
            }
            let tree = build_flat_tree(&root, &source, &flat_language(), 1);
            let mut diagnostics: Vec<_> = (0..12)
                .map(|_| diagnostic_for(next(25), next(25)))
                .collect();
            attach_related_nodes_indexed(&tree, &mut diagnostics);
            for diagnostic in &diagnostics {
                let expected = related_nodes_for_diagnostic(&tree, diagnostic);
                assert_eq!(diagnostic.related_nodes, expected, "{diagnostic:?}");
                match expected.first() {
                    Some(id) if tree.nodes[id.as_usize()].flags().is_error() => touched += 1,
                    Some(_) => covered += 1,
                    None => {}
                }
            }
        }
        assert!(touched > 500 && covered > 100, "{touched} {covered}");
    }
}
