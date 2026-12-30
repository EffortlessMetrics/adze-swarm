//! Lexical fact propagation into Tree-sitter ABI artifacts (#924 PR3).
//!
//! Compiler-significant lexical metadata from `adze_ir::Grammar` is encoded into
//! generated ABI fields here rather than being inferred at matcher generation time.

use adze_ir::{Grammar, Symbol, SymbolId};
use std::collections::{BTreeMap, BTreeSet};

use crate::abi::create_symbol_metadata;

/// A scanner reports its slot plus one in 16 bits, and `u16::MAX` marks a
/// missing result.
pub(crate) fn check_scanner_slots(grammar: &Grammar) -> crate::Result<()> {
    let most = usize::from(u16::MAX) - 1;
    if grammar.externals.len() > most {
        return Err(crate::TableGenError::InvalidTable(format!(
            "grammar '{}' declares {} external scanner slots. A scanner result supports at most {most}",
            grammar.name,
            grammar.externals.len(),
        )));
    }
    Ok(())
}

/// Native extras are skipped one token at a time. Resolve the same
/// terminals for lexer eligibility and symbol metadata. A sequence cannot
/// be flattened into independently skippable tokens without changing the
/// accepted language.
pub(crate) fn extra_tokens(grammar: &Grammar) -> crate::Result<BTreeSet<SymbolId>> {
    let mut terminals = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut parents = BTreeMap::<SymbolId, Vec<SymbolId>>::new();
    let mut pending = grammar.extras.clone();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        if grammar.tokens.contains_key(&id)
            || grammar
                .externals
                .iter()
                .any(|external| external.symbol_id == id)
        {
            terminals.insert(id);
            continue;
        }
        let invalid = || {
            crate::TableGenError::InvalidTable(format!(
                "grammar '{}' symbol {} cannot be represented as a single-token extra. Use a token pattern or alternatives with one token each",
                grammar.name, id.0
            ))
        };
        let Some(rules) = grammar.rules.get(&id).filter(|rules| !rules.is_empty()) else {
            // Lexer preflight runs before the builder materializes an
            // explicit wrapper -> token relation. Match that operation
            // only for an unpopulated bucket with a real token target.
            let token = grammar
                .wrapper_token_for(id)
                .filter(|token| grammar.tokens.contains_key(token))
                .ok_or_else(invalid)?;
            parents.entry(token).or_default().push(id);
            pending.push(token);
            continue;
        };
        for rule in rules {
            match rule.rhs.as_slice() {
                [
                    Symbol::Terminal(child) | Symbol::External(child) | Symbol::NonTerminal(child),
                ] => {
                    parents.entry(*child).or_default().push(id);
                    pending.push(*child);
                }
                _ => return Err(invalid()),
            }
        }
    }
    // Propagate reachability back from each actual terminal. A cycle with
    // a token exit is productive. An unrelated extra cannot justify a
    // closed cycle, even if it already populated the candidate set.
    pending.extend(terminals.iter().copied());
    while let Some(token) = pending.pop() {
        if visited.remove(&token)
            && let Some(wrappers) = parents.get(&token)
        {
            pending.extend(wrappers);
        }
    }
    if let Some(id) = visited.first() {
        return Err(crate::TableGenError::InvalidTable(format!(
            "grammar '{}' symbol {} cannot be represented as a single-token extra. Its cycle never reaches a token",
            grammar.name, id.0
        )));
    }
    Ok(terminals)
}

/// Resolve the ABI `keyword_capture_token` index from explicit `word_token` metadata.
#[must_use]
pub(crate) fn keyword_capture_index(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
) -> u16 {
    grammar
        .word_token_symbol()
        .and_then(|symbol| symbol_to_index.get(&symbol).copied())
        .map(|index| index as u16)
        .unwrap_or(0)
}

/// Build symbol-metadata flags including lexical immediate semantics.
#[must_use]
pub(crate) fn symbol_metadata_byte(
    grammar: &Grammar,
    symbol_id: SymbolId,
    visible: bool,
    named: bool,
    hidden: bool,
    supertype: bool,
) -> u8 {
    let lexical = grammar.lexical_metadata_for(symbol_id);
    let flags = create_symbol_metadata(visible, named, hidden, lexical.immediate, supertype);
    if hidden && lexical.lexical_priority == adze_ir::SEPARATOR_PRIORITY {
        flags | crate::abi::symbol_metadata::SEPARATOR
    } else {
        flags
    }
}

/// Static and serialized inventories can be inspected on partial grammars.
/// Preserve direct scanner declarations even then. Only attribute a wrapper
/// extra when its single-token resolution succeeds. Native bindings require
/// successful resolution of *all* extras before generating any metadata.
pub(crate) fn external_metadata(grammar: &Grammar) -> impl Iterator<Item = (SymbolId, u8)> + '_ {
    let resolved = extra_tokens(grammar);
    grammar.externals.iter().map(move |external| {
        let id = external.symbol_id;
        let visible = !external.kind_name(grammar).starts_with('_');
        let extra =
            grammar.extras.contains(&id) || resolved.as_ref().is_ok_and(|ids| ids.contains(&id));
        (
            id,
            symbol_metadata_byte(grammar, id, visible, visible, extra, false),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::symbol_metadata;
    use adze_ir::{Grammar, LexicalMetadata, SymbolId, Token, TokenPattern};

    #[test]
    fn keyword_capture_index_uses_word_token_mapping() {
        let mut grammar = Grammar::new("word".to_string());
        let ident = SymbolId(3);
        grammar.tokens.insert(
            ident,
            Token {
                name: "identifier".to_string(),
                pattern: TokenPattern::Regex(r"[a-z]+".to_string()),
                fragile: false,
            },
        );
        grammar.word_token = Some(ident);

        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(SymbolId(0), 0);
        symbol_to_index.insert(ident, 2);

        assert_eq!(keyword_capture_index(&grammar, &symbol_to_index), 2);
    }

    #[test]
    fn symbol_metadata_byte_sets_auxiliary_for_immediate_tokens() {
        let mut grammar = Grammar::new("immediate".to_string());
        let dot = SymbolId(1);
        grammar.tokens.insert(
            dot,
            Token {
                name: ".".to_string(),
                pattern: TokenPattern::String(".".to_string()),
                fragile: false,
            },
        );
        grammar.set_lexical_metadata(
            dot,
            LexicalMetadata {
                immediate: true,
                lexical_priority: 0,
            },
        );

        let meta = symbol_metadata_byte(&grammar, dot, true, false, false, false);
        assert_ne!(meta & symbol_metadata::AUXILIARY, 0);
    }
}
