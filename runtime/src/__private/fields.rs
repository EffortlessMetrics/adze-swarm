//! Field selection for generated pure-Rust constructors.
use super::{Extract, ParsedNode, TreeCursor};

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
fn extract_field_with<'tree, T, E>(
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

    let slot = field_name.parse::<usize>().ok();
    loop {
        let node = cursor.node();
        if !node.is_extra {
            let positional = slot == Some(cursor.semantic_index);
            let name = if positional {
                None
            } else {
                cursor.field_name()
            };
            if positional || name == Some(field_name) {
                // CHOICE(BLANK, FIELD(...)) leaves an unfielded BLANK in
                // the absent position. It consumes a slot, never a value.
                let value = if positional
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
            // This child is the next named field. Leave it for that field.
            if name.is_some() {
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
    let mut cursor = TreeCursor::new(node);
    let mut cursor_opt = if cursor.goto_first_child() {
        Some(cursor)
    } else {
        None
    };
    let mut start_byte = node.start_byte;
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
