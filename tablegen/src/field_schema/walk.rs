//! Explicit postorder folds over transparent helper graphs. A cached
//! result is reusable only when no edge in its traversal closed a cycle.
use super::{
    Shape, TargetSet, combine_across_alternatives, is_anonymous_target, merge_within_alternative,
    shape,
};
use adze_ir::{Grammar, Rule, Symbol, SymbolId};
use std::collections::{BTreeMap, HashMap, HashSet};

// Raw composites can appear in the public schema APIs before normalization.
// Compare a repeat base with its step or an optional arm with its origin
// without recursing or dropping a cloned source subtree.
pub(super) fn same_symbol(left: &Symbol, right: &Symbol) -> bool {
    use Symbol::*;
    let mut work = vec![(left, right)];
    while let Some((a, b)) = work.pop() {
        match (a, b) {
            (Terminal(x), Terminal(y))
            | (External(x), External(y))
            | (NonTerminal(x), NonTerminal(y))
                if x == y => {}
            (Epsilon, Epsilon) => {}
            (Optional(x), Optional(y)) | (Repeat(x), Repeat(y)) | (RepeatOne(x), RepeatOne(y)) => {
                work.push((x, y))
            }
            (Sequence(x), Sequence(y)) | (Choice(x), Choice(y)) if x.len() == y.len() => {
                work.extend(x.iter().zip(y))
            }
            _ => return false,
        }
    }
    true
}

fn transparent(grammar: &Grammar, id: SymbolId) -> bool {
    !grammar.supertypes.contains(&id)
        && grammar
            .rule_names
            .get(&id)
            .is_none_or(|s| s.starts_with('_'))
}

type Fields = BTreeMap<String, TargetSet>;

#[derive(Default)]
pub(super) struct Resolver {
    symbols: HashMap<(SymbolId, bool), TargetSet>,
    hoists: HashMap<SymbolId, Fields>,
}

fn sequence(cards: impl Iterator<Item = TargetSet>) -> TargetSet {
    let mut combined = TargetSet::empty_optional();
    let mut present = false;
    for mut card in cards {
        if card.targets.is_empty() && !card.multiple {
            continue;
        }
        combined.multiple |= present;
        present = true;
        combined.optional &= card.optional;
        // A sequence is optional only when every presentable member
        // is optional. union_into normally combines alternatives by OR.
        card.optional = false;
        combined.union_into(card);
    }
    combined
}

enum Read<'a> {
    Visit(&'a Symbol),
    Alternative(&'a Rule),
    Sequence(usize),
    Alternatives(usize),
    Optional,
    Repeat { optional: bool, multiple: bool },
    Leave(SymbolId, usize),
}

// Every Visit produces one result. A fold drains the suffix starting at
// the saved stack length. Leave publishes that result only if the cycle
// counter did not advance between entering and finishing the symbol.
impl Resolver {
    pub(super) fn resolve<'a>(
        &mut self,
        grammar: &'a Grammar,
        root: &'a Symbol,
        exclude_anonymous: bool,
    ) -> TargetSet {
        use Read::*;
        let mut active = HashSet::new();
        let mut cycles = 0;
        let mut tasks = vec![Visit(root)];
        let mut results: Vec<TargetSet> = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                Visit(symbol) => match symbol {
                    Symbol::Epsilon => results.push(TargetSet::empty_optional()),
                    Symbol::Terminal(_) | Symbol::External(_) => {
                        results.push(
                            if exclude_anonymous && is_anonymous_target(grammar, symbol) {
                                TargetSet::empty_optional()
                            } else {
                                TargetSet::leaf(symbol)
                            },
                        );
                    }
                    Symbol::Optional(inner) => tasks.extend([Optional, Visit(inner)]),
                    Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => tasks.extend([
                        Repeat {
                            optional: matches!(symbol, Symbol::Repeat(_)),
                            multiple: true,
                        },
                        Visit(inner),
                    ]),
                    Symbol::Sequence(items) | Symbol::Choice(items) => {
                        tasks.push(if matches!(symbol, Symbol::Sequence(_)) {
                            Sequence(results.len())
                        } else {
                            Alternatives(results.len())
                        });
                        tasks.extend(items.iter().rev().map(Visit));
                    }
                    Symbol::NonTerminal(id) => {
                        let origin = grammar.optional_origins.get(id);
                        if let Some(origin) = origin {
                            if exclude_anonymous
                                && let Some(rule) = grammar
                                    .rules
                                    .get(id)
                                    .and_then(|rules| rules.get(origin.present_alternative))
                                && rule.fields.iter().any(|(_, slot)| *slot == 0)
                                && matches!(rule.rhs.as_slice(),[item] if same_symbol(item,&origin.present))
                            {
                                results.push(TargetSet::empty_optional());
                                continue;
                            }
                        } else if !transparent(grammar, *id) {
                            results.push(TargetSet::leaf(symbol));
                            continue;
                        }
                        if active.contains(id) {
                            cycles += 1;
                            // Another pass through a recursive helper can
                            // repeat its leaves, without introducing a target.
                            results.push(TargetSet {
                                multiple: true,
                                ..Default::default()
                            });
                            continue;
                        }
                        if let Some(known) = self.symbols.get(&(*id, exclude_anonymous)) {
                            results.push(known.clone());
                            continue;
                        }
                        active.insert(*id);
                        tasks.push(Leave(*id, cycles));
                        if let Some(origin) = origin {
                            tasks.extend([Optional, Visit(&origin.present)]);
                            continue;
                        }
                        let Some(rules) = grammar.rules.get(id).filter(|rules| !rules.is_empty())
                        else {
                            results.push(TargetSet::leaf(symbol));
                            continue;
                        };
                        if let Shape::Repeat { inner, .. } = shape(grammar, *id) {
                            // Ownership of the base, step item and recursive
                            // edge are independent after field binding.
                            let (mut base, mut step, mut recurs) = (false, false, false);
                            for rule in rules {
                                let unbound =
                                    |pos| !rule.fields.iter().any(|(_, slot)| *slot == pos);
                                match rule.rhs.as_slice() {
                                    [item] => base = *item != Symbol::Epsilon && unbound(0),
                                    [first, _] => {
                                        let item = usize::from(*first == Symbol::NonTerminal(*id));
                                        step = unbound(item);
                                        recurs = unbound(1 - item);
                                    }
                                    _ => {}
                                }
                            }
                            if !base && !step {
                                results.push(TargetSet::empty_optional());
                            } else {
                                tasks.extend([
                                    Repeat {
                                        optional: !base || (!recurs && !step),
                                        multiple: recurs && step,
                                    },
                                    Visit(inner),
                                ]);
                            }
                        } else {
                            // Each unbound alternative contributes once. A
                            // fully fielded arm is an empty sequence here.
                            tasks.push(Alternatives(results.len()));
                            tasks.extend(rules.iter().rev().map(Alternative));
                        }
                    }
                },
                Alternative(rule) => {
                    tasks.push(Sequence(results.len()));
                    for (position, member) in rule.rhs.iter().enumerate().rev() {
                        if !rule.fields.iter().any(|(_, slot)| *slot == position) {
                            tasks.push(Visit(member));
                        }
                    }
                }
                Sequence(start) => {
                    let combined = sequence(results.drain(start..));
                    results.push(combined);
                }
                Alternatives(start) => {
                    let mut combined = TargetSet {
                        optional: start == results.len(),
                        ..Default::default()
                    };
                    for set in results.drain(start..) {
                        combined.union_into(set);
                    }
                    results.push(combined);
                }
                Optional => {
                    if let Some(item) = results.last_mut() {
                        item.optional = true;
                    }
                }
                Repeat { optional, multiple } => {
                    if let Some(item) = results.last_mut() {
                        if item.targets.is_empty() {
                            *item = TargetSet::empty_optional();
                        } else {
                            item.optional |= optional;
                            item.multiple |= multiple;
                        }
                    }
                }
                Leave(id, prior) => {
                    active.remove(&id);
                    if cycles == prior
                        && let Some(value) = results.last()
                    {
                        self.symbols.insert((id, exclude_anonymous), value.clone());
                    }
                }
            }
        }
        debug_assert_eq!(results.len(), 1);
        results.pop().unwrap_or_else(TargetSet::empty_optional)
    }
}

// Hoisting follows transparent owners, even when resolving that edge as
// a child would have excluded the field. It has its own path and cache.
enum Lift<'a> {
    Visit(&'a Symbol),
    Alternative(SymbolId, &'a Rule),
    Sequence(usize, bool),
    Alternatives(usize),
    Adjust { optional: bool, multiple: bool },
    Leave(SymbolId, usize),
}

impl Resolver {
    pub(super) fn hoist<'a>(&mut self, grammar: &'a Grammar, root: &'a Symbol) -> Fields {
        use Lift::*;
        let mut active = HashSet::new();
        let mut cycles = 0;
        let mut tasks = vec![Visit(root)];
        let mut results: Vec<Fields> = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                Visit(symbol) => match symbol {
                    Symbol::Terminal(_) | Symbol::Epsilon | Symbol::External(_) => {
                        results.push(Fields::new())
                    }
                    Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                        tasks.extend([
                            Adjust {
                                optional: !matches!(symbol, Symbol::RepeatOne(_)),
                                multiple: !matches!(symbol, Symbol::Optional(_)),
                            },
                            Visit(inner),
                        ]);
                    }
                    Symbol::Sequence(items) | Symbol::Choice(items) => {
                        tasks.push(if matches!(symbol, Symbol::Sequence(_)) {
                            Sequence(results.len(), false)
                        } else {
                            Alternatives(results.len())
                        });
                        tasks.extend(items.iter().rev().map(Visit));
                    }
                    Symbol::NonTerminal(id) => {
                        let Some(rules) =
                            grammar.rules.get(id).filter(|_| transparent(grammar, *id))
                        else {
                            results.push(Fields::new());
                            continue;
                        };
                        if active.contains(id) {
                            cycles += 1;
                            results.push(Fields::new());
                            continue;
                        }
                        if let Some(known) = self.hoists.get(id) {
                            results.push(known.clone());
                            continue;
                        }
                        active.insert(*id);
                        tasks.extend([Leave(*id, cycles), Alternatives(results.len())]);
                        tasks.extend(rules.iter().rev().map(|rule| Alternative(*id, rule)));
                    }
                },
                Alternative(id, rule) => {
                    let mut direct = Fields::new();
                    for (field, position) in &rule.fields {
                        if let (Some(name), Some(member)) =
                            (grammar.fields.get(field), rule.rhs.get(*position))
                        {
                            let value = self.resolve(grammar, member, false);
                            merge_within_alternative(
                                &mut direct,
                                Fields::from([(name.clone(), value)]),
                            );
                        }
                    }
                    tasks.push(Sequence(
                        results.len(),
                        rule.rhs.contains(&Symbol::NonTerminal(id)),
                    ));
                    results.push(direct);
                    tasks.extend(rule.rhs.iter().rev().map(Visit));
                }
                Sequence(start, recursive) => {
                    let mut combined = Fields::new();
                    for fields in results.drain(start..) {
                        merge_within_alternative(&mut combined, fields);
                    }
                    if recursive {
                        for item in combined.values_mut() {
                            item.multiple = true;
                        }
                    }
                    results.push(combined);
                }
                Alternatives(start) => {
                    let fields = combine_across_alternatives(results.split_off(start));
                    results.push(fields);
                }
                Adjust { optional, multiple } => {
                    if let Some(fields) = results.last_mut() {
                        for item in fields.values_mut() {
                            item.optional |= optional;
                            item.multiple |= multiple && !item.targets.is_empty();
                        }
                    }
                }
                Leave(id, prior) => {
                    active.remove(&id);
                    if prior == cycles
                        && let Some(fields) = results.last()
                    {
                        self.hoists.insert(id, fields.clone());
                    }
                }
            }
        }
        debug_assert_eq!(results.len(), 1);
        results.pop().unwrap_or_default()
    }
}
