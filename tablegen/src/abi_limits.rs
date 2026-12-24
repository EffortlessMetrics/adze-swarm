//! Common bounds for native language tables.
//!
//! The native descriptor uses u32 counts but consumers compare u16 symbols,
//! states and fields to those counts in u16 space. A count of 65,536 would
//! appear to be zero. Row starts are separate u16 values and may be 65,535.

use adze_glr_core::ParseTable;
use adze_ir::{Grammar, SymbolId};

use crate::{Result, TableGenError};

pub(crate) fn check_native_indices(grammar: &Grammar, table: &ParseTable) -> Result<()> {
    for (domain, count) in [
        ("symbol", table.symbol_count),
        ("state", table.state_count),
        ("token", table.token_count),
        ("external token", table.external_token_count),
        ("field", grammar.fields.len()),
        ("token including EOF", grammar.tokens.len() + 1),
        ("external token", grammar.externals.len()),
    ] {
        if u16::try_from(count).is_err() {
            return Err(TableGenError::InvalidTable(format!(
                "grammar '{}' {domain} count {count} exceeds the native ABI count domain (maximum {})",
                grammar.name,
                u16::MAX,
            )));
        }
    }
    for (&symbol, &index) in table
        .symbol_to_index
        .iter()
        .chain(&table.nonterminal_to_index)
    {
        checked_column(grammar, symbol, index)?;
    }
    for (state, row) in table.goto_table.iter().enumerate() {
        if row.len() > usize::from(u16::MAX) + 1 {
            return Err(TableGenError::InvalidTable(format!(
                "grammar '{}' goto row {state} has {} entries and exceeds the native ABI symbol domain",
                grammar.name,
                row.len(),
            )));
        }
    }
    Ok(())
}

pub(crate) fn checked_column(grammar: &Grammar, symbol: SymbolId, index: usize) -> Result<u16> {
    u16::try_from(index).map_err(|_| {
        TableGenError::InvalidTable(format!(
            "grammar '{}' symbol {} has table column {index}, which exceeds the generated ABI symbol domain",
            grammar.name, symbol.0,
        ))
    })
}
