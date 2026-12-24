//! Common bounds for native language tables.
//!
//! The native descriptor uses u32 counts but consumers compare u16 symbols,
//! states and fields to those counts in u16 space. A count of 65,536 would
//! appear to be zero. Row starts are separate u16 values and may be 65,535.

use adze_glr_core::ParseTable;
use adze_ir::{Grammar, SymbolId};

use crate::{Result, TableGenError};

pub(crate) fn is_terminal(grammar: &Grammar, table: &ParseTable, symbol: SymbolId) -> bool {
    symbol == table.eof_symbol
        || grammar.tokens.contains_key(&symbol)
        || grammar.externals.iter().any(|e| e.symbol_id == symbol)
}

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
    for (&symbol, &index) in &table.symbol_to_index {
        checked_column(grammar, table, symbol, index)?;
    }
    // In mapped native tables a nonterminal must refer to its actual symbol.
    // DirectSymbolId rows have a different storage layout and do not consult
    // this map at all.
    if table.goto_indexing == adze_glr_core::GotoIndexing::NonterminalMap {
        for (&symbol, &index) in &table.nonterminal_to_index {
            checked_column(grammar, table, symbol, index)?;
            if let Some(&native) = table.symbol_to_index.get(&symbol)
                && native != index
            {
                return Err(TableGenError::InvalidTable(format!(
                    "grammar '{}' symbol {} has GOTO column {index} but native symbol column {native}",
                    grammar.name, symbol.0,
                )));
            }
        }
        // A sparse map may omit unused symbols. It must still account for
        // every populated nonterminal column or goto() would lose a transition.
        for (&symbol, &index) in &table.symbol_to_index {
            if !table.nonterminal_to_index.contains_key(&symbol)
                && !is_terminal(grammar, table, symbol)
                && let Some(state) = table
                    .goto_table
                    .iter()
                    .position(|row| row.get(index).is_some_and(|s| !matches!(s.0, 0 | u16::MAX)))
            {
                return Err(TableGenError::InvalidTable(format!(
                    "grammar '{}' symbol {} has no GOTO mapping for state {state} column {index}",
                    grammar.name, symbol.0,
                )));
            }
        }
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

pub(crate) fn checked_column(
    grammar: &Grammar,
    table: &ParseTable,
    symbol: SymbolId,
    index: usize,
) -> Result<u16> {
    let column = u16::try_from(index).map_err(|_| {
        TableGenError::InvalidTable(format!(
            "grammar '{}' symbol {} has table column {index}, which exceeds the generated ABI symbol domain",
            grammar.name, symbol.0,
        ))
    })?;
    if index >= table.symbol_count {
        return Err(TableGenError::InvalidTable(format!(
            "grammar '{}' symbol {} has table column {index} outside the native table ({} columns)",
            grammar.name, symbol.0, table.symbol_count,
        )));
    }
    Ok(column)
}
