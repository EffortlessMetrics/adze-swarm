//! Internal start-symbol resolution for GLR table generation.

use adze_ir::{Grammar, SymbolId};

/// Start symbol for GLR table generation.
///
/// Only grammars with no declaration use the first rule as a legacy default.
/// An unresolved declaration must never select a different rule.
pub(crate) fn analysis_start_symbol(grammar: &Grammar) -> Option<SymbolId> {
    match grammar.explicit_start_symbol() {
        Some(_) => grammar.start_symbol(),
        None => grammar.rules.keys().next().copied(),
    }
}
