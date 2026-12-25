use adze_ir::{ExternalToken, SymbolId};

use crate::pure_parser::TSLanguage;

pub(super) fn decode_external_tokens(
    lang: &TSLanguage,
    symbol_names: &[String],
    index_to_symbol: &[SymbolId],
) -> Vec<ExternalToken> {
    let mut externals = Vec::new();
    if lang.external_token_count == 0 || lang.external_scanner.symbol_map.is_null() {
        return externals;
    }

    let external_count = lang.external_token_count as usize;
    if external_count > 1000 {
        return externals;
    }

    // Generated declaration-only maps are packed. A scanner callback
    // uses result symbols 1..=external_count, with index zero reserved.
    // Select the layout from the callback contract, never a cell value.
    let first = usize::from(lang.external_scanner.scan.is_some());
    // SAFETY: the non-null symbol_map provides external_count columns
    // following the optional reserved slot documented by ExternalScanner.
    let external_symbol_map = unsafe {
        std::slice::from_raw_parts(lang.external_scanner.symbol_map.add(first), external_count)
    };

    for (i, &symbol_col) in external_symbol_map.iter().enumerate() {
        let Some(&symbol_id) = index_to_symbol.get(usize::from(symbol_col)) else {
            continue;
        };

        let name = symbol_names
            .get(symbol_col as usize)
            .cloned()
            .unwrap_or_else(|| format!("external_{}", i));
        externals.push(ExternalToken { name, symbol_id });
    }

    externals
}
