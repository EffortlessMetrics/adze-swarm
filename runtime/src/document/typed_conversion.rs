//! Conversion helpers from document nodes back into generated pure-parser nodes.

use super::*;
use std::ffi::CStr;

/// Resolve a single inline Vec alternative before enum extraction strips
/// optional wrappers. Only the co-generated revision-5 production can
/// authorize a list. A hidden name, empty node or matching arity cannot.
#[doc(hidden)]
pub fn selected_vector<'tree>(
    mut node: &'tree crate::pure_parser::ParsedNode,
    descriptor: &crate::generated_schema::GeneratedLanguageDescriptorV2,
    owner_name: &str,
) -> Option<(
    &'static str,
    &'static str,
    &'tree crate::pure_parser::ParsedNode,
)> {
    use crate::pure_parser::ParsedNode;
    fn single_child(node: &ParsedNode) -> Option<&ParsedNode> {
        let mut children = node.children.iter().filter(|child| !child.is_extra);
        let first = children.next()?;
        children.next().is_none().then_some(first)
    }
    let projection = descriptor.field_projection?;
    let language = descriptor.language;
    if projection.projection_revision != adze_tablegen::field_projection::VECTOR_PROJECTION_REVISION
        || !std::ptr::eq(language, projection.language)
        || !std::ptr::eq(language, descriptor.field_schema.language)
    {
        return None;
    }
    let symbols = descriptor.field_schema.public_symbols;
    let public = |node: &ParsedNode| {
        (node.language == Some(std::ptr::from_ref(language)))
            .then(|| symbols.get(usize::from(node.symbol)).copied())
            .flatten()
    };
    while node.kind() != owner_name {
        if node.kind() != "source_file" && !node.kind().starts_with('_') {
            return None;
        }
        node = single_child(node)?;
    }
    let owner = public(node)?;
    let programs = projection.owners.iter().find(|p| p.owner == owner)?;
    let selected = single_child(node)?;
    let symbol = public(selected)?;
    let label = selected.field_name()?;
    let mut matches = programs.alternatives.iter().filter_map(|rule| {
        let ([slot], [field]) = (rule.rhs, rule.fields) else {
            return None;
        };
        let entry = field.repeat?.entry;
        field.transparent?;
        if field.name != label
            || field.position != 0
            || *slot != field.optional.map_or(entry, |o| o.helper)
        {
            return None;
        }
        let list = if symbol == entry {
            selected
        } else if symbol == field.optional?.helper {
            // A direct GLR tree retains the optional around the entry.
            // The selected document restores the entry for a present list.
            if selected.children.iter().all(|n| n.is_extra) {
                selected
            } else {
                let inner = single_child(selected)?;
                (public(inner)? == entry).then_some(inner)?
            }
        } else {
            return None;
        };
        Some((entry, field.name, list))
    });
    let (entry, name, list) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let column = symbols.iter().position(|&id| id == entry)?;
    Some((
        symbol_name(language, u16::try_from(column).ok()?)?,
        name,
        list,
    ))
}

/// Materialize one flat-record subtree as generated pure-parser nodes.
///
/// Children follow their parent in preorder, so reverse traversal can move
/// complete children off a stack in source order. Reuse the stored points.
/// Invalid or inconsistent links return `None` without following a cycle.
pub(super) fn flat_subtree_to_parsed_node(
    tree: &SyntaxTree,
    language: &LanguageMetadata,
    parsed_language: &crate::pure_parser::TSLanguage,
    root_id: NodeId,
) -> Option<crate::pure_parser::ParsedNode> {
    let subtree = tree.subtree_range(root_id)?;
    if tree.links.first()?.incoming.is_some() || tree.root_id() != NodeId::new(0) {
        return None;
    }
    let mut completed: Vec<(NodeId, crate::pure_parser::ParsedNode)> = Vec::new();
    let end = subtree.end;
    for index in subtree.rev() {
        let node_id = NodeId::new(index);
        let record = tree.node_record(node_id)?;
        let range = record.byte_range();
        if record.edge_range().len() > completed.len() {
            return None;
        }
        let mut children = Vec::with_capacity(record.edge_range().len());
        for child_index in 0..record.edge_range().len() {
            let (child_id, child) = completed.pop()?;
            if tree.child_id(node_id, child_index)? != child_id {
                return None;
            }
            children.push(child);
        }
        if let Some(Some(selection)) = tree.vectors.get(&node_id) {
            // Typed extraction consumes one slot per Rust field. Rebuild
            // only that slot from the selected concrete elements, without
            // replaying input or feeding separators into leaf transforms.
            for group in selection.groups.iter().rev() {
                let field = field_id_for_name(parsed_language, group.field)?;
                let element = field_id_for_name(parsed_language, group.element)?;
                let symbol = table_symbol_for_public_id(parsed_language, group.symbol);
                let (is_named, is_extra) = symbol_flags(parsed_language, symbol);
                if group.children.end > children.len() {
                    return None;
                }
                let mut moved: Vec<_> = children.drain(group.children.clone()).collect();
                // The span of a list is read from its last child, so a final
                // separator stays. Extraction skips it by its missing label.
                let separator = if group.trailing {
                    let last = moved.iter().rposition(|child| !child.is_extra)?;
                    Some(moved.remove(last))
                } else {
                    None
                };
                let items = moved
                    .into_iter()
                    .filter(|child| child.field_id == Some(field))
                    .map(|mut child| {
                        child.field_id = Some(element);
                        child
                    })
                    .chain(separator)
                    .collect();
                let point = |p: DocumentPoint| crate::pure_parser::Point {
                    row: p.row,
                    column: p.column,
                };
                children.insert(
                    group.children.start,
                    crate::pure_parser::ParsedNode {
                        symbol,
                        children: items,
                        start_byte: group.bytes.start,
                        end_byte: group.bytes.end,
                        start_point: point(group.points.start),
                        end_point: point(group.points.end),
                        is_named,
                        is_extra,
                        is_error: false,
                        is_missing: false,
                        field_id: group.labelled.then_some(field),
                        display_alias: None,
                        language: Some(parsed_language as *const _),
                        reuse: None,
                    },
                );
            }
        }

        // The next unconsumed node is the following sibling of this
        // subtree or of an ancestor. Its preorder id bounds this subtree.
        let next = completed.last().map_or(end, |(id, _)| id.as_usize());
        if tree.subtree_range(node_id)?.end != next {
            return None;
        }
        let field = if node_id == tree.root_id() {
            None
        } else {
            tree.parent_edge_record(node_id)?.field_id()
        };
        let symbol = table_symbol_for_public_id(parsed_language, record.grammar_id());
        let (is_named, is_extra) = symbol_flags(parsed_language, symbol);
        let PointRange {
            start: start_point,
            end: end_point,
        } = record.point_range();
        completed.push((
            node_id,
            crate::pure_parser::ParsedNode {
                symbol,
                children,
                start_byte: range.start,
                end_byte: range.end,
                start_point: crate::pure_parser::Point {
                    row: start_point.row,
                    column: start_point.column,
                },
                end_point: crate::pure_parser::Point {
                    row: end_point.row,
                    column: end_point.column,
                },
                is_extra,
                is_error: record.flags().is_error()
                    || symbol_name(parsed_language, symbol) == Some("ERROR"),
                is_missing: record.flags().is_missing(),
                is_named,
                field_id: field.and_then(|id| {
                    language
                        .field_name_for_id(id.get())
                        .and_then(|name| field_id_for_name(parsed_language, name))
                }),
                display_alias: None,
                language: Some(parsed_language as *const _),
                reuse: None,
            },
        ));
    }
    let (id, node) = completed.pop()?;
    (id == root_id && completed.is_empty()).then_some(node)
}

fn table_symbol_for_public_id(
    language: &crate::pure_parser::TSLanguage,
    public_symbol: SymbolId,
) -> crate::pure_parser::TSSymbol {
    if !language.public_symbol_map.is_null() {
        // SAFETY: `public_symbol_map` has one entry per generated table symbol.
        let public_symbols = unsafe {
            std::slice::from_raw_parts(language.public_symbol_map, language.symbol_count as usize)
        };
        if let Some(index) = public_symbols
            .iter()
            .position(|candidate| *candidate == public_symbol.0)
        {
            return index as crate::pure_parser::TSSymbol;
        }
    }

    public_symbol.0
}

fn symbol_flags(
    language: &crate::pure_parser::TSLanguage,
    symbol: crate::pure_parser::TSSymbol,
) -> (bool, bool) {
    if language.symbol_metadata.is_null() || u32::from(symbol) >= language.symbol_count {
        return (true, false);
    }

    // SAFETY: `symbol` is bounds-checked above, and `symbol_metadata` has one
    // entry per generated table symbol.
    let metadata = unsafe { *language.symbol_metadata.add(usize::from(symbol)) };
    let is_named = (metadata & 0x02) != 0;
    let is_extra = (metadata & 0x04) != 0;
    (is_named, is_extra)
}

fn field_id_for_name(language: &crate::pure_parser::TSLanguage, field_name: &str) -> Option<u16> {
    if language.field_count == 0 || language.field_names.is_null() {
        return None;
    }

    // SAFETY: `field_names` points to a static array of `field_count` C string
    // pointers generated with the language table.
    let field_names =
        unsafe { std::slice::from_raw_parts(language.field_names, language.field_count as usize) };
    field_names
        .iter()
        .enumerate()
        .find_map(|(index, name_ptr)| {
            c_str_to_str(*name_ptr)
                .filter(|candidate| *candidate == field_name)
                .map(|_| index as u16)
        })
}

fn symbol_name(
    language: &crate::pure_parser::TSLanguage,
    symbol: crate::pure_parser::TSSymbol,
) -> Option<&'static str> {
    if language.symbol_names.is_null() || u32::from(symbol) >= language.symbol_count {
        return None;
    }

    // SAFETY: `symbol` is bounds-checked above, and `symbol_names` has one C
    // string pointer per generated table symbol.
    let symbol_names = unsafe {
        std::slice::from_raw_parts(language.symbol_names, language.symbol_count as usize)
    };
    c_str_to_str(symbol_names[usize::from(symbol)])
}

fn c_str_to_str(ptr: *const u8) -> Option<&'static str> {
    if ptr.is_null() {
        return None;
    }

    // SAFETY: generated language tables store static NUL-terminated strings.
    unsafe { CStr::from_ptr(ptr.cast()).to_str().ok() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tree_builder::build_flat_tree;

    fn conversion_language() -> LanguageMetadata {
        LanguageMetadata {
            name: "conversion-test".to_string(),
            symbols: Vec::new(),
            fields: vec!["left".to_string(), "right".to_string()],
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

    // A `TSLanguage` is only read through guarded raw pointers here; the
    // converter never dereferences a null table. A zeroed table exercises
    // the no-metadata fallback paths exactly.
    fn null_language() -> crate::pure_parser::TSLanguage {
        unsafe { std::mem::zeroed() }
    }

    #[test]
    fn test_flat_subtree_materializes_only_the_target() {
        // root(0..8) > [left-field leaf(0..3), mid(3..8) > leaf(3..8)];
        // converting `mid` must not include the left sibling.
        let mut left = leaf(1, 0, 3);
        left.field_name = Some("left".to_string());
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 8,
            field_name: None,
            alias_symbol_id: None,
            children: vec![
                left,
                ParseNode {
                    symbol: SymbolId(1),
                    symbol_id: SymbolId(1),
                    start_byte: 3,
                    end_byte: 8,
                    field_name: None,
                    alias_symbol_id: None,
                    children: vec![leaf(1, 3, 8)],
                },
            ],
        };
        let source = "12345678";
        let language = conversion_language();
        let tree = build_flat_tree(&root, source, &language, 0);

        let before = index_build_stats();
        let converted = {
            let tables = null_language();
            flat_subtree_to_parsed_node(&tree, &language, &tables, NodeId::new(2))
                .expect("target record exists")
        };
        assert_eq!(index_build_stats(), before);
        assert_eq!(converted.start_byte, 3);
        assert_eq!(converted.end_byte, 8);
        assert_eq!(converted.children.len(), 1);
        assert_eq!(converted.children[0].start_byte, 3);
        assert_eq!(converted.children[0].end_byte, 8);
        // Points come directly from the flat records.
        assert_eq!(converted.start_point.row, 0);
        assert_eq!(converted.start_point.column, 3);
        // No metadata tables: symbol falls back to the public id.
        assert_eq!(converted.symbol, 1);
    }

    #[test]
    fn test_flat_subtree_missing_id_returns_none() {
        let root = leaf(1, 0, 1);
        let language = conversion_language();
        let tree = build_flat_tree(&root, "x", &language, 0);
        let tables = null_language();
        assert!(flat_subtree_to_parsed_node(&tree, &language, &tables, NodeId::new(7)).is_none());
    }

    #[test]
    fn test_flat_subtree_inconsistent_reverse_links_fail_closed() {
        let mut root = leaf(1, 0, 2);
        root.children = vec![leaf(2, 0, 1), leaf(3, 1, 2)];
        let language = conversion_language();
        let tree = build_flat_tree(&root, "xy", &language, 0);
        let tables = null_language();
        let reject = |broken: &SyntaxTree| {
            assert!(broken.validate().is_err());
            assert!(
                flat_subtree_to_parsed_node(broken, &language, &tables, NodeId::new(0)).is_none()
            );
        };
        let mut broken = tree.clone();
        broken.links[0].incoming = std::num::NonZeroUsize::new(1);
        reject(&broken);
        let mut broken = tree.clone();
        broken.links[1].incoming = None;
        reject(&broken);
        broken.links[1].incoming = broken.links[2].incoming;
        reject(&broken);
        let mut broken = tree;
        broken.links[1].subtree_end = 3;
        reject(&broken);
        broken.links[1].subtree_end = usize::MAX;
        reject(&broken);
    }

    #[test]
    fn test_flat_subtree_backward_edge_returns_none() {
        // root(0) > [a(1), b(2)]; corrupt b to point back at a (id 1 < base 2).
        // Conversion must reject an edge outside the recorded subtree.
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 2,
            field_name: None,
            alias_symbol_id: None,
            children: vec![leaf(1, 0, 1), leaf(1, 1, 2)],
        };
        let language = conversion_language();
        let mut tree = build_flat_tree(&root, "xy", &language, 0);
        tree.edges.push(EdgeRecord {
            parent_id: NodeId::new(2),
            child_id: NodeId::new(1),
            child_index: 0,
            field_id: None,
            unresolved_field_name: None,
        });
        tree.nodes[2].edge_range = EdgeRange::new(2, 1);
        let tables = null_language();
        assert!(flat_subtree_to_parsed_node(&tree, &language, &tables, NodeId::new(2)).is_none());
    }

    #[test]
    fn test_flat_subtree_forward_edge_outside_subtree_returns_none() {
        // root(0) > [m(1), n(2) > c(3)]; corrupt leaf m to point at c.
        // The target lies outside the recorded subtree.
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 2,
            field_name: None,
            alias_symbol_id: None,
            children: vec![
                leaf(1, 0, 1),
                ParseNode {
                    symbol: SymbolId(1),
                    symbol_id: SymbolId(1),
                    start_byte: 1,
                    end_byte: 2,
                    field_name: None,
                    alias_symbol_id: None,
                    children: vec![leaf(1, 1, 2)],
                },
            ],
        };
        let language = conversion_language();
        let mut tree = build_flat_tree(&root, "xy", &language, 0);
        tree.edges.push(EdgeRecord {
            parent_id: NodeId::new(1),
            child_id: NodeId::new(3),
            child_index: 0,
            field_id: None,
            unresolved_field_name: None,
        });
        tree.nodes[1].edge_range = EdgeRange::new(3, 1);
        let tables = null_language();
        assert!(flat_subtree_to_parsed_node(&tree, &language, &tables, NodeId::new(1)).is_none());
    }
}
