//! Alias-table ABI encodings shared by both language builders.
//!
//! The generated `alias_map` stores one `u16` row start per production into a
//! dense `production_count * max_alias_sequence_length` array. It is not a
//! sentinel table: the runtime reader (`alias_row` in
//! `runtime/src/decoder/productions.rs`) accepts an entry only when it names a
//! real row start (`offset % stride == 0` and `offset + stride <= len`), and
//! absent aliases are zero-filled cells inside that row. `u16::MAX` therefore
//! carries no "missing row" meaning, so an offset outside the `u16` domain has
//! no representable encoding. It must be refused here rather than clamped to a
//! different production's row or truncated modulo 65536.

use adze_ir::ProductionId;

use crate::{Result, TableGenError};

/// Encode one production's alias-row start for the generated ABI.
///
/// Both `LanguageBuilder` and `AbiLanguageBuilder` route through this function
/// so the two authorities cannot diverge on either the encoding or the
/// refusal text.
pub(crate) fn checked_alias_map_offset(
    grammar_name: &str,
    production_id: ProductionId,
    offset: usize,
) -> Result<u16> {
    u16::try_from(offset).map_err(|_| {
        TableGenError::InvalidTable(format!(
            "grammar '{}' production {} has alias-map offset {}, which exceeds the generated ABI alias-map offset domain (maximum {})",
            grammar_name,
            production_id.0,
            offset,
            u16::MAX
        ))
    })
}
