//! Explicit postorder folds over transparent helper graphs. A cached
//! result is reusable only when no edge in its traversal closed a cycle.
use super::{Shape, TargetSet, is_anonymous_target, shape};
use adze_ir::{Grammar, Rule, Symbol, SymbolId};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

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

// Keys borrow canonical grammar names. Retain a bounded working set of
// reusable facts between roots, even if many helpers can reach a large field
// map. A singleton visit never needs a stored copy. The budget counts
// keys, map entries and target symbols. It only affects memoization,
// never admission, cardinality, or the number of returned facts.
type Fields<'g> = BTreeMap<&'g str, TargetSet>;
const MEMO_BUDGET: usize = 1 << 16;

struct Memo<K, V> {
    seen: HashSet<K>,
    entries: HashMap<K, V>,
    order: VecDeque<(K, usize)>,
    // Several entries can share the same targets. Their total logical
    // weight can exceed addressable bytes on a 32-bit host.
    retained: u64,
    #[cfg(test)]
    completions: usize,
}

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self {
            seen: HashSet::new(),
            entries: HashMap::new(),
            order: VecDeque::new(),
            retained: 0,
            #[cfg(test)]
            completions: 0,
        }
    }
}

impl<K: Copy + Eq + std::hash::Hash, V: Clone> Memo<K, V> {
    fn get(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }

    // Only a completed, context-independent traversal can introduce
    // a key. On a hit the traversal returns without calling record.
    fn record(&mut self, key: K, value: &V, weight: usize) {
        #[cfg(test)]
        {
            self.completions += 1;
        }
        if self.seen.insert(key) {
            return;
        }
        self.order.push_back((key, weight));
        self.retained += weight as u64;
        self.entries.insert(key, value.clone());
    }

    // During one root walk each acyclic helper can complete at most
    // twice. Do not evict between siblings: a wide intermediate branch
    // could otherwise force exponential re-expansion of a shared suffix.
    // The budget applies to later roots. Keep at most one oversized entry.
    fn finish_root(&mut self) {
        while self.retained > MEMO_BUDGET as u64 && self.order.len() > 1 {
            let Some((old, size)) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&old);
            self.retained -= size as u64;
        }
    }
}

#[derive(Default)]
pub(super) struct Resolver<'g> {
    symbols: Memo<(SymbolId, bool), TargetSet>,
    hoists: Memo<SymbolId, Fields<'g>>,
    #[cfg(test)]
    peak_fields: usize,
}

// Merge each child as it finishes. A wide sequence must not hold
// a copy of a shared suffix for every sibling simultaneously.
pub(super) fn merge_sequence(combined: &mut TargetSet, mut card: TargetSet) {
    if card.targets.is_empty() && !card.multiple {
        return;
    }
    combined.multiple |= !combined.targets.is_empty();
    combined.optional &= card.optional;
    // The sequence is optional when every presentable member is.
    card.optional = false;
    combined.union_into(card);
}

enum Read<'a> {
    Visit(&'a Symbol),
    Alternative(&'a Rule),
    MergeSequence,
    MergeAlternatives,
    Optional,
    Repeat { optional: bool, multiple: bool },
    Leave(SymbolId, usize),
}

// Every Visit produces one result. A fold merges this value into the preceding
// accumulator immediately. Leave publishes that result only if the cycle
// counter did not advance between entering and finishing the symbol.
impl Resolver<'_> {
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
                        let sequence = matches!(symbol, Symbol::Sequence(_));
                        results.push(TargetSet {
                            optional: sequence || items.is_empty(),
                            ..Default::default()
                        });
                        for child in items.iter().rev() {
                            tasks.extend([
                                if sequence {
                                    MergeSequence
                                } else {
                                    MergeAlternatives
                                },
                                Visit(child),
                            ]);
                        }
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
                            results.push(TargetSet::default());
                            for rule in rules.iter().rev() {
                                tasks.extend([MergeAlternatives, Alternative(rule)]);
                            }
                        }
                    }
                },
                Alternative(rule) => {
                    results.push(TargetSet::empty_optional());
                    for (pos, child) in rule.rhs.iter().enumerate().rev() {
                        if !rule.fields.iter().any(|(_, slot)| *slot == pos) {
                            tasks.extend([MergeSequence, Visit(child)]);
                        }
                    }
                }
                MergeSequence | MergeAlternatives => {
                    if let Some(value) = results.pop()
                        && let Some(acc) = results.last_mut()
                    {
                        if matches!(task, MergeSequence) {
                            merge_sequence(acc, value);
                        } else {
                            acc.union_into(value);
                        }
                    }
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
                        self.symbols.record(
                            (id, exclude_anonymous),
                            value,
                            1 + value.targets.len(),
                        );
                    }
                }
            }
        }
        debug_assert_eq!(results.len(), 1);
        self.symbols.finish_root();
        results.pop().unwrap_or_else(TargetSet::empty_optional)
    }
}

// A binding is optional if any alternative omits it or admits it
// optionally. This fold only needs the accumulated map and one arm.
fn merge_alternative<'g>(combined: &mut Fields<'g>, arm: Fields<'g>, first: bool) {
    for (name, value) in combined.iter_mut() {
        value.optional |= !arm.contains_key(name);
    }
    for (name, mut value) in arm {
        if let Some(existing) = combined.get_mut(name) {
            existing.union_into(value);
        } else {
            value.optional |= !first;
            combined.insert(name, value);
        }
    }
}

// Co-occurring bindings guarantee presence if any one guarantees it.
// A second binding always makes this field potentially multiple.
pub(super) fn add_binding<'g>(acc: &mut Fields<'g>, name: &'g str, mut value: TargetSet) {
    if let Some(existing) = acc.get_mut(name) {
        existing.optional &= value.optional;
        value.optional = false;
        existing.multiple = true;
        existing.union_into(value);
    } else {
        acc.insert(name, value);
    }
}

// Hoisting follows transparent owners even when resolving that edge as
// a child would have excluded the field. It has its own path and cache.
enum Lift<'a> {
    Visit(&'a Symbol),
    Alternative(SymbolId, &'a Rule),
    MergeMember,
    MergeArm(bool),
    Recursive,
    Adjust { optional: bool, multiple: bool },
    Leave(SymbolId, usize),
}

type HoistUses<'g> = HashMap<SymbolId, (usize, Option<Fields<'g>>)>;

// Count incoming edges once per reachable rule, not once per derivation.
// A shared helper needs a local map only until its last incoming edge.
// Results kept from an earlier root are stable for this entire traversal.
fn hoist_uses<'g>(
    grammar: &'g Grammar,
    root: &Symbol,
    retained: &Memo<SymbolId, Fields<'g>>,
) -> HoistUses<'g> {
    let mut pending = vec![root];
    let mut uses = HashMap::new();
    while let Some(symbol) = pending.pop() {
        match symbol {
            Symbol::Optional(s) | Symbol::Repeat(s) | Symbol::RepeatOne(s) => pending.push(s),
            Symbol::Choice(items) | Symbol::Sequence(items) => pending.extend(items),
            Symbol::NonTerminal(id) if transparent(grammar, *id) && retained.get(id).is_none() => {
                let Some(rules) = grammar.rules.get(id) else {
                    continue;
                };
                let (count, _) = uses.entry(*id).or_insert((0, None));
                *count += 1;
                if *count == 1 {
                    pending.extend(rules.iter().flat_map(|rule| &rule.rhs));
                }
            }
            _ => {}
        }
    }
    uses
}

impl<'g> Resolver<'g> {
    pub(super) fn hoist(&mut self, grammar: &'g Grammar, root: &Symbol) -> Fields<'g> {
        use Lift::*;
        let mut uses = hoist_uses(grammar, root, &self.hoists);
        #[cfg(test)]
        let mut live_fields: usize = self.hoists.entries.values().map(Fields::len).sum();
        let mut active = HashSet::new();
        let mut cycles = 0;
        let mut tasks = vec![Visit(root)];
        let mut results: Vec<Fields<'g>> = Vec::new();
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
                        let sequence = matches!(symbol, Symbol::Sequence(_));
                        results.push(Fields::new());
                        for (i, child) in items.iter().enumerate().rev() {
                            tasks.extend([
                                if sequence {
                                    MergeMember
                                } else {
                                    MergeArm(i == 0)
                                },
                                Visit(child),
                            ]);
                        }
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
                        if let Some((count, saved)) = uses.get_mut(id) {
                            // A cut cycle may revisit an edge. Only acyclic
                            // results are ever installed in this slot.
                            *count = count.saturating_sub(1);
                            let known = if *count == 0 {
                                #[cfg(test)]
                                {
                                    live_fields -= saved.as_ref().map_or(0, Fields::len);
                                }
                                saved.take()
                            } else {
                                saved.clone()
                            };
                            if let Some(fields) = known {
                                results.push(fields);
                                continue;
                            }
                        }
                        active.insert(*id);
                        tasks.push(Leave(*id, cycles));
                        results.push(Fields::new());
                        for (i, rule) in rules.iter().enumerate().rev() {
                            tasks.extend([MergeArm(i == 0), Alternative(*id, rule)]);
                        }
                    }
                },
                Alternative(id, rule) => {
                    let mut direct = Fields::new();
                    for (field, position) in &rule.fields {
                        if let (Some(name), Some(member)) =
                            (grammar.fields.get(field), rule.rhs.get(*position))
                        {
                            let value = self.resolve(grammar, member, false);
                            add_binding(&mut direct, name, value);
                        }
                    }
                    results.push(direct);
                    if rule.rhs.contains(&Symbol::NonTerminal(id)) {
                        tasks.push(Recursive);
                    }
                    for member in rule.rhs.iter().rev() {
                        tasks.extend([MergeMember, Visit(member)]);
                    }
                }
                MergeMember | MergeArm(_) => {
                    if let Some(value) = results.pop()
                        && let Some(acc) = results.last_mut()
                    {
                        if let MergeArm(first) = task {
                            merge_alternative(acc, value, first);
                        } else {
                            for (name, member) in value {
                                add_binding(acc, name, member);
                            }
                        }
                    }
                }
                Recursive => {
                    if let Some(map) = results.last_mut() {
                        for field in map.values_mut() {
                            field.multiple = true;
                        }
                    }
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
                        if let Some((count, saved)) = uses.get_mut(&id)
                            && *count > 0
                        {
                            *saved = Some(fields.clone());
                            #[cfg(test)]
                            {
                                live_fields += fields.len();
                            }
                        } else if self.hoists.retained <= MEMO_BUDGET as u64 {
                            // Avoid filling a second, root-wide cache. Keep
                            // only recurring results for later root calls,
                            // with at most one overflow until finish_root.
                            let weight = fields
                                .values()
                                .fold(1usize, |sum, f| sum.saturating_add(1 + f.targets.len()));
                            if weight <= MEMO_BUDGET {
                                self.hoists.record(id, fields, weight);
                                #[cfg(test)]
                                if self.hoists.get(&id).is_some() {
                                    live_fields += fields.len();
                                }
                            }
                        }
                        #[cfg(test)]
                        {
                            self.peak_fields = self.peak_fields.max(live_fields);
                        }
                    }
                }
            }
        }
        debug_assert_eq!(results.len(), 1);
        self.hoists.finish_root();
        results.pop().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{FieldId, ProductionId};

    #[test]
    fn single_use_helpers_do_not_retain_copies_of_the_shared_fields() {
        let mut grammar = Grammar::new("fanout".into());
        grammar.fields.insert(FieldId(1), "part".into());
        let bag = SymbolId(2);
        let rule = |lhs, symbol, fields| Rule {
            lhs,
            rhs: vec![symbol],
            precedence: None,
            associativity: None,
            fields,
            production_id: ProductionId(0),
        };
        let leaf = Symbol::Terminal(SymbolId(1));
        grammar.add_rule(rule(bag, leaf.clone(), vec![(FieldId(1), 0)]));
        for i in 3..35 {
            grammar.add_rule(rule(SymbolId(i), Symbol::NonTerminal(bag), vec![]));
            grammar.add_rule(rule(SymbolId(i), Symbol::Epsilon, vec![]));
        }
        grammar.refresh_production_ids().unwrap();
        let mut resolver = Resolver::default();
        for i in 3..35 {
            let helper = SymbolId(i);
            let facts = resolver.hoist(&grammar, &Symbol::NonTerminal(helper));
            assert_eq!(
                facts["part"].targets.as_slice(),
                std::slice::from_ref(&leaf)
            );
            assert!(facts["part"].optional);
            assert!(!facts["part"].multiple);
            assert!(resolver.hoists.get(&helper).is_none());
        }
        assert!(resolver.hoists.get(&bag).is_some());
    }

    #[test]
    fn retained_fact_budget_evicts_in_insertion_order() {
        let mut memo = Memo::default();
        let remember = |cache: &mut Memo<u16, u16>, key: u16, weight| {
            // A second visit makes the result eligible for reuse.
            for _ in 0..2 {
                cache.record(key, &key, weight);
            }
            cache.finish_root();
        };
        for key in 0..3 {
            remember(&mut memo, key, MEMO_BUDGET / 2);
        }
        assert!(memo.get(&0).is_none());
        assert_eq!(memo.get(&1), Some(&1));
        assert_eq!(memo.get(&2), Some(&2));
        assert_eq!(memo.retained, MEMO_BUDGET as u64);
        remember(&mut memo, 3, MEMO_BUDGET + 1);
        assert_eq!(memo.entries.len(), 1);
        assert_eq!(memo.get(&3), Some(&3));
        // A smaller result can displace even the oversized value.
        remember(&mut memo, 4, 1);
        assert_eq!(memo.retained, 1);
        assert!(memo.get(&3).is_none());
        assert_eq!(memo.get(&4), Some(&4));
    }
    // The first and last arms of each layer share a suffix. Visiting the
    // intervening alternatives fills more than the entire retained cache.
    // Eviction during the fold would expand that suffix again at every fork.
    #[test]
    fn shared_dag_survives_a_sweep_larger_than_the_retained_budget() {
        use Symbol::{Epsilon, NonTerminal, Terminal};
        use adze_ir::{Token, TokenPattern};
        let mut g = Grammar::new("wide".into());
        let arm = |lhs, item| Rule {
            lhs,
            rhs: vec![item],
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        };
        let kind = SymbolId(100);
        let mut expected = vec![];
        for i in 1..=32 {
            let id = SymbolId(i);
            g.tokens.insert(
                id,
                Token {
                    name: format!("t{i}"),
                    pattern: TokenPattern::Regex(format!("t{i}")),
                    fragile: false,
                },
            );
            expected.push(Terminal(id));
            g.add_rule(arm(kind, Terminal(id)));
        }
        for i in 200..=2248 {
            g.add_rule(arm(SymbolId(i), NonTerminal(kind)));
            g.add_rule(arm(SymbolId(i), Epsilon));
        }
        let mut previous = SymbolId(200);
        for i in 3000..3004 {
            let id = SymbolId(i);
            g.add_rule(arm(id, NonTerminal(previous)));
            for wrapper in 201..=2248 {
                g.add_rule(arm(id, NonTerminal(SymbolId(wrapper))));
            }
            g.add_rule(arm(id, NonTerminal(previous)));
            previous = id;
        }
        g.refresh_production_ids().unwrap();
        let mut resolver = Resolver::default();
        let facts = resolver.resolve(&g, &NonTerminal(previous), true);
        assert!(facts.optional);
        assert!(!facts.multiple);
        assert_eq!(facts.targets.as_slice(), expected.as_slice());
        assert!(2048 * (1 + expected.len()) > MEMO_BUDGET);
        assert!(
            resolver.symbols.completions <= 2 * g.rules.len(),
            "{} completions for {} helper rules",
            resolver.symbols.completions,
            g.rules.len()
        );
        assert!(resolver.symbols.retained <= MEMO_BUDGET as u64);
    }
    // Each wrapper is read twice, but the second edge is its last.
    // The next wrapper must be able to reuse that space immediately.
    #[test]
    fn adjacent_shared_hoists_release_their_maps_before_the_next_pair() {
        let mut g = Grammar::new("paired".into());
        let rule = |lhs, rhs, fields| Rule {
            lhs,
            rhs,
            fields,
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        };
        let bag = SymbolId(3);
        for field in 0..16 {
            g.fields.insert(FieldId(field), format!("f{field}"));
        }
        g.add_rule(rule(
            bag,
            vec![Symbol::Terminal(SymbolId(1)); 16],
            (0..16).map(|i| (FieldId(i), usize::from(i))).collect(),
        ));
        let top = SymbolId(4);
        let mut pairs = Vec::new();
        for i in 10..42 {
            let helper = SymbolId(i);
            g.add_rule(rule(helper, vec![Symbol::NonTerminal(bag)], vec![]));
            g.add_rule(rule(helper, vec![Symbol::Terminal(SymbolId(2))], vec![]));
            pairs.extend([Symbol::NonTerminal(helper), Symbol::NonTerminal(helper)]);
        }
        g.add_rule(rule(top, pairs, vec![]));
        g.refresh_production_ids().unwrap();
        let mut resolver = Resolver::default();
        let facts = resolver.hoist(&g, &Symbol::NonTerminal(top));
        assert_eq!(facts.len(), 16);
        assert!(facts.values().all(|f| f.optional
            && f.multiple
            && f.targets.as_slice() == [Symbol::Terminal(SymbolId(1))]));
        assert!(
            resolver.peak_fields <= 32,
            "retained {} field entries for adjacent pairs",
            resolver.peak_fields
        );
    }
}
