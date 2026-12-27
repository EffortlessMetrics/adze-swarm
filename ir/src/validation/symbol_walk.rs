use crate::{Grammar, Symbol, SymbolId};
use std::collections::{HashSet, VecDeque};

pub(super) fn collect_used_in_symbol(symbol: &Symbol, used: &mut HashSet<SymbolId>) {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) => {
            used.insert(*id);
        }
        Symbol::External(id) => {
            used.insert(SymbolId(id.0));
        }
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            collect_used_in_symbol(inner, used);
        }
        Symbol::Choice(choices) => {
            for s in choices {
                collect_used_in_symbol(s, used);
            }
        }
        Symbol::Sequence(seq) => {
            for s in seq {
                collect_used_in_symbol(s, used);
            }
        }
        Symbol::Epsilon => {}
    }
}

pub(super) fn add_reachable_from_symbol(
    symbol: &Symbol,
    reachable: &mut HashSet<SymbolId>,
    queue: &mut VecDeque<SymbolId>,
) {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) => {
            if reachable.insert(*id) {
                queue.push_back(*id);
            }
        }
        Symbol::External(ext_id) => {
            let id = SymbolId(ext_id.0);
            if reachable.insert(id) {
                queue.push_back(id);
            }
        }
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            add_reachable_from_symbol(inner, reachable, queue);
        }
        Symbol::Choice(choices) => {
            for s in choices {
                add_reachable_from_symbol(s, reachable, queue);
            }
        }
        Symbol::Sequence(seq) => {
            for s in seq {
                add_reachable_from_symbol(s, reachable, queue);
            }
        }
        Symbol::Epsilon => {}
    }
}

pub(super) fn is_symbol_productive(symbol: &Symbol, productive: &HashSet<SymbolId>) -> bool {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) => productive.contains(id),
        Symbol::External(ext_id) => productive.contains(&SymbolId(ext_id.0)),
        Symbol::Epsilon => true,
        Symbol::Optional(_) => true,
        Symbol::Repeat(_) => true,
        Symbol::RepeatOne(inner) => is_symbol_productive(inner, productive),
        Symbol::Choice(choices) => choices.iter().any(|s| is_symbol_productive(s, productive)),
        Symbol::Sequence(seq) => seq.iter().all(|s| is_symbol_productive(s, productive)),
    }
}

/// Nonterminals that can derive the empty string.
pub(super) fn find_nullable_symbols(grammar: &Grammar) -> HashSet<SymbolId> {
    let mut nullable = HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for (symbol, rules) in &grammar.rules {
            if !nullable.contains(symbol)
                && rules
                    .iter()
                    .any(|rule| rule.rhs.iter().all(|s| is_symbol_nullable(s, &nullable)))
            {
                nullable.insert(*symbol);
                changed = true;
            }
        }
    }
    nullable
}

fn is_symbol_nullable(symbol: &Symbol, nullable: &HashSet<SymbolId>) -> bool {
    match symbol {
        Symbol::NonTerminal(id) => nullable.contains(id),
        Symbol::Terminal(_) | Symbol::External(_) => false,
        Symbol::Epsilon | Symbol::Optional(_) | Symbol::Repeat(_) => true,
        Symbol::RepeatOne(inner) => is_symbol_nullable(inner, nullable),
        Symbol::Choice(choices) => choices.iter().any(|s| is_symbol_nullable(s, nullable)),
        Symbol::Sequence(seq) => seq.iter().all(|s| is_symbol_nullable(s, nullable)),
    }
}

/// Add each nonterminal that can stand for all of `sequence` by itself, with
/// every other part empty.
pub(super) fn collect_lone_symbols(
    sequence: &[Symbol],
    nullable: &HashSet<SymbolId>,
    out: &mut Vec<SymbolId>,
) {
    let mut required = sequence
        .iter()
        .enumerate()
        .filter(|(_, symbol)| !is_symbol_nullable(symbol, nullable));
    let only = required.next().map(|(index, _)| index);
    if required.next().is_some() {
        return;
    }
    for (index, symbol) in sequence.iter().enumerate() {
        if only.is_some_and(|only| only != index) {
            continue;
        }
        match symbol {
            Symbol::NonTerminal(id) => out.push(*id),
            Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                collect_lone_symbols(std::slice::from_ref(&**inner), nullable, out);
            }
            Symbol::Choice(choices) => {
                for choice in choices {
                    collect_lone_symbols(std::slice::from_ref(choice), nullable, out);
                }
            }
            Symbol::Sequence(seq) => collect_lone_symbols(seq, nullable, out),
            Symbol::Terminal(_) | Symbol::External(_) | Symbol::Epsilon => {}
        }
    }
}
