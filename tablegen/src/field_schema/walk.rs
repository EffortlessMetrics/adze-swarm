//! Explicit postorder folds over transparent helper graphs. Helpers that
//! refer to each other are solved together first, so a fold never meets an
//! open cycle and every helper's result can be reused.
use super::targets::TargetPool;
use super::{Shape, TargetSet, is_anonymous_target, shape};
use adze_ir::{Grammar, Rule, Symbol, SymbolId};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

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

impl<K: Copy + Eq + std::hash::Hash, V> Memo<K, V> {
    fn get(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }

    // On a hit the traversal returns without calling record.
    fn record(&mut self, key: K, weight: usize, value: impl FnOnce() -> V) {
        #[cfg(test)]
        {
            self.completions += 1;
        }
        if self.seen.insert(key) {
            return;
        }
        self.insert(key, weight, value());
    }

    fn insert(&mut self, key: K, weight: usize, value: V) {
        self.order.push_back((key, weight));
        self.retained += weight as u64;
        self.entries.insert(key, value);
    }

    // During one root walk each acyclic helper can complete at most
    // twice, and each group of recursive helpers is solved once. Do not evict between siblings: a wide intermediate branch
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

/// Groups of helpers below `root` that can reach themselves, each after the
/// groups that it uses. `edges` lists the helpers that one helper expands.
/// This is Tarjan's algorithm on an explicit stack.
fn recursive_groups(
    root: Vec<SymbolId>,
    mut edges: impl FnMut(SymbolId) -> Vec<SymbolId>,
) -> Vec<Vec<SymbolId>> {
    struct Open {
        id: SymbolId,
        number: usize,
        low: usize,
        next: Vec<SymbolId>,
        to_itself: bool,
    }
    let mut numbers = HashMap::new();
    let mut grouped = HashSet::new();
    let mut waiting = Vec::new();
    let mut groups = Vec::new();
    let mut path: Vec<Open> = Vec::new();
    for start in root {
        let mut enter = Some(start);
        loop {
            if let Some(id) = enter.take() {
                if let Some(&number) = numbers.get(&id) {
                    if let Some(top) = path.last_mut()
                        && !grouped.contains(&id)
                    {
                        top.low = top.low.min(number);
                        top.to_itself |= top.id == id;
                    }
                } else {
                    let number = numbers.len();
                    numbers.insert(id, number);
                    waiting.push(id);
                    path.push(Open {
                        id,
                        number,
                        low: number,
                        next: edges(id),
                        to_itself: false,
                    });
                }
            }
            let Some(top) = path.last_mut() else { break };
            enter = top.next.pop();
            if enter.is_some() {
                continue;
            }
            let Some(done) = path.pop() else { break };
            if let Some(parent) = path.last_mut() {
                parent.low = parent.low.min(done.low);
            }
            if done.low == done.number {
                let first = waiting.iter().rposition(|id| *id == done.id);
                let group = waiting.split_off(first.unwrap_or(waiting.len()));
                grouped.extend(group.iter().copied());
                if group.len() > 1 || done.to_itself {
                    groups.push(group);
                }
            }
        }
    }
    groups
}

// Every nonterminal in a raw symbol, composites included.
fn nonterminals<'a>(symbols: impl IntoIterator<Item = &'a Symbol>, found: &mut Vec<SymbolId>) {
    let mut work: Vec<_> = symbols.into_iter().collect();
    while let Some(symbol) = work.pop() {
        match symbol {
            Symbol::NonTerminal(id) => found.push(*id),
            Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                work.push(inner);
            }
            Symbol::Sequence(items) | Symbol::Choice(items) => work.extend(items),
            Symbol::Terminal(_) | Symbol::External(_) | Symbol::Epsilon => {}
        }
    }
}

fn weight(fields: &Fields) -> usize {
    fields
        .values()
        .fold(1usize, |sum, f| sum.saturating_add(1 + f.targets.len()))
}

#[derive(Default)]
pub(super) struct Resolver<'g> {
    symbols: Memo<(SymbolId, bool), TargetSet>,
    hoists: Memo<SymbolId, Rc<Fields<'g>>>,
    // Facts so far about the recursive group that is being solved.
    open_symbols: HashMap<SymbolId, TargetSet>,
    open_hoists: HashMap<SymbolId, Rc<Fields<'g>>>,
    #[cfg(test)]
    peak_fields: usize,
    #[cfg(test)]
    visits: usize,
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
    Start(TargetSet),
    Visit(&'a Symbol),
    Alternative(&'a Rule),
    MergeSequence,
    MergeAlternatives,
    Optional,
    Repeat { optional: bool, multiple: bool },
    Leave(SymbolId),
}

/// The tasks that compute a helper, last one first, or the value of a symbol
/// that is a child itself or contributes none.
fn helper_tasks(
    grammar: &Grammar,
    id: SymbolId,
    exclude_anonymous: bool,
) -> Result<Vec<Read<'_>>, TargetSet> {
    use Read::*;
    let leaf = || TargetSet::leaf(&Symbol::NonTerminal(id));
    if let Some(origin) = grammar.optional_origins.get(&id) {
        if exclude_anonymous
            && let Some(rule) = grammar
                .rules
                .get(&id)
                .and_then(|rules| rules.get(origin.present_alternative))
            && rule.fields.iter().any(|(_, slot)| *slot == 0)
            && matches!(rule.rhs.as_slice(), [item] if same_symbol(item, &origin.present))
        {
            return Err(TargetSet::empty_optional());
        }
        return Ok(vec![Optional, Visit(&origin.present)]);
    }
    if !transparent(grammar, id) {
        return Err(leaf());
    }
    let Some(rules) = grammar.rules.get(&id).filter(|rules| !rules.is_empty()) else {
        return Err(leaf());
    };
    if let Shape::Repeat { inner, .. } = shape(grammar, id) {
        // Ownership of the base, step item and recursive
        // edge are independent after field binding.
        let (mut base, mut step, mut recurs) = (false, false, false);
        for rule in rules {
            let unbound = |pos| !rule.fields.iter().any(|(_, slot)| *slot == pos);
            match rule.rhs.as_slice() {
                [item] => base = *item != Symbol::Epsilon && unbound(0),
                [first, _] => {
                    let item = usize::from(*first == Symbol::NonTerminal(id));
                    step = unbound(item);
                    recurs = unbound(1 - item);
                }
                _ => {}
            }
        }
        if !base && !step {
            return Err(TargetSet::empty_optional());
        }
        return Ok(vec![
            Repeat {
                optional: !base || (!recurs && !step),
                multiple: recurs && step,
            },
            Visit(inner),
        ]);
    }
    // Each unbound alternative contributes once. A
    // fully fielded arm is an empty sequence here.
    let mut tasks = Vec::with_capacity(1 + 2 * rules.len());
    for rule in rules.iter().rev() {
        tasks.extend([MergeAlternatives, Alternative(rule)]);
    }
    tasks.push(Start(TargetSet::default()));
    Ok(tasks)
}

fn unbound_children(rule: &Rule) -> impl DoubleEndedIterator<Item = &Symbol> {
    let bound = |pos| rule.fields.iter().any(|(_, slot)| *slot == pos);
    let children = rule.rhs.iter().enumerate();
    children.filter_map(move |(pos, child)| (!bound(pos)).then_some(child))
}

// Every Visit produces one result. A fold merges this value into the preceding
// accumulator immediately. Leave publishes the result of a helper.
impl Resolver<'_> {
    pub(super) fn resolve<'a>(
        &mut self,
        grammar: &'a Grammar,
        root: &'a Symbol,
        exclude_anonymous: bool,
    ) -> TargetSet {
        let mut start = Vec::new();
        nonterminals([root], &mut start);
        let groups = recursive_groups(start, |id| {
            let mut found = Vec::new();
            if self.symbols.get(&(id, exclude_anonymous)).is_none() {
                for task in helper_tasks(grammar, id, exclude_anonymous).unwrap_or_default() {
                    match task {
                        Read::Visit(symbol) => nonterminals([symbol], &mut found),
                        Read::Alternative(rule) => nonterminals(unbound_children(rule), &mut found),
                        _ => {}
                    }
                }
            }
            found
        });
        for group in &groups {
            self.solve_targets(grammar, group, exclude_anonymous);
        }
        let value = self.fold_targets(grammar, vec![Read::Visit(root)], exclude_anonymous);
        self.symbols.finish_root();
        value
    }

    /// Settle helpers that all reach each other. They share one set of
    /// targets, and another pass through the group can repeat any of them. A
    /// group without targets has nothing to repeat.
    /// Whether one can be left out starts as no and is raised until it holds.
    fn solve_targets(&mut self, grammar: &Grammar, group: &[SymbolId], exclude_anonymous: bool) {
        let fold = |resolver: &mut Self, id| {
            helper_tasks(grammar, id, exclude_anonymous)
                .map(|tasks| resolver.fold_targets(grammar, tasks, exclude_anonymous))
                .unwrap_or_else(|value| value)
        };
        let mut shared = TargetSet::default();
        self.open_symbols = group.iter().map(|id| (*id, shared.clone())).collect();
        for id in group {
            shared.targets.extend(fold(self, *id).targets);
        }
        shared.multiple = !shared.targets.is_empty();
        for value in self.open_symbols.values_mut() {
            value.clone_from(&shared);
        }
        let mut changed = true;
        while changed {
            changed = false;
            for id in group {
                if fold(self, *id).optional
                    && let Some(known) = self.open_symbols.get_mut(id)
                    && !known.optional
                {
                    known.optional = true;
                    changed = true;
                }
            }
        }
        for (id, value) in std::mem::take(&mut self.open_symbols) {
            let weight = 1 + value.targets.len();
            self.symbols.insert((id, exclude_anonymous), weight, value);
        }
    }

    fn fold_targets<'a>(
        &mut self,
        grammar: &'a Grammar,
        mut tasks: Vec<Read<'a>>,
        exclude_anonymous: bool,
    ) -> TargetSet {
        use Read::*;
        let mut targets = TargetPool::default();
        let mut results: Vec<TargetSet> = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                Start(value) => results.push(value),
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
                        let known = self.open_symbols.get(id);
                        if let Some(known) =
                            known.or_else(|| self.symbols.get(&(*id, exclude_anonymous)))
                        {
                            results.push(known.clone());
                            continue;
                        }
                        match helper_tasks(grammar, *id, exclude_anonymous) {
                            Ok(helper) => {
                                tasks.push(Leave(*id));
                                tasks.extend(helper);
                            }
                            Err(value) => results.push(value),
                        }
                    }
                },
                Alternative(rule) => {
                    results.push(TargetSet::empty_optional());
                    for child in unbound_children(rule).rev() {
                        tasks.extend([MergeSequence, Visit(child)]);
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
                Leave(id) => {
                    if let Some(value) = results.last() {
                        self.symbols.record(
                            (id, exclude_anonymous),
                            1 + value.targets.len(),
                            || {
                                let mut card = value.clone();
                                targets.share(&mut card.targets);
                                card
                            },
                        );
                    }
                }
            }
        }
        debug_assert_eq!(results.len(), 1);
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
    Start,
    Visit(&'a Symbol),
    Alternative(&'a Rule),
    MergeMember,
    MergeArm(bool),
    Adjust { optional: bool, multiple: bool },
    Leave(SymbolId),
}

/// Rules of a helper whose fields its owner shows.
fn helper_rules(grammar: &Grammar, id: SymbolId) -> Option<&[Rule]> {
    let rules = grammar.rules.get(&id)?;
    transparent(grammar, id).then_some(rules.as_slice())
}

/// The tasks that compute a helper's fields, last one first.
fn field_tasks(rules: &[Rule]) -> Vec<Lift<'_>> {
    let mut tasks = Vec::with_capacity(1 + 2 * rules.len());
    for (i, rule) in rules.iter().enumerate().rev() {
        tasks.extend([Lift::MergeArm(i == 0), Lift::Alternative(rule)]);
    }
    tasks.push(Lift::Start);
    tasks
}

/// Completed field maps of one root, shared where they are equal.
struct Workspace<'s, 'g> {
    selected: &'s [&'s str],
    limit: usize,
    maps: HashSet<Rc<Fields<'g>>>,
    targets: TargetPool,
    // Map entries and target slots that are not shared.
    used: usize,
    #[cfg(test)]
    entries: usize,
}

impl<'g> Workspace<'_, 'g> {
    fn share(&mut self, fields: &Fields<'g>) -> Rc<Fields<'g>> {
        if let Some(shared) = self.maps.get(fields) {
            return Rc::clone(shared);
        }
        // Hoisted alternatives may append the same token
        // to every field. Account for their distinct target sets,
        // sharing equal trees even across distinct maps.
        let mut shared = fields.clone();
        for field in shared.values_mut() {
            let slots = self.targets.share(&mut field.targets);
            self.used = self.used.saturating_add(slots);
        }
        let shared = Rc::new(shared);
        self.maps.insert(Rc::clone(&shared));
        self.used = self.used.saturating_add(fields.len());
        #[cfg(test)]
        {
            self.entries += fields.len();
        }
        shared
    }

    /// A range with a single name cannot be split further.
    fn is_full(&self) -> bool {
        self.used > self.limit && self.selected.len() != 1
    }
}

impl<'g> Resolver<'g> {
    pub(super) fn hoist(&mut self, grammar: &'g Grammar, root: &Symbol) -> Fields<'g> {
        self.hoist_bounded(grammar, root, MEMO_BUDGET)
    }

    // Hoisted fields combine independently by name. If even shared maps
    // fill the workspace, retry disjoint name ranges. A range has its own
    // resolver: a partial field set can never satisfy a complete lookup.
    // There are at most 2^16 helper IDs for a single name. Splitting
    // changes neither the target order nor the cycle cuts for that name.
    fn hoist_bounded(&mut self, grammar: &'g Grammar, root: &Symbol, limit: usize) -> Fields<'g> {
        let whole = self.hoist_part(grammar, root, &[], limit);
        self.open_hoists.clear();
        self.hoists.finish_root();
        if let Some(fields) = whole {
            return fields;
        }
        let mut names = grammar
            .fields
            .values()
            .map(String::as_str)
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        let mut ranges = vec![names.as_slice()];
        let mut answer = Fields::new();
        while let Some(range) = ranges.pop() {
            let mut partial = Self::default();
            if let Some(fields) = partial.hoist_part(grammar, root, range, limit) {
                answer.extend(fields);
            } else {
                let (left, right) = range.split_at(range.len() / 2);
                ranges.extend([right, left]);
            }
        }
        answer
    }

    // Empty selection means all names. Reserve the per-root workspace for
    // distinct completed maps only.
    fn hoist_part(
        &mut self,
        grammar: &'g Grammar,
        root: &Symbol,
        selected: &[&str],
        limit: usize,
    ) -> Option<Fields<'g>> {
        let mut start = Vec::new();
        nonterminals([root], &mut start);
        let groups = recursive_groups(start, |id| {
            let mut found = Vec::new();
            if self.hoists.get(&id).is_none() {
                for rule in helper_rules(grammar, id).into_iter().flatten() {
                    nonterminals(&rule.rhs, &mut found);
                }
            }
            found
        });
        let mut space = Workspace {
            selected,
            limit,
            maps: HashSet::new(),
            targets: TargetPool::default(),
            used: 0,
            #[cfg(test)]
            entries: 0,
        };
        for group in &groups {
            self.solve_fields(grammar, group, &mut space)?;
        }
        self.fold_fields(grammar, vec![Lift::Visit(root)], &mut space)
    }

    /// Settle helpers that all reach each other. They hoist the same names
    /// with the same targets. A field starts as optional and single, and
    /// changes until every helper agrees with the ones it uses. So a field
    /// that is present only because another pass has it stays optional.
    fn solve_fields(
        &mut self,
        grammar: &'g Grammar,
        group: &[SymbolId],
        space: &mut Workspace<'_, 'g>,
    ) -> Option<()> {
        self.open_hoists = group.iter().map(|id| (*id, Rc::default())).collect();
        let mut shared = Fields::new();
        for id in group {
            let tasks = field_tasks(helper_rules(grammar, *id)?);
            for (name, found) in self.fold_fields(grammar, tasks, space)? {
                let known = shared.entry(name).or_insert_with(|| TargetSet {
                    optional: true,
                    ..Default::default()
                });
                known.targets.extend(found.targets);
            }
        }
        // Equal maps share storage from the start, because a large group can
        // have as many fields as helpers.
        let shared = self.keep_fields(&shared, space)?;
        for fields in self.open_hoists.values_mut() {
            *fields = Rc::clone(&shared);
        }
        let mut changed = true;
        while changed {
            changed = false;
            for id in group {
                let tasks = field_tasks(helper_rules(grammar, *id)?);
                let fields = self.fold_fields(grammar, tasks, space)?;
                if self
                    .open_hoists
                    .get(id)
                    .is_some_and(|known| **known != fields)
                {
                    let fields = self.keep_fields(&fields, space)?;
                    self.open_hoists.insert(*id, fields);
                    changed = true;
                }
            }
        }
        for (id, fields) in std::mem::take(&mut self.open_hoists) {
            self.hoists.insert(id, weight(&fields), fields);
        }
        Some(())
    }

    /// Store a map once in the workspace, unless that is full.
    fn keep_fields(
        &mut self,
        fields: &Fields<'g>,
        space: &mut Workspace<'_, 'g>,
    ) -> Option<Rc<Fields<'g>>> {
        let shared = space.share(fields);
        #[cfg(test)]
        {
            self.peak_fields = self.peak_fields.max(space.entries);
        }
        (!space.is_full()).then_some(shared)
    }

    fn fold_fields<'a>(
        &mut self,
        grammar: &'g Grammar,
        mut tasks: Vec<Lift<'a>>,
        space: &mut Workspace<'_, 'g>,
    ) -> Option<Fields<'g>>
    where
        'g: 'a,
    {
        use Lift::*;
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
                        if let Some(open) = self.open_hoists.get(id) {
                            results.push(open.as_ref().clone());
                        } else if let Some(known) = self.hoists.get(id) {
                            results.push(known.as_ref().clone());
                        } else if let Some(rules) = helper_rules(grammar, *id) {
                            #[cfg(test)]
                            {
                                self.visits += 1;
                            }
                            tasks.push(Leave(*id));
                            tasks.extend(field_tasks(rules));
                        } else {
                            results.push(Fields::new());
                        }
                    }
                },
                Start => results.push(Fields::new()),
                Alternative(rule) => {
                    let mut direct = Fields::new();
                    for (field, position) in &rule.fields {
                        if let (Some(name), Some(member)) =
                            (grammar.fields.get(field), rule.rhs.get(*position))
                            && (space.selected.is_empty()
                                || space.selected.binary_search(&name.as_str()).is_ok())
                        {
                            let value = self.resolve(grammar, member, false);
                            add_binding(&mut direct, name, value);
                        }
                    }
                    results.push(direct);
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
                Adjust { optional, multiple } => {
                    if let Some(fields) = results.last_mut() {
                        for item in fields.values_mut() {
                            item.optional |= optional;
                            item.multiple |= multiple && !item.targets.is_empty();
                        }
                    }
                }
                Leave(id) => {
                    if let Some(fields) = results.last() {
                        let weight = weight(fields);
                        self.hoists.record(id, weight, || space.share(fields));
                        #[cfg(test)]
                        {
                            self.peak_fields = self.peak_fields.max(space.entries);
                        }
                        if space.is_full() {
                            return None;
                        }
                    }
                }
            }
        }
        debug_assert_eq!(results.len(), 1);
        Some(results.pop().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field_schema::Targets;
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
                facts["part"].targets.to_vec().as_slice(),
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
                cache.record(key, weight, || key);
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
        assert_eq!(facts.targets.to_vec().as_slice(), expected.as_slice());
        assert!(2048 * (1 + expected.len()) > MEMO_BUDGET);
        assert!(
            resolver.symbols.completions <= 2 * g.rules.len(),
            "{} completions for {} helper rules",
            resolver.symbols.completions,
            g.rules.len()
        );
        assert!(resolver.symbols.retained <= MEMO_BUDGET as u64);
    }
    // Equivalent maps must share storage regardless of the distance
    // between the first and second visits to each helper.
    #[test]
    fn identical_hoists_share_storage() {
        for adjacent in [true, false] {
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
                pairs.push(Symbol::NonTerminal(helper));
                if adjacent {
                    pairs.push(Symbol::NonTerminal(helper));
                }
            }
            if !adjacent {
                pairs.extend_from_within(..);
            }
            g.add_rule(rule(top, pairs, vec![]));
            g.refresh_production_ids().unwrap();
            let mut resolver = Resolver::default();
            let facts = resolver.hoist(&g, &Symbol::NonTerminal(top));
            assert_eq!(facts.len(), 16);
            assert!(facts.values().all(|f| f.optional
                && f.multiple
                && f.targets.to_vec().as_slice() == [Symbol::Terminal(SymbolId(1))]));
            assert!(
                resolver.peak_fields <= 32,
                "retained {} field entries when adjacent={adjacent}",
                resolver.peak_fields
            );
        }
    }
    // Two visits to a recursive parent reach the same acyclic diamond.
    // An oversized, shared result must remain reusable within the walk.
    #[test]
    fn recurrent_parent_keeps_oversize_shared_descendants() {
        use Symbol::{NonTerminal, Terminal};
        let mut g = Grammar::new("recurrent".into());
        let rule = |lhs, rhs| Rule {
            lhs,
            rhs,
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        };
        let group = SymbolId(300);
        for i in 1..=257 {
            g.add_rule(rule(group, vec![Terminal(SymbolId(i))]));
        }
        let bag = SymbolId(301);
        let mut binding = rule(bag, vec![NonTerminal(group); 255]);
        for i in 0..255 {
            g.fields.insert(FieldId(i), format!("f{i}"));
            binding.fields.push((FieldId(i), usize::from(i)));
        }
        g.add_rule(binding);
        const { assert!(1 + 255 * (1 + 257) > MEMO_BUDGET) };
        let mut prev = bag;
        for i in 302..308 {
            let id = SymbolId(i);
            for prefix in [258, 259] {
                g.add_rule(rule(
                    id,
                    vec![Terminal(SymbolId(prefix)), NonTerminal(prev)],
                ));
            }
            prev = id;
        }
        let repeated = SymbolId(308);
        g.add_rule(rule(
            repeated,
            vec![NonTerminal(repeated), Terminal(SymbolId(260))],
        ));
        g.add_rule(rule(repeated, vec![NonTerminal(prev)]));
        let top = SymbolId(309);
        g.add_rule(rule(top, vec![NonTerminal(repeated); 2]));
        g.refresh_production_ids().unwrap();
        let mut resolver = Resolver::default();
        let facts = resolver.hoist(&g, &NonTerminal(top));
        assert_eq!(facts.len(), 255);
        assert!(
            facts
                .values()
                .all(|f| f.optional && f.multiple && f.targets.len() == 257)
        );
        assert!(
            resolver.visits <= 2 * g.rules.len(),
            "{} visits for {} helpers",
            resolver.visits,
            g.rules.len()
        );
    }
    #[test]
    fn partition_by_name_preserves_facts_and_never_publishes_partial_maps() {
        use Symbol::{NonTerminal, Terminal};
        let mut g = Grammar::new("partition".into());
        let rule = |lhs, rhs, fields| Rule {
            lhs,
            rhs,
            fields,
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        };
        let top = SymbolId(3);
        // Distinct IDs can refer to the same canonical name.
        for (i, name) in ["word", "value", "next", "word", "end"].iter().enumerate() {
            g.fields.insert(FieldId(i as u16), name.to_string());
        }
        let mut members = vec![];
        for i in 0..5 {
            let item = SymbolId(10 + i);
            g.add_rule(rule(
                item,
                vec![Terminal(SymbolId(30 + i))],
                vec![(FieldId(i), 0)],
            ));
            g.add_rule(rule(item, vec![Terminal(SymbolId(40 + i))], vec![]));
            members.extend([NonTerminal(item), NonTerminal(item)]);
        }
        g.add_rule(rule(top, members, vec![]));
        g.refresh_production_ids().unwrap();
        let mut resolver = Resolver::default();
        let expected = Resolver::default().hoist(&g, &NonTerminal(top));
        assert_eq!(expected.len(), 4);
        assert_eq!(
            expected["word"].targets.to_vec().as_slice(),
            [Terminal(SymbolId(30)), Terminal(SymbolId(33))]
        );
        assert!(expected.values().all(|f| f.optional && f.multiple));
        // Allow one field and its one target before forcing a split.
        let split = resolver.hoist_bounded(&g, &NonTerminal(top), 2);
        assert!(resolver.peak_fields > 1);
        assert_eq!(split, expected);
        assert_eq!(resolver.hoist(&g, &NonTerminal(top)), expected);
    }
    // Each choice appends the same token to every field of a large
    // shared bag. Counting only map keys misses all the private vectors.
    #[test]
    fn field_workspace_charges_distinct_target_storage() {
        use Symbol::{NonTerminal, Terminal};
        let mut g = Grammar::new("pressure".into());
        let rule = |lhs, rhs, fields| Rule {
            lhs,
            rhs,
            fields,
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        };
        let group = SymbolId(300);
        for i in 1..=128 {
            g.add_rule(rule(group, vec![Terminal(SymbolId(i))], vec![]));
        }
        let bag = SymbolId(301);
        let top = SymbolId(302);
        let fields = (0..32)
            .map(|i| {
                g.fields.insert(FieldId(i), format!("f{i}"));
                (FieldId(i), usize::from(i))
            })
            .collect::<Vec<_>>();
        g.add_rule(rule(bag, vec![NonTerminal(group); 32], fields.clone()));
        let mut chunks = vec![];
        for chunk in 0..4 {
            let mut alternatives = vec![];
            for j in 0..8 {
                let i = chunk * 8 + j;
                let extra = SymbolId(400 + i);
                let choice = SymbolId(500 + i);
                g.add_rule(rule(
                    extra,
                    vec![Terminal(SymbolId(200 + i)); 32],
                    fields.clone(),
                ));
                g.add_rule(rule(choice, vec![NonTerminal(bag)], vec![]));
                g.add_rule(rule(choice, vec![NonTerminal(extra)], vec![]));
                alternatives.push(NonTerminal(choice));
            }
            let id = SymbolId(600 + chunk);
            g.add_rule(rule(id, alternatives, vec![]));
            chunks.push(NonTerminal(id));
        }
        g.add_rule(rule(top, chunks, vec![]));
        g.refresh_production_ids().unwrap();
        let mut resolver = Resolver::default();
        let root = NonTerminal(top);
        let facts = resolver.hoist(&g, &root);
        assert_eq!(facts.len(), 32);
        assert!(
            facts
                .values()
                .all(|f| !f.optional && f.multiple && f.targets.len() == 160)
        );
        // Inspect the second root before its memo gets trimmed.
        let result = resolver.hoist_part(&g, &root, &[], MEMO_BUDGET);
        assert_eq!(result.as_ref(), Some(&facts));
        let slots = Targets::storage(
            resolver
                .hoists
                .entries
                .values()
                .flat_map(|map| map.values())
                .map(|f| &f.targets),
        );
        assert!(
            slots <= MEMO_BUDGET,
            "retained {slots} target slots before eviction"
        );
        let mut tight = Resolver::default();
        assert_eq!(tight.hoist(&g, &root), facts);
        assert!(
            tight.hoist_part(&g, &root, &[], 4096).is_none(),
            "distinct target storage must also split a range"
        );
    }
    // A single field cannot be divided into smaller ranges. Its many
    // suffixes must share the common group even during the final retry.
    #[test]
    fn singleton_range_shares_large_common_target_sets() {
        use Symbol::{NonTerminal, Terminal};
        for interleaved in [false, true] {
            let mut g = Grammar::new("singleton".into());
            let rule = |lhs, rhs, fields| Rule {
                lhs,
                rhs,
                fields,
                precedence: None,
                associativity: None,
                production_id: ProductionId(0),
            };
            let group = SymbolId(300);
            let odd = SymbolId(303);
            if interleaved {
                for i in 512..768 {
                    let arm = if i % 2 == 0 { group } else { odd };
                    g.add_rule(rule(arm, vec![Terminal(SymbolId(i))], vec![]));
                }
            } else {
                for i in 1..=128 {
                    g.add_rule(rule(group, vec![Terminal(SymbolId(i))], vec![]));
                }
            }
            let bag = SymbolId(301);
            let odd_bag = SymbolId(304);
            let top = SymbolId(302);
            g.fields.insert(FieldId(1), "f".into());
            let binding = vec![(FieldId(1), 0)];
            g.add_rule(rule(bag, vec![NonTerminal(group)], binding.clone()));
            if interleaved {
                g.add_rule(rule(odd_bag, vec![NonTerminal(odd)], binding.clone()));
            }
            let mut chunks = vec![];
            for j in 0..32 {
                let mut pairs = vec![];
                for k in 0..16 {
                    let id = SymbolId(1000 + j * 16 + k);
                    g.add_rule(rule(id, vec![NonTerminal(bag)], vec![]));
                    if interleaved {
                        g.add_rule(rule(id, vec![NonTerminal(odd_bag)], vec![]));
                    }
                    g.add_rule(rule(id, vec![Terminal(SymbolId(150 + j))], binding.clone()));
                    g.add_rule(rule(id, vec![Terminal(SymbolId(200 + k))], binding.clone()));
                    pairs.extend([NonTerminal(id), NonTerminal(id)]);
                }
                let chunk = SymbolId(400 + j);
                g.add_rule(rule(chunk, pairs, vec![]));
                chunks.push(NonTerminal(chunk));
            }
            g.add_rule(rule(top, chunks, vec![]));
            g.refresh_production_ids().unwrap();
            let root = NonTerminal(top);
            let mut resolver = Resolver::default();
            let facts = resolver.hoist_part(&g, &root, &["f"], MEMO_BUDGET).unwrap();
            assert_eq!(facts.len(), 1);
            assert!(!facts["f"].optional && facts["f"].multiple);
            assert_eq!(
                facts["f"].targets.len(),
                if interleaved { 304 } else { 176 }
            );
            let slots = Targets::storage(
                resolver
                    .hoists
                    .entries
                    .values()
                    .flat_map(|map| map.values())
                    .map(|f| &f.targets),
            );
            assert!(
                slots <= MEMO_BUDGET,
                "retained {slots} target slots in one field"
            );
            assert_eq!(Resolver::default().hoist(&g, &root), facts);
        }
    }

    type PlainRule = (u16, Vec<Symbol>, Vec<(FieldId, usize)>);
    fn grammar_of(fields: u16, rules: Vec<PlainRule>) -> Grammar {
        let mut g = Grammar::new("recursive".into());
        for i in 0..fields {
            g.fields.insert(FieldId(i), format!("f{i}"));
        }
        for (lhs, rhs, fields) in rules {
            g.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs,
                fields,
                precedence: None,
                associativity: None,
                production_id: ProductionId(0),
            });
        }
        g.refresh_production_ids().unwrap();
        g
    }

    // Hidden operator levels around a parenthesized first level. Following
    // every path through them doubles the work at each level.
    #[test]
    fn recursive_operator_levels_are_solved_once() {
        use Symbol::{NonTerminal, Terminal};
        const LEVELS: u16 = 60;
        let helper = |level| NonTerminal(SymbolId(100 + level));
        let token = |id| Terminal(SymbolId(id));
        let mut rules = vec![
            (100 + LEVELS, vec![token(1)], vec![]),
            (
                100 + LEVELS,
                vec![token(2), helper(0), token(3)],
                vec![(FieldId(LEVELS), 1)],
            ),
        ];
        for i in 0..LEVELS {
            let next = helper(i + 1);
            let pair = vec![helper(i), token(4), next.clone()];
            rules.push((100 + i, pair, vec![(FieldId(i), 0)]));
            rules.push((100 + i, vec![next], vec![]));
        }
        let g = grammar_of(LEVELS + 1, rules);
        let mut resolver = Resolver::default();
        let facts = resolver.hoist(&g, &helper(0));
        assert_eq!(facts.len(), usize::from(LEVELS) + 1);
        for fact in facts.values() {
            assert!(fact.optional && fact.multiple);
            assert_eq!(
                fact.targets.to_vec(),
                [1, 2, 3, 4].map(token),
                "operands of every level"
            );
        }
    }

    // Every helper uses every other one, so the number of paths is factorial.
    #[test]
    fn helpers_that_all_refer_to_each_other_are_solved_once() {
        use Symbol::{NonTerminal, Terminal};
        let ids = 100..130;
        let mut rules = vec![];
        for id in ids.clone() {
            rules.push((id, vec![Terminal(SymbolId(id - 99))], vec![(FieldId(0), 0)]));
            for other in ids.clone().filter(|other| *other != id) {
                rules.push((id, vec![NonTerminal(SymbolId(other))], vec![]));
            }
        }
        let g = grammar_of(1, rules);
        let mut resolver = Resolver::default();
        for id in ids {
            let facts = resolver.hoist(&g, &NonTerminal(SymbolId(id)));
            assert_eq!(facts["f0"].targets.len(), 30);
            assert!(facts["f0"].optional && !facts["f0"].multiple);
        }
    }

    // `_a: 'x' | '(' _a+ ')'` and a pair `_b: 'x' | '[' _c ']'`, `_c: _b _b`.
    // Only the inner pass shows that a second child or binding is possible.
    #[test]
    fn a_nested_pass_counts_toward_repetition() {
        use Symbol::{NonTerminal, Terminal};
        use adze_ir::{Token, TokenPattern};
        let helper = |id| NonTerminal(SymbolId(id));
        let token = |id| Terminal(SymbolId(id));
        let field = |slot| vec![(FieldId(0), slot)];
        let mut g = grammar_of(
            1,
            vec![
                (10, vec![token(1)], vec![]),
                (10, vec![token(2), helper(11), token(2)], vec![]),
                (11, vec![helper(10)], vec![]),
                (11, vec![helper(11), helper(10)], vec![]),
                (20, vec![token(1)], field(0)),
                (20, vec![token(2), helper(21), token(2)], vec![]),
                (21, vec![helper(20), helper(20)], vec![]),
            ],
        );
        for (id, pattern) in [
            (1, TokenPattern::Regex("x".into())),
            (2, TokenPattern::String("(".into())),
        ] {
            let name = format!("t{id}");
            let fragile = false;
            let token = Token {
                name,
                pattern,
                fragile,
            };
            g.tokens.insert(SymbolId(id), token);
        }
        let mut resolver = Resolver::default();
        for id in [10, 11] {
            let facts = resolver.resolve(&g, &helper(id), true);
            assert_eq!(facts.targets.to_vec(), [token(1)]);
            assert!(!facts.optional && facts.multiple, "{id}: {facts:?}");
        }
        for id in [20, 21] {
            let facts = resolver.hoist(&g, &helper(id));
            assert_eq!(facts["f0"].targets.to_vec(), [token(1)]);
            assert!(facts["f0"].multiple, "{id}");
        }
    }

    // Every helper of the ring binds its own field and passes on the others.
    #[test]
    fn a_ring_of_helpers_shares_its_field_maps() {
        use Symbol::{NonTerminal, Terminal};
        const SIZE: u16 = 200;
        let helper = |i| NonTerminal(SymbolId(1000 + i % SIZE));
        let mut rules = vec![];
        for i in 0..SIZE {
            let own = vec![Terminal(SymbolId(i))];
            rules.push((1000 + i, own, vec![(FieldId(i), 0)]));
            rules.push((1000 + i, vec![helper(i + 1)], vec![]));
        }
        let g = grammar_of(SIZE, rules);
        let mut resolver = Resolver::default();
        let facts = resolver.hoist(&g, &helper(0));
        assert_eq!(facts.len(), usize::from(SIZE));
        assert!(facts.values().all(|f| f.optional && !f.multiple));
        assert_eq!(resolver.peak_fields, usize::from(SIZE));
    }

    // `_value: value:'x' | '(' _value ')'` always holds one value, and
    // `_mark: '(' | '(' _mark* '('` holds no named child to repeat.
    #[test]
    fn a_recursive_wrapper_repeats_nothing() {
        use Symbol::{NonTerminal, Terminal};
        use adze_ir::{Token, TokenPattern};
        let helper = |id| NonTerminal(SymbolId(id));
        let token = |id| Terminal(SymbolId(id));
        let mut g = grammar_of(
            1,
            vec![
                (10, vec![token(1)], vec![(FieldId(0), 0)]),
                (10, vec![token(2), helper(10), token(2)], vec![]),
                (20, vec![helper(21), token(1)], vec![]),
                (21, vec![token(2)], vec![]),
                (21, vec![token(2), helper(22), token(2)], vec![]),
                (22, vec![Symbol::Epsilon], vec![]),
                (22, vec![helper(22), helper(21)], vec![]),
            ],
        );
        for (id, pattern) in [
            (1, TokenPattern::Regex("x".into())),
            (2, TokenPattern::String("(".into())),
        ] {
            let name = format!("t{id}");
            let fragile = false;
            let token = Token {
                name,
                pattern,
                fragile,
            };
            g.tokens.insert(SymbolId(id), token);
        }
        let mut resolver = Resolver::default();
        assert!(!resolver.hoist(&g, &helper(10))["f0"].multiple);
        let facts = resolver.resolve(&g, &helper(20), true);
        assert_eq!(facts.targets.to_vec(), [token(1)]);
        assert!(!facts.multiple && !facts.optional, "{facts:?}");
    }
}
