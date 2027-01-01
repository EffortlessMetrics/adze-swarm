//! Rules that can hold themselves over the same text.
//!
//! `_item: $ => choice($._item, "a")` gives one text infinitely many trees.
//! Tree-sitter's generator takes such a grammar if the conflict is declared, but
//! its parser then reduces the rule again and again without reading anything.
//! This is not part of the port.

use rustc_hash::FxHashMap;

use super::lookup::{InternalResult, Lookup};
use super::rules::Symbol;
use super::tables::{GotoAction, ParseAction, ParseTable};

/// A symbol whose reduction can lead to its own reduction in the same place.
pub(crate) fn find(table: &ParseTable) -> InternalResult<Option<Symbol>> {
    let mut replaced = Vec::with_capacity(table.states.len());
    for state in &table.states {
        let mut by: Vec<Symbol> = Vec::new();
        for list in state.terminal_entries.values() {
            for action in table.action_lists.get(*list)? {
                if let ParseAction::Reduce {
                    symbol,
                    child_count: 1,
                    ..
                } = action
                    && !by.contains(symbol)
                {
                    by.push(*symbol);
                }
            }
        }
        replaced.push(by);
    }
    for state in &table.states {
        // What can take the place of each symbol behind this state.
        let mut next = FxHashMap::default();
        for (symbol, action) in &state.nonterminal_entries {
            if let GotoAction::Goto(state) = action {
                let by = replaced.at(*state, "state")?;
                if !by.is_empty() {
                    next.insert(*symbol, by);
                }
            }
        }
        // Take away what leads nowhere. A cycle stays.
        loop {
            let count = next.len();
            let ends: Vec<_> = (next.iter())
                .filter(|(_, by)| !by.iter().any(|symbol| next.contains_key(symbol)))
                .map(|(symbol, _)| *symbol)
                .collect();
            for symbol in ends {
                next.remove(&symbol);
            }
            if next.len() == count {
                break;
            }
        }
        if let Some(symbol) = next.into_keys().min() {
            return Ok(Some(symbol));
        }
    }
    Ok(None)
}
