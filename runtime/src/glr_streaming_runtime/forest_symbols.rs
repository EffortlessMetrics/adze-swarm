//! Resolve streaming forest symbols in the supplied table's namespace.

use crate::pure_parser::TSLanguage;
use adze_glr_core::ParseTable;
use adze_ir::{Grammar, RuleId, Symbol, SymbolId};

/// Generated forests carry columns. A standalone caller may construct a
/// forest directly from a decoded table. Use its IDs only when the root
/// cannot be a column for that production. Never switch per child.
pub(super) fn root_uses_table_symbols(
    language: &TSLanguage,
    table: &ParseTable,
    root: SymbolId,
    arity: usize,
) -> bool {
    let mapped = table.index_to_symbol.get(usize::from(root.0)).copied();
    if language.public_symbol_map.is_null() || mapped == Some(root) {
        return false;
    }
    let has_root = |symbol| {
        table
            .rules
            .iter()
            .any(|rule| rule.lhs == symbol && usize::from(rule.rhs_len) == arity)
    };
    has_root(root) && !mapped.is_some_and(has_root)
}

/// Resolve both fields and aliases by the same production rule. A decoded
/// table holds public symbols while an aligned execution table uses columns.
pub(crate) fn forest_rule_id(
    language: &TSLanguage,
    table: &ParseTable,
    grammar: &Grammar,
    lhs: SymbolId,
    children: impl ExactSizeIterator<Item = SymbolId> + Clone,
) -> Option<usize> {
    let table_id = |column: SymbolId| {
        if language.public_symbol_map.is_null() {
            return column;
        }
        table
            .index_to_symbol
            .get(usize::from(column.0))
            .copied()
            .unwrap_or(column)
    };
    match_rule_id(table, grammar, table_id(lhs), children.map(table_id))
}

pub(crate) fn match_rule_id(
    table: &ParseTable,
    grammar: &Grammar,
    lhs: SymbolId,
    children: impl ExactSizeIterator<Item = SymbolId> + Clone,
) -> Option<usize> {
    // RuleId is dense. A ProductionId may be shared by distinct rules (#1060).
    // Keep the first shape match for ABI tables missing the full RHS.
    let mut fallback = None;
    for (index, candidate) in table.rules.iter().enumerate() {
        if candidate.lhs != lhs || usize::from(candidate.rhs_len) != children.len() {
            continue;
        }
        if children.len() == 0 {
            return Some(index);
        }
        fallback.get_or_insert(index);
        let Some(rule) = u16::try_from(index)
            .ok()
            .and_then(|id| grammar.rule_by_id(RuleId(id)))
        else {
            continue;
        };
        let rhs = rule.rhs.iter().filter_map(|symbol| match symbol {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => Some(*id),
            _ => None,
        });
        if rule.lhs == lhs && rhs.eq(children.clone()) {
            return Some(index);
        }
    }
    fallback
}
