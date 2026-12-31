//! Shared alias-table encoding for both language builders.
//!
//! The native decoder (`alias_row` in `runtime/src/decoder/productions.rs`)
//! reads fixed-width rows. Both the stride and each row start must fit in
//! `u16`. The last row may extend past cell 65,535. Its start is the only
//! stored offset, and 65,535 is a valid start. Zero cells indicate no alias.
//!
//! A large grammar has more rows than that, but few different ones. Equal rows
//! then share one start. The cells still fill `productions * stride`, which
//! the decoder relies on.

use adze_glr_core::ParseTable;
use adze_ir::{Grammar, ProductionId, TokenPattern};
use std::collections::{HashMap, HashSet};

use crate::{Result, TableGenError};

#[derive(Debug, Default)]
pub(crate) struct AliasTables {
    pub(crate) alias_count: u32,
    pub(crate) stride: u16,
    pub(crate) map: Vec<u16>,
    pub(crate) cells: Vec<u16>,
}

/// The IR may declare a larger width for padding. When the declared and
/// observed widths agree, identify the production that requires that width.
fn checked_alias_stride(grammar: &Grammar) -> Result<u16> {
    let mut width = grammar.max_alias_sequence_length;
    let mut owner = None;
    for (&id, sequence) in &grammar.alias_sequences {
        if sequence.aliases.len() >= width {
            width = sequence.aliases.len();
            owner = Some(id);
        }
    }
    u16::try_from(width).map_err(|_| {
        let source = match owner {
            Some(id) => format!("production {} has alias sequence length", id.0),
            None => "declares max_alias_sequence_length".to_owned(),
        };
        TableGenError::InvalidTable(format!(
            "grammar '{}' {source} {width}, which exceeds the generated ABI alias-map stride domain (maximum {})",
            grammar.name,
            u16::MAX
        ))
    })
}

/// The static builder uses all production slots and the direct builder uses
/// the slots through the last alias. Both encode every retained row in full.
pub(crate) fn checked_alias_tables(
    grammar: &Grammar,
    table: &ParseTable,
    production_count: usize,
) -> Result<AliasTables> {
    let stride = checked_alias_stride(grammar)?;
    if stride == 0 || production_count == 0 {
        return Ok(AliasTables {
            stride,
            ..Default::default()
        });
    }

    // Check each row start before allocating dense storage.
    let last_start = (production_count - 1).saturating_mul(usize::from(stride));
    let share = last_start > usize::from(u16::MAX);
    let mut known = HashMap::new();
    let map = (0..production_count)
        .map(|index| {
            let row = if share {
                let next = known.len();
                *known.entry(alias_names(grammar, index)).or_insert(next)
            } else {
                index
            };
            checked_alias_map_offset(&grammar.name, index, row * usize::from(stride))
        })
        .collect::<Result<Vec<_>>>()?;
    // The public symbol map is rebuilt from the forward index. Two symbols
    // sharing a column can overwrite one another even if the reverse entry
    // agrees with the alias. Count owners once, bounded by the ABI domain.
    let mut owners = vec![0u8; table.symbol_count.min(usize::from(u16::MAX) + 1)];
    for &index in table.symbol_to_index.values() {
        if let Some(count) = owners.get_mut(index) {
            *count = count.saturating_add(1);
        }
    }
    let mut cells = vec![0; production_count * usize::from(stride)];
    // A positive stride makes every index no greater than its checked offset.
    for (id, &offset) in (0..=u16::MAX).zip(&map) {
        let Some(sequence) = grammar.alias_sequences.get(&ProductionId(id)) else {
            continue;
        };
        for (position, alias) in sequence.aliases.iter().enumerate() {
            if let Some(name) = alias
                && let Some(column) = resolve_alias_symbol(grammar, table, &owners, name)?
            {
                let cell = cells.get_mut(usize::from(offset) + position).ok_or_else(|| {
                    TableGenError::InvalidTable(format!(
                        "grammar '{}' production {id} alias position {position} exceeds the generated alias table",
                        grammar.name
                    ))
                })?;
                *cell = column;
            }
        }
    }

    // At most 65,536 production IDs times 65,535 positions fit in u32.
    let alias_count = grammar
        .alias_sequences
        .values()
        .flat_map(|sequence| sequence.aliases.iter().flatten())
        .collect::<HashSet<_>>()
        .len() as u32;
    Ok(AliasTables {
        alias_count,
        stride,
        map,
        cells,
    })
}

/// What makes one alias row differ from another.
fn alias_names(grammar: &Grammar, production: usize) -> &[Option<String>] {
    let sequence = u16::try_from(production)
        .ok()
        .and_then(|id| grammar.alias_sequences.get(&ProductionId(id)));
    let names = sequence
        .map(|sequence| sequence.aliases.as_slice())
        .unwrap_or_default();
    let last = names.iter().rposition(Option::is_some);
    last.and_then(|last| names.get(..=last)).unwrap_or_default()
}

/// Encode one production's alias-row start for the generated ABI.
///
/// Both `LanguageBuilder` and `AbiLanguageBuilder` route through this function
/// so the two authorities cannot diverge on either the encoding or the
/// refusal text.
fn checked_alias_map_offset(
    grammar_name: &str,
    production_id: usize,
    offset: usize,
) -> Result<u16> {
    u16::try_from(offset).map_err(|_| {
        TableGenError::InvalidTable(format!(
            "grammar '{}' production {} has alias-map offset {}, which exceeds the generated ABI alias-map offset domain (maximum {})",
            grammar_name,
            production_id,
            offset,
            u16::MAX
        ))
    })
}

/// Resolve an alias name to its parse-table symbol column.
///
/// An alias normally names a node kind. Quotes, as in `"if"`, select the
/// literal of that text instead, which keeps the two apart. External tokens
/// have their own parse-table columns and come after tokens and rules. Only
/// undeclared names return `Ok(None)` and leave a zero cell. Declared names
/// must have an unambiguous, nonzero column in the table.
fn resolve_alias_symbol(
    grammar: &Grammar,
    table: &ParseTable,
    owners: &[u8],
    alias: &str,
) -> Result<Option<u16>> {
    // Quotes ask for the literal, as in the name of a literal such as `"_"`.
    let text = alias
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|text| !text.is_empty());
    let token = |literal: bool| {
        grammar.tokens.iter().find_map(|(id, token)| {
            let named = token.name == alias || (literal && Some(token.name.as_str()) == text);
            (named && matches!(token.pattern, TokenPattern::String(_)) == literal).then_some(*id)
        })
    };
    let named = || {
        token(false)
            .or_else(|| {
                grammar
                    .rule_names
                    .iter()
                    .find_map(|(id, name)| (name == alias).then_some(*id))
            })
            .or_else(|| {
                grammar
                    .externals
                    .iter()
                    .find_map(|token| (token.name == alias).then_some(token.symbol_id))
            })
    };
    // Without quotes, a node kind goes before a literal of the same text.
    let resolved = if text.is_some() {
        token(true).or_else(named)
    } else {
        named().or_else(|| token(true))
    };
    let Some(symbol_id) = resolved else {
        return Ok(None);
    };

    let index = table
        .symbol_to_index
        .get(&symbol_id)
        .copied()
        .ok_or_else(|| {
            TableGenError::InvalidTable(format!(
                "grammar '{}' alias '{}' resolves to symbol {} which has no column in the parse-table symbol index: regenerate the table from the same grammar",
                grammar.name, alias, symbol_id.0
            ))
        })?;
    let column = u16::try_from(index).map_err(|_| {
        TableGenError::InvalidTable(format!(
            "grammar '{}' alias '{}' resolved to symbol {}, whose table column {} exceeds the generated ABI symbol domain",
            grammar.name, alias, symbol_id.0, index
        ))
    })?;
    let invalid = |reason: &str| {
        TableGenError::InvalidTable(format!(
            "grammar '{}' alias '{}' resolved to symbol {}, but column {index} {reason}: regenerate the table from the same grammar",
            grammar.name, alias, symbol_id.0
        ))
    };
    if index == 0 {
        return Err(invalid("is reserved for an empty alias"));
    }
    if index >= table.symbol_count {
        return Err(invalid(&format!(
            "is outside the {}-column table",
            table.symbol_count
        )));
    }
    if owners.get(index) != Some(&1) {
        return Err(invalid("is shared by multiple symbols"));
    }
    // LanguageBuilder defaults to SymbolId(column) without a reverse map.
    // Only identity columns can safely use that fallback.
    match table.index_to_symbol.get(index) {
        Some(actual) if *actual != symbol_id => {
            return Err(invalid(&format!("belongs to symbol {}", actual.0)));
        }
        None if !table.index_to_symbol.is_empty() || symbol_id.0 != column => {
            return Err(invalid("has no reverse symbol entry"));
        }
        _ => {}
    }
    Ok(Some(column))
}
