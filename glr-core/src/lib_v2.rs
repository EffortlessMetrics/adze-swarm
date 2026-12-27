//! Compatibility table encoding for the v2 LR(1) builder.

use crate::{Action, FirstFollowSets, GLRError, ParseTable, SymbolId, SymbolMetadata};
use adze_ir::Grammar;

/// Build the canonical automaton with the v2 table conventions.
///
/// The v2 surface reserves symbol zero for EOF, counts internal tokens
/// separately from EOF, and stores one action per cell. A conflicted cell
/// contains a single [`Action::Fork`]. State construction, reductions and
/// acceptance are shared with [`crate::build_lr1_automaton`].
pub fn build_lr1_automaton_v2(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
) -> Result<ParseTable, GLRError> {
    let table = crate::build_lr1_automaton(grammar, first_follow)?;
    if table.symbol_to_index.contains_key(&SymbolId(0)) {
        table.grammar.drop_iterative();
        return Err(GLRError::StateMachine(
            "v2 tables reserve symbol 0 for EOF".into(),
        ));
    }

    let mut table = table.normalize_eof_to_zero();
    // Canonical tables include EOF in column zero. In v2 the ordinary
    // terminals start there and EOF occupies the last column.
    table.token_count -= 1;
    table.index_to_symbol.rotate_left(1);
    for (index, &symbol) in table.index_to_symbol.iter().enumerate() {
        table.symbol_to_index.insert(symbol, index);
        if let Some(column) = table.nonterminal_to_index.get_mut(&symbol) {
            *column = index;
        }
    }
    for row in &mut table.goto_table {
        row.rotate_left(1);
    }
    for row in &mut table.action_table {
        row.rotate_left(1);
    }
    table.extras.clone_from(&grammar.extras);
    table.symbol_metadata.push(SymbolMetadata {
        name: "_eof".into(),
        is_visible: false,
        is_named: false,
        is_supertype: false,
        is_terminal: true,
        is_extra: false,
        is_fragile: false,
        symbol_id: table.eof_symbol,
    });

    for cell in table.action_table.iter_mut().flatten() {
        match cell.len() {
            0 => cell.push(Action::Error),
            1 => {}
            _ => {
                let alternatives = std::mem::take(cell);
                cell.push(Action::Fork(alternatives));
            }
        }
    }
    Ok(table)
}
