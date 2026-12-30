//! Put rules over the same children in Tree-sitter's order.
//!
//! Such rules differ only in associativity, fields and aliases. When none of
//! them outranks the others, Tree-sitter keeps the first one in its parse
//! table, not the first one in the grammar.

use super::{Alias, JsRule, Lowering, token_key};
use adze_ir::{Associativity, FieldId, Grammar, Rule, Symbol, SymbolId};
use indexmap::IndexMap;
use std::collections::{BTreeSet, HashMap, HashSet};

/// `Ord for ParseItem`, for two finished items that are otherwise equal.
/// Associativity, then the alias and the field of each child.
type Place<'a> = (u8, Vec<(Option<(&'a str, bool)>, Option<&'a str>)>);

impl Lowering<'_> {
    /// Sort those rules, and record each alias that counts as a symbol's own
    /// name.
    pub(super) fn order_twins(&mut self) {
        let names = self.fields.iter();
        let names: HashMap<FieldId, &str> = names.map(|(name, id)| (*id, name.as_str())).collect();
        let aliases = Aliases::new(&self.grammar, self.aliases.keys(), &self.extra_symbols());
        let mut defaults = BTreeSet::new();
        let mut ordered: Vec<(SymbolId, usize, Rule)> = Vec::new();
        for (lhs, rules) in &self.grammar.rules {
            for rule in rules {
                let hidden = (0..rule.rhs.len()).filter(|&child| {
                    aliases.get(rule, child).is_some() && aliases.kept(rule, rules, child).is_none()
                });
                defaults.extend(hidden.map(|child| (rule.production_id, child)));
            }
            let mut twins: IndexMap<&[Symbol], Vec<usize>> = IndexMap::new();
            for (index, rule) in rules.iter().enumerate() {
                twins.entry(&rule.rhs).or_default().push(index);
            }
            for slots in twins.into_values().filter(|slots| slots.len() > 1) {
                let mut sorted: Vec<_> = slots.iter().filter_map(|&at| rules.get(at)).collect();
                sorted.sort_by_cached_key(|rule| aliases.place(rule, rules, &names));
                let moved = slots.into_iter().zip(sorted);
                ordered.extend(moved.map(|(slot, rule)| (*lhs, slot, rule.clone())));
            }
        }
        self.steps.default_aliases = defaults;
        for (lhs, slot, rule) in ordered {
            let rules = self.grammar.rules.get_mut(&lhs);
            if let Some(old) = rules.and_then(|rules| rules.get_mut(slot)) {
                *old = rule;
            }
        }
    }

    /// The rules and tokens that `extras` names.
    fn extra_symbols(&self) -> HashSet<Symbol> {
        let extras = self.source.extras.iter();
        extras
            .filter_map(|extra| match extra {
                JsRule::Symbol { name } => {
                    let rule = self.rules.get(name).copied().map(Symbol::NonTerminal);
                    let token = self.lexical.get(name).copied().map(Symbol::Terminal);
                    let external = self.externals.get(name).copied().map(Symbol::External);
                    rule.or(token).or(external)
                }
                body => {
                    let token = self.tokens.get(&token_key(body).ok()?).copied();
                    token.map(Symbol::Terminal)
                }
            })
            .collect()
    }
}

struct Aliases<'a> {
    grammar: &'a Grammar,
    by_reference: HashMap<String, &'a Alias>,
    /// `extract_default_aliases`: a symbol that always has an alias takes its
    /// most frequent one as its own name.
    defaults: HashMap<&'a Symbol, &'a Alias>,
}

impl<'a> Aliases<'a> {
    fn new(
        grammar: &'a Grammar,
        aliases: impl Iterator<Item = &'a Alias>,
        extras: &HashSet<Symbol>,
    ) -> Self {
        let mut result = Self {
            grammar,
            by_reference: aliases.map(|alias| (alias.reference(), alias)).collect(),
            defaults: HashMap::new(),
        };
        // `None` once the symbol appears under its own name.
        let mut uses: HashMap<&Symbol, Option<IndexMap<&Alias, usize>>> = HashMap::new();
        for rule in grammar.all_rules() {
            for (child, symbol) in rule.rhs.iter().enumerate() {
                let known = uses.entry(symbol).or_insert_with(|| Some(IndexMap::new()));
                match (result.get(rule, child), known) {
                    (Some(alias), Some(counts)) => *counts.entry(alias).or_default() += 1,
                    (Some(_), None) => {}
                    (None, known) => *known = None,
                }
            }
        }
        let defaults = uses.into_iter().filter_map(|(symbol, counts)| {
            // An extra also appears between any two children, under its name.
            if extras.contains(symbol) {
                return None;
            }
            // Of two equal counts, the alias that came first wins.
            let counts = counts?.into_iter().rev();
            Some((symbol, counts.max_by_key(|(_, count)| *count)?.0))
        });
        result.defaults = defaults.collect();
        result
    }

    fn get(&self, rule: &Rule, child: usize) -> Option<&'a Alias> {
        let row = self.grammar.alias_sequences.get(&rule.production_id)?;
        let reference = row.aliases.get(child)?.as_ref()?;
        self.by_reference.get(reference).copied()
    }

    /// The alias that Tree-sitter keeps with the rule. It drops the symbol's
    /// default, unless a sibling rule has that alias here for another symbol.
    fn kept(&self, rule: &Rule, siblings: &[Rule], child: usize) -> Option<&'a Alias> {
        let alias = self.get(rule, child)?;
        let is_default = |rule: &Rule| {
            let symbol = rule.rhs.get(child);
            symbol.and_then(|symbol| self.defaults.get(symbol)) == Some(&alias)
        };
        let shared = || {
            let mut same = siblings
                .iter()
                .filter(|rule| self.get(rule, child) == Some(alias));
            same.any(|rule| !is_default(rule))
        };
        (!is_default(rule) || shared()).then_some(alias)
    }

    fn place(
        &self,
        rule: &Rule,
        siblings: &[Rule],
        names: &HashMap<FieldId, &'a str>,
    ) -> Place<'a> {
        let side = match rule.associativity {
            Some(Associativity::Left) => 1,
            Some(Associativity::Right) => 2,
            _ => 0,
        };
        let label = |child| {
            let alias = self.kept(rule, siblings, child);
            let mut fields = rule.fields.iter().filter(|(_, at)| *at == child);
            (
                alias.map(|alias| (alias.name.as_str(), alias.named)),
                fields
                    .next_back()
                    .and_then(|(id, _)| names.get(id).copied()),
            )
        };
        (side, (0..rule.rhs.len()).map(label).collect())
    }
}
