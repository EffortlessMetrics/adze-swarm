//! Compiler-significant identity metadata for the 0.10 generated path (#862).
//!
//! Start-symbol and pattern-wrapper relations are authoritative facts captured at
//! grammar-definition or import time. Downstream lowering must consume these
//! fields instead of name/order heuristics.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::{Grammar, SymbolId};

/// Explicit relation between a pattern-wrapper nonterminal and its backing token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrapperTokenRelation {
    /// Wrapper nonterminal symbol.
    pub wrapper: SymbolId,
    /// Backing terminal token symbol.
    pub token: SymbolId,
}

impl Grammar {
    /// Returns the explicitly declared start symbol, if set.
    #[must_use]
    pub fn explicit_start_symbol(&self) -> Option<SymbolId> {
        self.start_symbol
    }

    /// Set the authoritative start symbol for this grammar.
    pub fn set_start_symbol(&mut self, symbol: SymbolId) {
        self.start_symbol = Some(symbol);
    }

    /// Returns the backing token for a pattern-wrapper nonterminal, if declared.
    #[must_use]
    pub fn wrapper_token_for(&self, wrapper: SymbolId) -> Option<SymbolId> {
        self.wrapper_token_relations.get(&wrapper).copied()
    }

    /// Record an explicit wrapper-to-token relation.
    pub fn set_wrapper_token_relation(&mut self, wrapper: SymbolId, token: SymbolId) {
        self.wrapper_token_relations.insert(wrapper, token);
    }

    /// Iterate wrapper-to-token relations in deterministic symbol-id order.
    #[must_use]
    pub fn wrapper_token_relations_sorted(&self) -> Vec<WrapperTokenRelation> {
        let mut relations: Vec<_> = self
            .wrapper_token_relations
            .iter()
            .map(|(wrapper, token)| WrapperTokenRelation {
                wrapper: *wrapper,
                token: *token,
            })
            .collect();
        relations.sort_by_key(|relation| relation.wrapper.0);
        relations
    }
}

/// Remap explicit compiler-identity fields after symbol renumbering.
pub fn remap_compiler_identity(grammar: &mut Grammar, old_to_new: &HashMap<SymbolId, SymbolId>) {
    if let Some(start) = grammar.start_symbol
        && let Some(&new_start) = old_to_new.get(&start)
    {
        grammar.start_symbol = Some(new_start);
    }

    if let Some(start) = grammar.document_start_symbol
        && let Some(&new_start) = old_to_new.get(&start)
    {
        grammar.document_start_symbol = Some(new_start);
    }

    let relations = std::mem::take(&mut grammar.wrapper_token_relations);
    for (wrapper, token) in relations {
        if let (Some(&new_wrapper), Some(&new_token)) =
            (old_to_new.get(&wrapper), old_to_new.get(&token))
        {
            grammar
                .wrapper_token_relations
                .insert(new_wrapper, new_token);
        }
    }
    let origins = std::mem::take(&mut grammar.optional_origins);
    for (helper, mut origin) in origins {
        if let Some(&helper) = old_to_new.get(&helper) {
            remap_origin_symbol(&mut origin.present, old_to_new);
            grammar.optional_origins.insert(helper, origin);
        }
    }
    grammar.optional_field_origins.retain_mut(|origin| {
        let (Some(&owner), Some(&helper)) = (
            old_to_new.get(&origin.source_rule.owner),
            old_to_new.get(&origin.helper),
        ) else {
            return false;
        };
        origin.source_rule.owner = owner;
        origin.helper = helper;
        true
    });
    grammar
        .repeat_field_origins
        .retain_mut(|origin| origin.remap_symbols(old_to_new));
}

pub(crate) fn remap_origin_symbol(
    symbol: &mut crate::Symbol,
    mapping: &HashMap<SymbolId, SymbolId>,
) {
    use crate::Symbol;
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
            if let Some(new) = mapping.get(id) {
                *id = *new;
            }
        }
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            remap_origin_symbol(inner, mapping)
        }
        Symbol::Choice(symbols) | Symbol::Sequence(symbols) => {
            for symbol in symbols {
                remap_origin_symbol(symbol, mapping);
            }
        }
        Symbol::Epsilon => {}
    }
}

/// Deterministic ordering for wrapper-token relations.
#[must_use]
pub fn sorted_wrapper_token_relations(
    relations: &IndexMap<SymbolId, SymbolId>,
) -> Vec<WrapperTokenRelation> {
    let mut entries: Vec<_> = relations
        .iter()
        .map(|(wrapper, token)| WrapperTokenRelation {
            wrapper: *wrapper,
            token: *token,
        })
        .collect();
    entries.sort_by_key(|relation| relation.wrapper.0);
    entries
}
