//! Build preorder node records and contiguous outgoing edges without recursion.

use super::source_nodes::{SourceNode, SourceNodes};
use super::source_position::SourceLineIndex;
use super::*;
use std::collections::HashMap;

impl NodeFlags {
    /// Classify a selected node before the postorder propagation of child errors.
    fn from_source_node(
        language: &LanguageMetadata,
        node: &SourceNode,
        root_has_errors: bool,
    ) -> Self {
        let kind = language.display_kind(node.symbol_id, node.alias_symbol_id);
        let error = node.is_error;
        // An alias shows a node even under the name of a hidden rule. Such a
        // name begins with `_`.
        let hidden_alias =
            node.alias_symbol_id.is_some() && kind.is_some_and(|kind| !kind.is_visible());
        Self {
            named: hidden_alias || kind.is_some_and(NodeKind::is_named),
            visible: hidden_alias || kind.is_some_and(NodeKind::is_visible),
            extra: (node.is_extra).unwrap_or_else(|| kind.is_some_and(NodeKind::is_extra)),
            // A discarded part keeps its own structure inside the error.
            terminal: kind.is_some_and(NodeKind::is_terminal) && (!error || node.is_leaf()),
            supertype: kind.is_some_and(NodeKind::is_supertype),
            error,
            missing: error && node.bytes.start == node.bytes.end,
            has_error: error || root_has_errors,
        }
    }
}

pub(super) fn build_flat_tree(
    root: &ParseNode,
    source: &str,
    language: &LanguageMetadata,
    error_count: usize,
) -> SyntaxTree {
    build_from_index(
        &SourceNodes::from_parse_node(root),
        &SourceLineIndex::new(source),
        language,
        error_count,
    )
}

pub(super) fn build_vector_tree(
    source: &mut SourceNodes<'_>,
    positions: &SourceLineIndex,
    language: &LanguageMetadata,
    program: &crate::generated_schema::GeneratedFieldProjectionV1,
) -> SyntaxTree {
    let (vectors, node_count) = vector_fields::prepare(source, program, language, positions);
    let mut tree = build_nodes(source, node_count, positions, language, 0);
    tree.vectors = vectors;
    tree
}

pub(super) fn build_from_index(
    source: &SourceNodes<'_>,
    positions: &SourceLineIndex,
    language: &LanguageMetadata,
    error_count: usize,
) -> SyntaxTree {
    build_nodes(source, source.len(), positions, language, error_count)
}

/// `node_count` is the number of rows below the root, including it. The
/// document keeps these tables, so they should not reserve room for others.
fn build_nodes(
    source: &SourceNodes<'_>,
    node_count: usize,
    positions: &SourceLineIndex,
    language: &LanguageMetadata,
    error_count: usize,
) -> SyntaxTree {
    // Keep the first occurrence, just like LanguageMetadata::field_id_for_name.
    let mut fields = HashMap::with_capacity(language.fields.len());
    for (field, id) in language
        .fields
        .iter()
        .zip((1..=u16::MAX).filter_map(FieldId::new))
    {
        fields.entry(field.as_str()).or_insert(id);
    }

    let field_ids: Vec<_> = source
        .field_names()
        .iter()
        .map(|name| fields.get(name).copied())
        .collect();

    let mut nodes = Vec::with_capacity(node_count);
    let mut edges: Vec<EdgeRecord> = Vec::with_capacity(node_count.saturating_sub(1));
    let mut links = Vec::with_capacity(node_count);
    // Rows to add, each with the place of its incoming edge plus one.
    let mut pending = vec![(source.root(), 0usize)];
    let mut line = 0;
    while let Some((row, incoming)) = pending.pop() {
        #[cfg(test)]
        PREORDER_VISITS.with(|visits| visits.set(visits.get().saturating_add(1)));

        let Some(node) = source.node(row) else {
            continue;
        };
        let children = source.children(row);
        let id = NodeId::new(nodes.len());
        if let Some(edge) = incoming.checked_sub(1).and_then(|at| edges.get_mut(at)) {
            edge.child_id = id.into();
        }
        let visible_id = node.alias_symbol_id.unwrap_or(node.symbol_id);
        nodes.push(NodeRecord {
            visible_id,
            grammar_id: node.symbol_id,
            byte_range: node.bytes.clone(),
            point_range: positions.point_range_near(node.bytes.clone(), &mut line),
            edge_range: EdgeRange::new(edges.len(), children.len()),
            alias_symbol_id: node.alias_symbol_id,
            flags: NodeFlags::from_source_node(language, node, incoming == 0 && error_count > 0),
        });
        links.push(NodeLinks {
            incoming: Short::new(incoming),
            subtree_end: Short::new(nodes.len()),
        });

        // Allocate each parent's edges together. The child fills in its own
        // preorder id on arrival, after all preceding subtrees have finished.
        let base = pending.len();
        for (child_index, &child) in children.iter().enumerate() {
            let field_id = source
                .node(child)
                .and_then(|child| child.field)
                .and_then(|field| field_ids.get(field as usize).copied().flatten());
            edges.push(EdgeRecord {
                parent_id: id.into(),
                child_id: Short(0), // the root is never an edge target
                child_index: Short::new(child_index),
                field_id,
                unresolved_field_name: field_id
                    .is_none()
                    .then(|| source.field_name(child))
                    .flatten()
                    .map(|name| Box::new(Box::from(name))),
            });
            pending.push((child, edges.len()));
        }
        pending[base..].reverse();
        if crate::parse_stop::requested() {
            // Nobody gets to see the tree, so the root is enough.
            nodes.truncate(1);
            for root in &mut nodes {
                root.edge_range = EdgeRange::new(0, 0);
            }
            return SyntaxTree {
                root_id: NodeId::new(0),
                nodes,
                edges: Vec::new(),
                links: vec![NodeLinks {
                    incoming: Short(0),
                    subtree_end: Short(1),
                }],
                vectors: Default::default(),
            };
        }
    }

    // Outgoing edges follow incoming edges, so each child is complete
    // before it contributes to its parent in this reverse pass.
    for edge in edges.iter().rev() {
        let parent = edge.parent_id.get();
        let child = edge.child_id.get();
        let end = links[parent].subtree_end.0.max(links[child].subtree_end.0);
        links[parent].subtree_end = Short(end);
        nodes[parent].flags.has_error |= nodes[child].flags.has_error;
    }
    debug_assert_eq!(nodes.len(), node_count);
    let tree = SyntaxTree {
        root_id: NodeId::new(0),
        nodes,
        edges,
        links,
        vectors: Default::default(),
    };
    debug_assert_eq!(tree.validate(), Ok(()));
    tree
}

#[cfg(test)]
std::thread_local! {
    static PREORDER_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    mod phases;
    use super::*;
    use crate::document::source_position::index_build_stats;

    fn test_language() -> LanguageMetadata {
        test_language_with_fields(&[])
    }

    fn test_language_with_fields(fields: &[&str]) -> LanguageMetadata {
        LanguageMetadata {
            name: "index-test".to_string(),
            symbols: Vec::new(),
            fields: fields.iter().map(ToString::to_string).collect(),
            field_semantics: Default::default(),
            child_semantics: Default::default(),
            alias_kinds: Default::default(),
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

    #[test]
    fn test_unknown_alias_retains_its_id_and_inherits_grammar_flags() {
        let mut language = test_language();
        language.symbols.push(NodeKind {
            symbol_id: SymbolId(1),
            name: "word".into(),
            is_visible: true,
            is_named: true,
            is_supertype: false,
            is_terminal: true,
            is_extra: false,
        });
        let mut node = leaf(1, 0, 1);
        node.alias_symbol_id = Some(SymbolId(65_000));
        let tree = build_flat_tree(&node, "x", &language, 0);
        let record = &tree.nodes[0];
        assert_eq!(record.visible_id(), SymbolId(65_000));
        assert_eq!(record.grammar_id(), SymbolId(1));
        assert!(record.flags.is_named());
        assert!(record.flags.is_visible());
        assert!(record.flags.is_terminal());
    }

    #[test]
    fn test_node_records_many_nodes_index_source_once() {
        let source = "a\n".repeat(64);
        let children = (0..64)
            .map(|row| ParseNode {
                symbol: SymbolId(1),
                symbol_id: SymbolId(1),
                start_byte: row * 2,
                end_byte: row * 2 + 1,
                field_name: None,
                alias_symbol_id: None,
                children: Vec::new(),
            })
            .collect();
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children,
        };
        let language = test_language();
        let before = index_build_stats();
        let records = build_flat_tree(&root, &source, &language, 0).nodes;
        let after = index_build_stats();
        assert_eq!(after.0 - before.0, 1, "one index per record-building call");
        assert_eq!(
            after.1 - before.1,
            source.len(),
            "one visit per source byte"
        );
        assert_eq!(records.len(), 65);
        for (row, record) in records.iter().skip(1).enumerate() {
            assert_eq!(
                record.point_range(),
                PointRange {
                    start: DocumentPoint {
                        row: row as u32,
                        column: 0,
                    },
                    end: DocumentPoint {
                        row: row as u32,
                        column: 1,
                    },
                }
            );
        }
    }

    #[test]
    fn test_flat_builder_visits_each_node_once() {
        let source = "a\n".repeat(32);
        let children = (0..32).map(|row| leaf(1, row * 2, row * 2 + 1)).collect();
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children,
        };
        let language = test_language();
        let before = PREORDER_VISITS.get();
        let built = build_flat_tree(&root, &source, &language, 0);
        let after = PREORDER_VISITS.get();
        assert_eq!(built.nodes.len(), 33);
        assert_eq!(
            after - before,
            33,
            "explicit preorder pass must visit every node exactly once"
        );
    }

    #[test]
    fn test_flat_builder_wide_tree_preserves_facts_in_order() {
        let width = if cfg!(miri) { 128 } else { 8_192 };
        let mut source = String::new();
        let mut field_names: Vec<String> = Vec::new();
        let mut children = Vec::with_capacity(width);
        for index in 0..width {
            source.push('a');
            source.push('\n');
            let mut child = leaf(1, index * 2, index * 2 + 1);
            if index % 3 == 0 {
                child.field_name = Some(format!("field{index}"));
                field_names.push(format!("field{index}"));
            }
            if index % 5 == 0 {
                child.alias_symbol_id = Some(SymbolId(7));
            }
            children.push(child);
        }
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children,
        };
        let field_refs: Vec<&str> = field_names.iter().map(String::as_str).collect();
        let language = test_language_with_fields(&field_refs);
        let built = build_flat_tree(&root, &source, &language, 0);

        assert_eq!(built.nodes.len(), width + 1);
        assert_eq!(built.edges.len(), width);
        assert_eq!(built.links.len(), width + 1);
        assert_eq!(built.parent_id(NodeId::new(0)), None);
        // Root owns one contiguous edge range covering every child in order.
        assert_eq!(
            built.nodes[0].edge_range(),
            EdgeRange::new(0, width),
            "root edge range must be contiguous in child order"
        );
        for (offset, edge) in built.edges.iter().enumerate() {
            assert_eq!(edge.parent_id(), NodeId::new(0));
            assert_eq!(edge.child_id(), NodeId::new(offset + 1));
            assert_eq!(edge.child_index(), offset);
        }
        for node_id in 1..=width {
            let child = NodeId::new(node_id);
            assert_eq!(
                built.parent_id(child),
                Some(NodeId::new(0)),
                "node {node_id}"
            );
            assert_eq!(
                built.parent_edge_record(child),
                Some(&built.edges[node_id - 1])
            );
            assert_eq!(built.subtree_range(child), Some(node_id..node_id + 1));
        }
        // Fields survive the flat pass and map to the language field table;
        // aliases survive untouched.
        let mut field_position = 0usize;
        for index in 0..width {
            let record = &built.nodes[index + 1];
            assert_eq!(record.byte_range(), index * 2..index * 2 + 1);
            if index % 3 == 0 {
                field_position += 1;
                assert_eq!(
                    built.edges[index].field_id(),
                    FieldId::new(field_position as u16),
                    "field at child {index}"
                );
            } else {
                assert_eq!(built.edges[index].field_id(), None, "child {index}");
            }
            assert_eq!(
                record.alias_symbol_id(),
                (index % 5 == 0).then_some(SymbolId(7)),
                "alias at child {index}"
            );
        }
        assert!(!built.nodes[0].flags().has_error());
    }

    #[test]
    fn test_flat_builder_deep_chain_without_recursion() {
        // A single-child chain built bottom-up with a loop, so even the test
        // setup/teardown never recurses through tree depth.
        const DEPTH: usize = if cfg!(miri) { 200 } else { 4_000 };
        let mut current = leaf(1, 0, 1);
        for _ in 1..DEPTH {
            current = ParseNode {
                symbol: SymbolId(1),
                symbol_id: SymbolId(1),
                start_byte: 0,
                end_byte: 1,
                field_name: None,
                alias_symbol_id: None,
                children: vec![current],
            };
        }
        let source = "x".to_string();
        let language = test_language();
        let built = build_flat_tree(&current, &source, &language, 0);

        assert_eq!(built.nodes.len(), DEPTH);
        assert_eq!(built.edges.len(), DEPTH - 1);
        assert_eq!(built.links.len(), DEPTH);
        for id in 0..DEPTH {
            let record = &built.nodes[id];
            if id + 1 < DEPTH {
                assert_eq!(record.edge_range(), EdgeRange::new(id, 1), "node {id}");
                assert_eq!(built.parent_id(NodeId::new(id + 1)), Some(NodeId::new(id)));
                assert_eq!(built.subtree_range(NodeId::new(id)), Some(id..DEPTH));
                assert_eq!(built.edges[id].child_id(), NodeId::new(id + 1));
            } else {
                assert!(record.edge_range().is_empty(), "deep leaf");
            }
        }
        assert!(!built.nodes[0].flags().has_error());
    }

    #[test]
    fn test_flat_builder_propagates_error_flags_bottom_up() {
        // Error leaf at the bottom of a chain: every ancestor must report
        // has_error while the clean sibling subtree stays clean.
        let mut error_leaf = leaf(1, 0, 0);
        error_leaf.symbol = SymbolId(0);
        error_leaf.symbol_id = SymbolId(0);
        let error_branch = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 0,
            field_name: None,
            alias_symbol_id: None,
            children: vec![error_leaf],
        };
        let clean_branch = leaf(1, 0, 1);
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
            children: vec![error_branch, clean_branch],
        };
        let language = test_language();
        let built = build_flat_tree(&root, "x", &language, 0);

        assert_eq!(built.nodes.len(), 4);
        assert!(built.nodes[2].flags().is_error(), "error leaf");
        assert!(built.nodes[2].flags().is_missing(), "zero-width error");
        assert!(built.nodes[1].flags().has_error(), "error ancestor");
        assert!(built.nodes[0].flags().has_error(), "root");
        assert!(!built.nodes[3].flags().has_error(), "clean sibling");
        assert!(built.nodes[0].flags().has_error(), "flat root flag");
    }

    // The oracle walks the original, bounded tree directly and never reads
    // the builder's work list, links or child offsets to derive expectations.
    fn verify_preorder(input: &ParseNode, tree: &SyntaxTree, index: usize) -> (usize, bool) {
        let id = NodeId::new(index);
        let record = tree.node_record(id).unwrap();
        assert_eq!(record.grammar_id(), input.symbol_id);
        assert_eq!(record.alias_symbol_id(), input.alias_symbol_id);
        assert_eq!(record.edge_range().len(), input.children.len());
        let mut next = index + 1;
        let mut has_error = input.symbol_id == SymbolId(0);
        let mut previous = None;
        for (slot, child) in input.children.iter().enumerate() {
            let expected = NodeId::new(next);
            assert_eq!(tree.child_id(id, slot), Some(expected));
            assert_eq!(tree.parent_id(expected), Some(id));
            assert_eq!(tree.prev_sibling_id(expected), previous);
            if let Some(prev) = previous {
                assert_eq!(tree.next_sibling_id(prev), Some(expected));
            }
            previous = Some(expected);
            let (end, error) = verify_preorder(child, tree, next);
            next = end;
            has_error |= error;
        }
        if let Some(last) = previous {
            assert_eq!(tree.next_sibling_id(last), None);
        }
        assert_eq!(tree.subtree_range(id), Some(index..next));
        assert_eq!(record.flags().has_error(), has_error);
        (next, has_error)
    }

    proptest::proptest! {
        #![proptest_config(if cfg!(miri) {
            proptest::test_runner::Config::with_cases(4)
        } else {
            proptest::test_runner::Config::default()
        })]
        #[test]
        fn test_flat_tree_matches_recursive_oracle_on_mixed_shapes(
            choices in proptest::collection::vec((0usize..128, 0u16..9, proptest::bool::ANY), 0..128)
        ) {
            // Build a tree by assigning each child to an earlier parent.
            // Identical source positions cannot be used to identify nodes.
            let mut nodes = vec![leaf(1, 0, 0)];
            for &(_, symbol, alias) in &choices {
                let mut node = leaf(symbol, 0, 0);
                node.alias_symbol_id = alias.then_some(SymbolId(9));
                nodes.push(node);
            }
            for (parent, _, _) in choices.into_iter().rev() {
                let child = nodes.pop().unwrap();
                let parent = parent % nodes.len();
                nodes[parent].children.push(child);
            }
            let root = nodes.pop().unwrap();
            let tree = build_flat_tree(&root, "", &test_language(), 0);
            assert_eq!(tree.validate(), Ok(()));
            assert_eq!(verify_preorder(&root, &tree, 0).0, tree.node_count());
        }
    }
}
