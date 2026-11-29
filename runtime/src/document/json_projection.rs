//! JSON projection helpers for the native parse document view.

use super::*;

pub(super) fn diagnostic_to_json(diagnostic: &ParseDiagnostic) -> serde_json::Value {
    serde_json::json!({
        "start_byte": diagnostic.start_byte,
        "end_byte": diagnostic.end_byte,
        "point_range": point_range_to_json(diagnostic.point_range),
        "found": diagnostic.found.as_deref(),
        "expected": &diagnostic.expected,
        "related_nodes": diagnostic
            .related_nodes
            .iter()
            .map(|node_id| node_id.as_usize())
            .collect::<Vec<_>>(),
        "message": diagnostic.message.as_str(),
    })
}

#[cfg(feature = "serialization")]
pub(super) fn ambiguity_to_json(
    ambiguity: &crate::glr_parser::AmbiguitySummary,
) -> serde_json::Value {
    serde_json::json!({
        "span": {
            "start_byte": ambiguity.span.start,
            "end_byte": ambiguity.span.end,
        },
        "selected": ambiguity.selected,
        "selection_reason": format!("{:?}", ambiguity.selection_reason),
        "alternatives": ambiguity
            .alternatives
            .iter()
            .map(alternative_to_json)
            .collect::<Vec<_>>(),
    })
}

#[cfg(feature = "serialization")]
fn alternative_to_json(alternative: &crate::glr_parser::AlternativeSummary) -> serde_json::Value {
    serde_json::json!({
        "index": alternative.index,
        "root_symbol": alternative.root_symbol.0,
        "span": {
            "start_byte": alternative.span.start,
            "end_byte": alternative.span.end,
        },
        "dynamic_precedence": alternative.dynamic_precedence,
        "in_error": alternative.in_error,
        "cost": alternative.cost,
        "node_count": alternative.node_count,
    })
}

#[cfg(feature = "serialization")]
pub(super) fn node_to_document_json(root: AdzeNode<'_>) -> serde_json::Value {
    // Build bottom-up from an explicit heap stack. Two former costs made
    // this projection superlinear and stack-bound: recursion consumed one
    // call frame per tree level, and interpolating an already-built child
    // `Value` through `serde_json::json!` re-serializes it by reference
    // (`to_value(&value)`), deep-cloning every subtree at each ancestor.
    // Moving each finished child value into its parent exactly once keeps
    // the projection linear in the number of nodes and preserves the exact
    // key order and values the recursive `json!` form produced. This makes
    // construction stack-safe; rendering or dropping the returned deeply
    // nested `serde_json::Value` still recurses inside serde_json.
    let mut order: Vec<AdzeNode<'_>> = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        order.push(node);
        for edge in node.child_edges() {
            if let Some(child) = edge.child() {
                stack.push(child);
            }
        }
    }

    // Node ids are preorder indices, so a slot per id up to the subtree
    // maximum gives O(1) hand-off of each finished child value to its parent.
    let max_id = order
        .iter()
        .map(|node| node.node_id().as_usize())
        .max()
        .unwrap_or(0);
    let mut built: Vec<Option<serde_json::Value>> = Vec::new();
    built.resize_with(max_id + 1, || None);

    // Reverse preorder visits every child before its parent.
    for node in order.iter().rev() {
        let node = *node;
        let identity = node.identity();
        let flags = node.flags();
        let text = if node.child_count() == 0 {
            node.utf8_text().ok()
        } else {
            None
        };
        let mut children = Vec::with_capacity(node.child_count());
        for edge in node.child_edges() {
            if let Some(child) = edge.child() {
                let child_value = built[child.node_id().as_usize()]
                    .take()
                    .expect("reverse preorder builds every child before its parent");
                let mut edge_object = serde_json::Map::new();
                edge_object.insert(
                    "child_index".to_string(),
                    serde_json::Value::from(edge.child_index()),
                );
                edge_object.insert(
                    "field_name".to_string(),
                    optional_str_value(edge.field_name()),
                );
                edge_object.insert(
                    "field_id".to_string(),
                    edge.field_id()
                        .map(|field_id| serde_json::Value::from(field_id.get()))
                        .unwrap_or(serde_json::Value::Null),
                );
                edge_object.insert("node".to_string(), child_value);
                children.push(serde_json::Value::Object(edge_object));
            }
        }

        let point_range = node.point_range();
        let mut range_object = serde_json::Map::new();
        range_object.insert(
            "start_byte".to_string(),
            serde_json::Value::from(node.start_byte()),
        );
        range_object.insert(
            "end_byte".to_string(),
            serde_json::Value::from(node.end_byte()),
        );
        range_object.insert("start_point".to_string(), point_to_json(point_range.start));
        range_object.insert("end_point".to_string(), point_to_json(point_range.end));

        let mut flags_object = serde_json::Map::new();
        flags_object.insert(
            "named".to_string(),
            serde_json::Value::from(flags.is_named()),
        );
        flags_object.insert(
            "visible".to_string(),
            serde_json::Value::from(flags.is_visible()),
        );
        flags_object.insert(
            "extra".to_string(),
            serde_json::Value::from(flags.is_extra()),
        );
        flags_object.insert(
            "terminal".to_string(),
            serde_json::Value::from(flags.is_terminal()),
        );
        flags_object.insert(
            "supertype".to_string(),
            serde_json::Value::from(flags.is_supertype()),
        );
        flags_object.insert(
            "error".to_string(),
            serde_json::Value::from(flags.is_error()),
        );
        flags_object.insert(
            "missing".to_string(),
            serde_json::Value::from(flags.is_missing()),
        );
        flags_object.insert(
            "has_error".to_string(),
            serde_json::Value::from(flags.has_error()),
        );

        let mut node_object = serde_json::Map::new();
        node_object.insert(
            "id".to_string(),
            serde_json::Value::from(node.node_id().as_usize()),
        );
        node_object.insert(
            "kind".to_string(),
            optional_str_value(identity.visible_name()),
        );
        node_object.insert(
            "kind_id".to_string(),
            serde_json::Value::from(identity.visible_id().0),
        );
        node_object.insert(
            "grammar_kind".to_string(),
            optional_str_value(identity.grammar_name()),
        );
        node_object.insert(
            "grammar_id".to_string(),
            serde_json::Value::from(identity.grammar_id().0),
        );
        node_object.insert(
            "alias_symbol_id".to_string(),
            identity
                .alias_symbol_id()
                .map(|symbol_id| serde_json::Value::from(symbol_id.0))
                .unwrap_or(serde_json::Value::Null),
        );
        node_object.insert(
            "has_alias".to_string(),
            serde_json::Value::from(identity.has_alias()),
        );
        node_object.insert(
            "visible_is_named".to_string(),
            serde_json::Value::from(identity.visible_is_named()),
        );
        node_object.insert(
            "grammar_is_named".to_string(),
            serde_json::Value::from(identity.grammar_is_named()),
        );
        node_object.insert("range".to_string(), serde_json::Value::Object(range_object));
        node_object.insert("flags".to_string(), serde_json::Value::Object(flags_object));
        node_object.insert("text".to_string(), optional_str_value(text));
        node_object.insert("children".to_string(), serde_json::Value::Array(children));
        built[node.node_id().as_usize()] = Some(serde_json::Value::Object(node_object));
    }

    built[root.node_id().as_usize()]
        .take()
        .expect("the root is the last node built in reverse preorder")
}

#[cfg(feature = "serialization")]
fn optional_str_value(value: Option<&str>) -> serde_json::Value {
    value
        .map(|text| serde_json::Value::String(text.to_string()))
        .unwrap_or(serde_json::Value::Null)
}

/// Render a whole document iteratively, byte-identical to
/// `serde_json::to_string(&document.to_json_value())` on shallow trees.
///
/// The tree walk uses an explicit heap stack, so neither building a deep
/// `serde_json::Value`, serializing it, nor dropping it can overflow the
/// call stack on deeply nested documents. Flat fragments (diagnostics and
/// ambiguity summaries) are rendered through their shallow `Value`
/// projections, whose depth is bounded and independent of tree depth.
#[cfg(feature = "serialization")]
pub(super) fn document_to_json_string(document: &AdzeDocument) -> String {
    use std::fmt::Write as _;
    let metadata = document.metadata();
    let mut out = String::new();
    out.push_str("{\"schema\":");
    push_json_string(&mut out, ADZE_DOCUMENT_JSON_SCHEMA);
    let _ = write!(
        out,
        ",\"source\":{{\"byte_len\":{}}}",
        document.source_bytes().len()
    );
    out.push_str(",\"language\":{\"name\":");
    push_json_string(&mut out, document.language().name());
    out.push_str("},\"metadata\":{\"outcome\":");
    push_json_string(&mut out, document.outcome().as_str());
    let _ = write!(
        out,
        ",\"error_count\":{},\"incremental_requested\":{},\"incremental_used\":{},\"fallback_reason\":",
        metadata.error_count, metadata.incremental_requested, metadata.incremental_used
    );
    push_json_opt_string(
        &mut out,
        metadata
            .fallback_reason
            .as_ref()
            .map(IncrementalFallbackReason::as_str),
    );
    out.push_str("},\"diagnostics\":[");
    for (index, diagnostic) in document.diagnostics().iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(
            &serde_json::to_string(&diagnostic_to_json(diagnostic))
                .expect("flat diagnostic JSON rendering cannot fail"),
        );
    }
    out.push_str("],\"ambiguities\":[");
    for (index, ambiguity) in document.ambiguities().iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(
            &serde_json::to_string(&ambiguity_to_json(ambiguity))
                .expect("flat ambiguity JSON rendering cannot fail"),
        );
    }
    out.push_str("],\"tree\":{\"root\":");
    write_node_json_iterative(&mut out, document.tree().root());
    out.push_str("}}");
    out
}

#[cfg(feature = "serialization")]
fn push_json_string(out: &mut String, value: &str) {
    out.push_str(&serde_json::to_string(value).expect("string JSON rendering cannot fail"));
}

#[cfg(feature = "serialization")]
fn push_json_opt_string(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => push_json_string(out, value),
        None => out.push_str("null"),
    }
}

#[cfg(feature = "serialization")]
enum NodeWork<'doc> {
    Node(AdzeNode<'doc>),
    Edge {
        child_index: usize,
        field_name: Option<&'doc str>,
        field_id: Option<FieldId>,
        child: AdzeNode<'doc>,
        first: bool,
    },
    CloseEdge,
    CloseNode,
}

#[cfg(feature = "serialization")]
fn write_node_json_iterative(out: &mut String, root: AdzeNode<'_>) {
    use std::fmt::Write as _;
    let mut stack = vec![NodeWork::Node(root)];
    while let Some(work) = stack.pop() {
        match work {
            NodeWork::CloseNode => out.push_str("]}"),
            NodeWork::CloseEdge => out.push('}'),
            NodeWork::Edge {
                child_index,
                field_name,
                field_id,
                child,
                first,
            } => {
                if !first {
                    out.push(',');
                }
                let _ = write!(out, "{{\"child_index\":{child_index},\"field_name\":");
                push_json_opt_string(out, field_name);
                out.push_str(",\"field_id\":");
                match field_id {
                    Some(field_id) => {
                        let _ = write!(out, "{}", field_id.get());
                    }
                    None => out.push_str("null"),
                }
                out.push_str(",\"node\":");
                stack.push(NodeWork::CloseEdge);
                stack.push(NodeWork::Node(child));
            }
            NodeWork::Node(node) => {
                let identity = node.identity();
                let flags = node.flags();
                let text = if node.child_count() == 0 {
                    node.utf8_text().ok()
                } else {
                    None
                };
                let range = node.point_range();
                let _ = write!(out, "{{\"id\":{},\"kind\":", node.node_id().as_usize());
                push_json_opt_string(out, identity.visible_name());
                let _ = write!(
                    out,
                    ",\"kind_id\":{},\"grammar_kind\":",
                    identity.visible_id().0
                );
                push_json_opt_string(out, identity.grammar_name());
                let _ = write!(
                    out,
                    ",\"grammar_id\":{},\"alias_symbol_id\":",
                    identity.grammar_id().0
                );
                match identity.alias_symbol_id() {
                    Some(symbol_id) => {
                        let _ = write!(out, "{}", symbol_id.0);
                    }
                    None => out.push_str("null"),
                }
                let _ = write!(
                    out,
                    ",\"has_alias\":{},\"visible_is_named\":{},\"grammar_is_named\":{},\"range\":{{\"start_byte\":{},\"end_byte\":{},\"start_point\":{{\"row\":{},\"column\":{}}},\"end_point\":{{\"row\":{},\"column\":{}}}}},\"flags\":{{\"named\":{},\"visible\":{},\"extra\":{},\"terminal\":{},\"supertype\":{},\"error\":{},\"missing\":{},\"has_error\":{}}},\"text\":",
                    identity.has_alias(),
                    identity.visible_is_named(),
                    identity.grammar_is_named(),
                    node.start_byte(),
                    node.end_byte(),
                    range.start.row,
                    range.start.column,
                    range.end.row,
                    range.end.column,
                    flags.is_named(),
                    flags.is_visible(),
                    flags.is_extra(),
                    flags.is_terminal(),
                    flags.is_supertype(),
                    flags.is_error(),
                    flags.is_missing(),
                    flags.has_error(),
                );
                push_json_opt_string(out, text);
                out.push_str(",\"children\":[");
                let edges: Vec<_> = node
                    .child_edges()
                    .filter_map(|edge| edge.child().map(|child| (edge, child)))
                    .collect();
                stack.push(NodeWork::CloseNode);
                for (position, (edge, child)) in edges.into_iter().enumerate().rev() {
                    stack.push(NodeWork::Edge {
                        child_index: edge.child_index(),
                        field_name: edge.field_name(),
                        field_id: edge.field_id(),
                        child,
                        first: position == 0,
                    });
                }
            }
        }
    }
}

#[cfg(feature = "serialization")]
fn point_range_to_json(range: PointRange) -> serde_json::Value {
    serde_json::json!({
        "start": point_to_json(range.start),
        "end": point_to_json(range.end),
    })
}

#[cfg(feature = "serialization")]
fn point_to_json(point: DocumentPoint) -> serde_json::Value {
    serde_json::json!({
        "row": point.row,
        "column": point.column,
    })
}
