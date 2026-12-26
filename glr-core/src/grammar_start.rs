//! Internal start-symbol resolution for GLR table generation.

use adze_ir::{Grammar, GrammarError, SymbolId};

/// Start symbol for GLR table generation.
///
/// Only grammars with no declaration use the first rule as a legacy default.
/// An unresolved declaration must never select a different rule.
pub(crate) fn analysis_start_symbol(grammar: &Grammar) -> Option<SymbolId> {
    match grammar.explicit_start_symbol() {
        Some(_) => grammar.start_symbol(),
        None => grammar.all_rules().next().map(|rule| rule.lhs),
    }
}

/// Both checked table builders must seed their states and report the same
/// start, even if the caller computed FIRST/FOLLOW before editing the grammar.
pub(crate) fn require_analysis_start(grammar: &Grammar) -> Result<SymbolId, GrammarError> {
    analysis_start_symbol(grammar).ok_or_else(|| {
        GrammarError::UnresolvedSymbol(grammar.explicit_start_symbol().unwrap_or(SymbolId(0)))
    })
}
