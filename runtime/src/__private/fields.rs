//! Field selection for generated pure-Rust constructors.
use super::{Extract, ParsedNode, TreeCursor};

/// LR elides a present unary carrier. A streaming tree can retain it with
/// the field on the inner edge for an optional, or on the outer edge
/// around a vector entry. Distinguish a selected empty slot (Some(None))
/// from a node without a corresponding producer declaration (None).
fn retained_optional<'tree>(
    cursor: &TreeCursor<'tree>,
    name: &str,
    vector: bool,
) -> Option<Option<&'tree ParsedNode>> {
    use crate::generated_schema::GeneratedVector;
    use adze_tablegen::field_projection::VECTOR_PROJECTION_REVISION;

    let descriptor = cursor.descriptor?;
    let projection = descriptor.field_projection?;
    let wrapper = cursor.node();
    let mut children = wrapper.children.iter().filter(|child| !child.is_extra);
    let value = children.next();
    if children.next().is_some() {
        return None;
    }
    // A fielded vector carrier has one unfielded entry. An empty carrier
    // is already a valid empty list and keeps its original source span.
    if vector
        && (projection.projection_revision != VECTOR_PROJECTION_REVISION
            || value?.field_id.is_some())
    {
        return None;
    }
    let schema = &descriptor.field_schema;
    if schema.format_version != crate::generated_schema::FIELD_SCHEMA_FORMAT_VERSION
        || schema.schema_revision != adze_tablegen::field_schema::FIELD_SCHEMA_REVISION
        || projection.format_version != 1
        || !(1..=VECTOR_PROJECTION_REVISION).contains(&projection.projection_revision)
        || projection.schema_revision != schema.schema_revision
        || !std::ptr::eq(descriptor.language, schema.language)
        || !std::ptr::eq(descriptor.language, projection.language)
    {
        return None;
    }
    let identity = |node: &ParsedNode| {
        if node.language != Some(std::ptr::from_ref(descriptor.language))
            || node.is_error
            || node.is_missing
        {
            return None;
        }
        schema.public_symbols.get(usize::from(node.symbol)).copied()
    };
    let owner = identity(cursor.node)?;
    let slot = cursor.semantic_index;
    let helper = identity(wrapper)?;
    let program = |id| projection.owners.iter().find(|p| p.owner == id);
    let mut fields = program(owner)?
        .alternatives
        .iter()
        .filter(|rule| rule.rhs.get(slot) == Some(&helper))
        .flat_map(|rule| rule.fields)
        .filter(|field| {
            field.position == slot
                && field.name == name
                && field.optional.is_some_and(|optional| {
                    optional.helper == helper
                        && optional.present_alternative != optional.empty_alternative
                })
        });
    let selected = fields.next()?;
    let target = if vector {
        GeneratedVector::checked_with(owner, selected, program)?
            .repeat
            .entry
    } else if let Some(repeat) = selected.repeat {
        // An absent list leaves the same empty slot as any other optional.
        repeat.entry
    } else {
        if selected.transparent.is_some() {
            return None;
        }
        selected.target
    };
    if fields.next().is_some() || helper == target {
        return None;
    }
    let Some(value) = value else {
        return (wrapper.start_byte == wrapper.end_byte).then_some(None);
    };
    (identity(value)? == target && (vector || value.field_name() == Some(name)))
        .then_some(Some(value))
}

/// Fallible counterpart of [`extract_struct_or_variant`]: conversion
/// failures from `try_transform` leaves propagate as structured errors.
pub fn extract_struct_or_variant_try<T>(
    node: &ParsedNode,
    construct_expr: impl Fn(
        &mut Option<TreeCursor>,
        &mut usize,
    ) -> core::result::Result<T, crate::errors::ParseError>,
) -> core::result::Result<T, crate::errors::ParseError> {
    extract_struct_or_variant(node, construct_expr)
}

/// Shared navigation for native fallible and infallible extraction. Only
/// consume a matched child once conversion succeeds.
pub(super) fn extract_field_with<'tree, T, E>(
    cursor_opt: &mut Option<TreeCursor<'tree>>,
    last_idx: &mut usize,
    field_name: &str,
    optional_slot: bool,
    convert: impl FnOnce(Option<&'tree ParsedNode>, usize) -> Result<T, E>,
) -> Result<T, E> {
    let Some(cursor) = cursor_opt.as_mut() else {
        return convert(None, *last_idx);
    };

    // A single-field struct can be represented by the leaf itself.
    if cursor.children.is_empty() {
        let node = cursor.node();
        *cursor_opt = None;
        *last_idx = node.end_byte;
        return convert(Some(node), *last_idx);
    }

    // Generated named constructors bind their descriptor. A decimal label
    // in that grammar is still a name, even if it matches a sibling index.
    let slot = if cursor.descriptor.is_none() {
        field_name.parse::<usize>().ok()
    } else {
        None
    };
    loop {
        let node = cursor.node();
        if !node.is_extra {
            let positional = slot == Some(cursor.semantic_index);
            let name = if positional {
                None
            } else {
                cursor.field_name()
            };
            let retained = if name == Some(field_name) {
                retained_optional(cursor, field_name, true)
            } else if optional_slot && slot.is_none() && name.is_none() {
                retained_optional(cursor, field_name, false)
            } else {
                None
            };
            if positional || name == Some(field_name) || retained.is_some() {
                let node = if positional {
                    node.through_hidden_unary()
                } else {
                    node
                };
                // CHOICE(BLANK, FIELD(...)) leaves an unfielded BLANK in
                // the absent position. It consumes a slot, never a value.
                let value = if let Some(selected) = retained {
                    convert(selected, node.start_byte)?
                } else if positional
                    && optional_slot
                    && node.field_id.is_none()
                    && crate::is_blank_occurrence(node)
                {
                    convert(None, node.start_byte)?
                } else {
                    convert(Some(node), *last_idx)?
                };
                if !cursor.goto_next_sibling() {
                    *cursor_opt = None;
                }
                *last_idx = node.end_byte;
                return Ok(value);
            }
            // This child is the next named field. Leave it for that field,
            // also when a retained optional carrier holds the name inside.
            if name.is_some() || node.through_hidden_unary().field_id.is_some() {
                return convert(None, *last_idx);
            }
        }
        *last_idx = node.end_byte;
        if !cursor.goto_next_sibling() {
            return convert(None, *last_idx);
        }
    }
}

/// Fallible field extraction for pure-rust mode.
pub fn extract_field_try<LT: Extract<T>, T>(
    cursor_opt: &mut Option<TreeCursor>,
    source: &[u8],
    last_idx: &mut usize,
    field_name: &str,
    closure_ref: Option<&LT::LeafFn>,
) -> core::result::Result<T, crate::errors::ParseError> {
    extract_field_with(
        cursor_opt,
        last_idx,
        field_name,
        LT::OPTIONAL_TUPLE_SLOT,
        |node, at| LT::try_extract(node, source, at, closure_ref),
    )
}

/// Extracts a struct or variant from a parsed node.
pub fn extract_struct_or_variant<T>(
    node: &ParsedNode,
    construct_expr: impl Fn(&mut Option<TreeCursor>, &mut usize) -> T,
) -> T {
    let (mut cursor_opt, mut start_byte) = super::extraction::fields(node);
    construct_expr(&mut cursor_opt, &mut start_byte)
}

/// Extracts a field from the current position in the tree.
pub fn extract_field<LT: Extract<T>, T>(
    cursor_opt: &mut Option<TreeCursor>,
    source: &[u8],
    last_idx: &mut usize,
    field_name: &str,
    closure_ref: Option<&LT::LeafFn>,
) -> T {
    let Ok(output): Result<_, core::convert::Infallible> = extract_field_with(
        cursor_opt,
        last_idx,
        field_name,
        LT::OPTIONAL_TUPLE_SLOT,
        |node, at| Ok(LT::extract(node, source, at, closure_ref)),
    );
    output
}
