//! Resolve streaming forest symbols in the supplied table's namespace.

use crate::pure_parser::TSLanguage;
use adze_glr_core::{ParseTable, driver::GlrError};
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
    language: &'static TSLanguage,
    table: &ParseTable,
    grammar: &Grammar,
    lhs: SymbolId,
    children: impl ExactSizeIterator<Item = SymbolId> + Clone,
) -> Result<Option<usize>, GlrError> {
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
    // A decoded grammar can contain display aliases in place of syntax
    // symbols. Those names cannot disambiguate two reductions.
    let syntax = (language.rules.is_null() || table.alias_sequences.is_empty()).then_some(grammar);
    // Legacy manually constructed forests may represent several rules
    // whose projections are indistinguishable. Only the projection matters
    // here. Never pick among different fields, aliases or precedence.
    let same_projection = |a, b| {
        table.alias_sequences.get(a) == table.alias_sequences.get(b)
            && table.dynamic_prec_by_rule.get(a) == table.dynamic_prec_by_rule.get(b)
            && super::fields_for_production(language, table, a)
                == super::fields_for_production(language, table, b)
    };
    unique_rule_id(
        table,
        syntax,
        table_id(lhs),
        children.map(table_id),
        same_projection,
    )
}

#[cfg(test)]
pub(crate) fn match_rule_id(
    table: &ParseTable,
    grammar: &Grammar,
    lhs: SymbolId,
    children: impl ExactSizeIterator<Item = SymbolId> + Clone,
) -> Option<usize> {
    unique_rule_id(table, Some(grammar), lhs, children, |_, _| false)
        .ok()
        .flatten()
}

fn unique_rule_id(
    table: &ParseTable,
    syntax: Option<&Grammar>,
    lhs: SymbolId,
    children: impl ExactSizeIterator<Item = SymbolId> + Clone,
    equivalent: impl Fn(usize, usize) -> bool,
) -> Result<Option<usize>, GlrError> {
    // A detached forest may not have a complete RHS. A single shape
    // identifies a dense rule. Multiple shapes need unique syntax evidence.
    let ambiguous = || {
        GlrError::Parse(format!(
            "missing reduction identity for detached forest symbol {} with {} children",
            lhs.0,
            children.len()
        ))
    };
    let mut shape = None;
    let mut multiple = false;
    let mut exact = None;
    for (index, candidate) in table.rules.iter().enumerate() {
        if candidate.lhs != lhs || usize::from(candidate.rhs_len) != children.len() {
            continue;
        }
        let id = u16::try_from(index).map_err(|_| {
            GlrError::Parse(format!(
                "detached forest rule index {index} exceeds RuleId capacity"
            ))
        })?;
        if let Some(previous) = shape.replace(index) {
            multiple |= !equivalent(previous, index);
        }
        let Some(rule) = syntax.and_then(|grammar| grammar.rule_by_id(RuleId(id))) else {
            continue;
        };
        let rhs = rule.rhs.iter().filter_map(|symbol| match symbol {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => Some(*id),
            _ => None,
        });
        if rule.lhs == lhs
            && rhs.eq(children.clone())
            && let Some(previous) = exact.replace(index)
            && !equivalent(previous, index)
        {
            return Err(ambiguous());
        }
    }
    if multiple {
        exact.map(Some).ok_or_else(ambiguous)
    } else {
        Ok(shape)
    }
}
