//! The grammar as its trees show it. An alias gives one child position
//! another name, so node types must list that name instead of the grammar's.
//! Replacing the aliased positions before the field analysis lets the
//! canonical schema stay the only authority for cardinality.

use adze_ir::{Grammar, Rule, Symbol, SymbolId, Token, TokenPattern};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Where the names of a grammar's nodes differ from its symbols.
#[derive(Default)]
pub(super) struct Aliases {
    /// The named kinds that a symbol appears as, in grammar order.
    shown: HashMap<SymbolId, Vec<String>>,
    /// Symbols that never appear under their own name.
    renamed: HashSet<SymbolId>,
}

impl Aliases {
    pub(super) fn shown(&self, id: SymbolId) -> &[String] {
        self.shown.get(&id).map_or(&[], Vec::as_slice)
    }

    pub(super) fn keeps_name(&self, id: SymbolId) -> bool {
        !self.renamed.contains(&id)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.shown.is_empty() && self.renamed.is_empty()
    }
}

fn leaf(symbol: &Symbol) -> Option<SymbolId> {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => Some(*id),
        _ => None,
    }
}

/// The visible kind of an alias, as `(name, named)`. This follows the alias
/// table: quotes select a literal, a node kind goes before a literal of the
/// same text, and a name that nothing declares has no effect.
fn kind<'n>(grammar: &Grammar, alias: &'n str) -> Option<(&'n str, bool)> {
    let text = alias
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|text| !text.is_empty());
    let literal = |token: &Token| matches!(token.pattern, TokenPattern::String(_));
    let named = || {
        grammar
            .tokens
            .values()
            .any(|token| token.name == alias && !literal(token))
            || grammar.rule_names.values().any(|name| name == alias)
            || grammar.externals.iter().any(|token| token.name == alias)
    };
    let anonymous = || {
        grammar.tokens.values().any(|token| {
            literal(token) && (token.name == alias || Some(token.name.as_str()) == text)
        })
    };
    if text.is_some() {
        if anonymous() {
            return text.map(|text| (text, false));
        }
        return named().then_some((alias, true));
    }
    if named() {
        return Some((alias, true));
    }
    anonymous().then_some((alias, false))
}

/// Replace every aliased child with a leaf of the alias's name.
pub(super) fn visible(grammar: &Grammar) -> (Cow<'_, Grammar>, Aliases) {
    let kinds: HashMap<&str, (&str, bool)> = grammar
        .alias_sequences
        .values()
        .flat_map(|sequence| sequence.aliases.iter().flatten())
        .collect::<HashSet<_>>()
        .into_iter()
        .filter_map(|alias| Some((alias.as_str(), kind(grammar, alias)?)))
        .collect();
    if kinds.is_empty() {
        return (Cow::Borrowed(grammar), Aliases::default());
    }

    let mut used: HashSet<u16> = grammar.rules.keys().map(|id| id.0).collect();
    used.extend(grammar.tokens.keys().map(|id| id.0));
    used.extend(grammar.externals.iter().map(|token| token.symbol_id.0));
    used.extend(grammar.rule_names.keys().map(|id| id.0));
    for rule in grammar.all_rules() {
        used.extend(rule.rhs.iter().filter_map(leaf).map(|id| id.0));
    }
    let mut free = (0..=u16::MAX).filter(|id| !used.contains(id)).map(SymbolId);

    // An importer gives an alias that no rule defines a rule of its own, so
    // that the parse table has a symbol for it. Nothing refers to that rule.
    // Its body only repeats one use of the alias.
    let referenced: HashSet<SymbolId> = grammar
        .all_rules()
        .flat_map(|rule| rule.rhs.iter().filter_map(leaf))
        .chain(grammar.start_symbol())
        .chain(grammar.extras.iter().copied())
        .chain(grammar.supertypes.iter().copied())
        .collect();
    let stand_in = |rule: &Rule| {
        !referenced.contains(&rule.lhs)
            && grammar
                .rule_names
                .get(&rule.lhs)
                .is_some_and(|name| kinds.get(name.as_str()) == Some(&(name.as_str(), true)))
    };

    let mut view = grammar.clone();
    let mut aliases = Aliases::default();
    let mut leaves: HashMap<(&str, bool), Symbol> = HashMap::new();
    let mut plain: HashSet<SymbolId> = grammar.start_symbol().into_iter().collect();
    plain.extend(grammar.extras.iter().chain(&grammar.supertypes));
    let mut stand_ins = Vec::new();
    for (owner, rules) in &mut view.rules {
        if rules.iter().all(stand_in) {
            stand_ins.push(*owner);
            continue;
        }
        for rule in rules {
            let row = grammar.alias_sequences.get(&rule.production_id);
            for (position, child) in rule.rhs.iter_mut().enumerate() {
                let Some(id) = leaf(child) else { continue };
                let alias = row.and_then(|row| row.aliases.get(position)?.as_deref());
                let Some(&(name, named)) = alias.and_then(|alias| kinds.get(alias)) else {
                    plain.insert(id);
                    continue;
                };
                let shown = leaves.entry((name, named)).or_insert_with(|| {
                    // Without a free ID the table could not hold the grammar
                    // either. The child then keeps its own name here.
                    let Some(id) = free.next() else {
                        return child.clone();
                    };
                    if named {
                        view.rule_names.insert(id, name.to_owned());
                        return Symbol::NonTerminal(id);
                    }
                    let token = Token {
                        name: name.to_owned(),
                        pattern: TokenPattern::String(name.to_owned()),
                        fragile: false,
                    };
                    view.tokens.insert(id, token);
                    Symbol::Terminal(id)
                });
                *child = shown.clone();
                aliases.renamed.insert(id);
                if named {
                    let names = aliases.shown.entry(id).or_default();
                    if !names.iter().any(|known| known == name) {
                        names.push(name.to_owned());
                    }
                }
            }
        }
    }
    aliases.renamed.retain(|id| !plain.contains(id));
    // The rows of the symbols shown under the alias describe it.
    aliases.renamed.extend(stand_ins);
    (Cow::Owned(view), aliases)
}
