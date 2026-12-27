use adze_ir::{ExternalToken, SymbolId};

use crate::pure_parser::TSLanguage;

pub(super) fn decode_external_tokens(
    lang: &TSLanguage,
    symbol_names: &[String],
    index_to_symbol: &[SymbolId],
) -> Vec<ExternalToken> {
    let mut externals = Vec::new();
    if lang.external_token_count == 0 {
        return externals;
    }

    let external_count = lang.external_token_count as usize;
    let start = lang.token_count as usize;
    let end = start.saturating_add(external_count);
    if end > index_to_symbol.len() {
        return externals;
    }

    // Generated declaration-only maps are packed. A scanner callback
    // uses result symbols 1..=external_count, with index zero reserved.
    // Select the layout from the callback contract, never a cell value.
    let has_callback = lang.external_scanner.scan.is_some();
    let external_symbol_map = if lang.external_scanner.symbol_map.is_null() {
        if !has_callback {
            return externals;
        }
        None
    } else {
        // SAFETY: the non-null symbol_map provides external_count columns
        // following the optional reserved slot documented by ExternalScanner.
        Some(unsafe {
            let first = usize::from(has_callback);
            std::slice::from_raw_parts(lang.external_scanner.symbol_map.add(first), external_count)
        })
    };

    for i in 0..external_count {
        // Without a map, both runtime adapters use the 1-based result
        // symbol directly. The bitmap is indexed by scanner slot. Dropping
        // just one declaration would apply its mask to the next token.
        let column = external_symbol_map
            .and_then(|map| map.get(i))
            .map_or(i + 1, |&column| usize::from(column));
        if !(start..end).contains(&column) || column == usize::from(lang.eof_symbol) {
            return Vec::new();
        }
        let Some(&symbol_id) = index_to_symbol.get(column) else {
            return Vec::new();
        };

        let name = symbol_names
            .get(column)
            .cloned()
            .unwrap_or_else(|| format!("external_{}", i));
        externals.push(ExternalToken { name, symbol_id });
    }

    externals
}
