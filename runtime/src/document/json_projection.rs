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
