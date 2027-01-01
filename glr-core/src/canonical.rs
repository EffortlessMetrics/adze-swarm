//! Compact construction of the canonical LR(1) collection.
//!
//! A canonical automaton repeats the same dotted rules in many states that
//! differ only in their lookaheads. Listing every (rule, dot, lookahead)
//! triple costs millions of items for the grammar of a whole language. Here
//! a [`Shape`] holds everything that depends only on the dotted rules: the
//! closure, its transitions and the way lookaheads flow through it. A state
//! is a shape plus one lookahead set for each slot of that shape.
//!
//! States and transitions have the same order as in a construction that
//! closes each item set separately.

use crate::lr_items::{LRItem, RuleIndex, next_state_id};
use crate::{FirstFollowSets, GLRError, ItemSet, ItemSetCollection};
use adze_ir::{RuleId, StateId, Symbol, SymbolId};
use indexmap::IndexMap;
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};

/// A rule and the position of its dot.
pub(crate) type Core = (RuleId, usize);

/// A set of lookaheads, as bits over [`Lookaheads::symbols`].
type Bits = Box<[u64]>;

const WORD: usize = u64::BITS as usize;

fn union(into: &mut [u64], from: &[u64]) -> bool {
    let mut grew = false;
    for (into, from) in into.iter_mut().zip(from) {
        grew |= *from & !*into != 0;
        *into |= *from;
    }
    grew
}

/// Every symbol that can follow an item, in ascending order.
struct Lookaheads {
    symbols: Vec<SymbolId>,
    words: usize,
}

impl Lookaheads {
    fn new(rules: &RuleIndex<'_>, ff: &FirstFollowSets, eof: SymbolId) -> Self {
        let mut symbols = BTreeSet::from([eof]);
        for symbol in rules.rules().flat_map(|rule| &rule.rhs) {
            if let Symbol::Terminal(id) | Symbol::External(id) = symbol {
                symbols.insert(*id);
            }
        }
        for first in ff.first.values() {
            symbols.extend(first.ones().map(|bit| SymbolId(bit as u16)));
        }
        Self {
            words: symbols.len().div_ceil(WORD),
            symbols: symbols.into_iter().collect(),
        }
    }

    fn empty(&self) -> Bits {
        vec![0; self.words].into_boxed_slice()
    }

    fn insert(&self, set: &mut [u64], symbol: SymbolId) {
        if let Ok(index) = self.symbols.binary_search(&symbol)
            && let Some(word) = set.get_mut(index / WORD)
        {
            *word |= 1 << (index % WORD);
        }
    }

    /// One lookahead set of a state.
    fn slot<'a>(&self, sets: &'a [u64], slot: usize) -> &'a [u64] {
        let start = slot * self.words;
        sets.get(start..start + self.words).unwrap_or_default()
    }

    fn members<'a>(&'a self, set: &'a [u64]) -> impl Iterator<Item = SymbolId> + 'a {
        set.iter()
            .zip(self.symbols.chunks(WORD))
            .flat_map(|(&word, symbols)| {
                let mut rest = word;
                std::iter::from_fn(move || {
                    let bit = rest.trailing_zeros() as usize;
                    rest &= rest.wrapping_sub(1);
                    symbols.get(bit).copied()
                })
            })
    }
}

/// The lookaheads that a parent item gives to the nonterminal after its dot:
/// the tokens that can begin the rest of the parent, and the parent's own
/// lookaheads if that rest can be empty.
#[derive(Clone)]
struct Flow {
    first: Bits,
    passes: bool,
}

impl Flow {
    fn is_empty(&self) -> bool {
        !self.passes && self.first.iter().all(|word| *word == 0)
    }

    fn merge(&mut self, first: &[u64], passes: bool) -> bool {
        let grew = union(&mut self.first, first) | (passes && !self.passes);
        self.passes |= passes;
        grew
    }
}

/// A nonterminal in a closure whose lookaheads come from kernel items.
struct Entry {
    symbol: SymbolId,
    /// Source slot and what flows from it.
    sources: Vec<(usize, Flow)>,
    /// Slot of each member of the symbol's expansion, in the same order.
    targets: Vec<usize>,
}

struct Transition {
    symbol: SymbolId,
    terminal: bool,
    shape: usize,
    /// Slots of the lookaheads of each kernel item of the target. There are
    /// several if joined items lead to it.
    sources: Vec<Vec<usize>>,
}

/// The part of a state that does not depend on lookaheads.
///
/// Slots number the lookahead sets of a state. The first slots
/// belong to the kernel items, in order. Each nonterminal in the closure has one more
/// slot, because its alternatives always share their lookaheads. The initial
/// state has no kernel. Its slot zero holds the end of input.
struct Shape {
    /// Every item with the slot of its lookaheads, in item order.
    items: Vec<(Core, usize)>,
    slots: usize,
    entries: Vec<Entry>,
    /// Known once a state with this shape has been visited.
    transitions: Option<Vec<Transition>>,
    /// States with this shape, by the lookaheads of their kernel.
    states: FxHashMap<Bits, u32>,
}

struct State {
    shape: usize,
    lookaheads: Bits,
    /// One target per transition of the shape.
    targets: Vec<u32>,
}

/// The canonical LR(1) states of a grammar.
pub(crate) struct CanonicalCollection<'g> {
    rules: &'g RuleIndex<'g>,
    lookaheads: Lookaheads,
    shapes: Vec<Shape>,
    states: Vec<State>,
    /// Terminal classification of the symbols used by transitions.
    pub(crate) symbol_is_terminal: IndexMap<SymbolId, bool>,
}

impl<'g> CanonicalCollection<'g> {
    /// Build every state reachable from the alternatives of `start`, or fail
    /// if there are more than `limit`.
    pub(crate) fn build(
        rules: &'g RuleIndex<'g>,
        ff: &FirstFollowSets,
        start: Option<SymbolId>,
        eof: SymbolId,
        limit: usize,
    ) -> Result<Self, GLRError> {
        let lookaheads = Lookaheads::new(rules, ff, eof);
        let mut builder = Builder {
            rules,
            ff,
            lookaheads: &lookaheads,
            edges: FxHashMap::default(),
            expansions: FxHashMap::default(),
            shape_ids: FxHashMap::default(),
            shapes: Vec::new(),
        };
        builder.initial_shape(start.filter(|lhs| rules.alternatives(*lhs).is_some()))?;
        let mut end = lookaheads.empty();
        lookaheads.insert(&mut end, eof);
        let mut states = vec![builder.state(0, &end)];
        let mut symbol_is_terminal = IndexMap::new();

        let mut position = 0;
        while let Some(shape) = states.get(position).map(|state| state.shape) {
            let transitions = builder.transitions(shape)?;
            let mut targets = Vec::with_capacity(transitions.len());
            let mut kernel = Vec::new();
            for transition in &transitions {
                kernel.clear();
                if let Some(source) = states.get(position) {
                    for slots in &transition.sources {
                        let start = kernel.len();
                        kernel.resize(start + lookaheads.words, 0);
                        for slot in slots {
                            if let Some(into) = kernel.get_mut(start..) {
                                union(into, lookaheads.slot(&source.lookaheads, *slot));
                            }
                        }
                    }
                }
                let known = builder
                    .shapes
                    .get(transition.shape)
                    .and_then(|shape| shape.states.get(kernel.as_slice()));
                let target = if let Some(&existing) = known {
                    existing
                } else {
                    let id = next_state_id(states.len(), limit)?;
                    states.push(builder.state(transition.shape, &kernel));
                    if let Some(shape) = builder.shapes.get_mut(transition.shape) {
                        shape.states.insert(kernel.as_slice().into(), id);
                    }
                    id
                };
                targets.push(target);
                symbol_is_terminal.insert(transition.symbol, transition.terminal);
            }
            // Later states with this shape reuse its transitions.
            if let Some(shape) = builder.shapes.get_mut(shape) {
                shape.transitions = Some(transitions);
            }
            if let Some(state) = states.get_mut(position) {
                state.targets = targets;
            }
            position += 1;
        }
        let mut shapes = builder.shapes;
        // Only the search for new states needs these.
        for shape in &mut shapes {
            shape.states = FxHashMap::default();
            shape.entries = Vec::new();
        }
        Ok(Self {
            rules,
            lookaheads,
            shapes,
            states,
            symbol_is_terminal,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.states.len()
    }

    pub(crate) fn shape_count(&self) -> usize {
        self.shapes.len()
    }

    /// The shape of a state. States with one shape have the same dotted rules
    /// and leave through the same symbols.
    pub(crate) fn shape_of(&self, state: usize) -> Option<usize> {
        self.states.get(state).map(|state| state.shape)
    }

    /// Where a state leads, in the order of [`Self::symbols`].
    pub(crate) fn targets(&self, state: usize) -> &[u32] {
        self.states
            .get(state)
            .map_or(&[], |state| state.targets.as_slice())
    }

    /// The symbols that lead out of a shape.
    pub(crate) fn symbols(&self, shape: usize) -> impl Iterator<Item = SymbolId> + '_ {
        let transitions = self.shapes.get(shape).and_then(|s| s.transitions.as_ref());
        transitions.into_iter().flatten().map(|to| to.symbol)
    }

    /// Every (rule, dot) of a shape once, in item order, each with the slot of
    /// its lookaheads.
    pub(crate) fn cores(&self, shape: usize) -> &[(Core, usize)] {
        self.shapes.get(shape).map_or(&[], |shape| &shape.items)
    }

    /// Completed rules of a shape, each with the slot of its lookaheads.
    pub(crate) fn completed(&self, shape: usize) -> impl Iterator<Item = (RuleId, usize)> + '_ {
        self.cores(shape)
            .iter()
            .filter(|((rule, position), _)| {
                self.rules.get(*rule).is_some_and(|source| {
                    LRItem::new(*rule, *position, SymbolId(0)).reduces(source)
                })
            })
            .map(|((rule, _), slot)| (*rule, *slot))
    }

    /// The lookaheads in one slot of a state, as bits for [`Self::members`].
    pub(crate) fn lookaheads(&self, state: usize, slot: usize) -> &[u64] {
        self.states
            .get(state)
            .map_or(&[], |state| self.slot(state, slot))
    }

    /// Free the lookaheads, which take most of the memory. They read as empty
    /// sets from then on.
    pub(crate) fn forget_lookaheads(&mut self) {
        for state in &mut self.states {
            state.lookaheads = Bits::default();
        }
    }

    pub(crate) fn members<'a>(&'a self, set: &'a [u64]) -> impl Iterator<Item = SymbolId> + 'a {
        self.lookaheads.members(set)
    }

    /// List every item of every state. The collection must have been built
    /// with a limit that [`StateId`] can hold.
    pub(crate) fn expand(self) -> ItemSetCollection {
        ItemSetCollection {
            sets: self
                .numbered()
                .map(|(id, shape, state)| self.item_set(id, state, shape.items.iter().copied()))
                .collect(),
            goto_table: self
                .numbered()
                .flat_map(|(source, _, state)| {
                    self.symbols(state.shape)
                        .zip(&state.targets)
                        .map(move |(symbol, target)| ((source, symbol), StateId(*target as u16)))
                })
                .collect(),
            symbol_is_terminal: self.symbol_is_terminal,
        }
    }

    fn numbered(&self) -> impl Iterator<Item = (StateId, &Shape, &State)> {
        self.states.iter().enumerate().filter_map(|(id, state)| {
            Some((StateId(id as u16), self.shapes.get(state.shape)?, state))
        })
    }

    fn slot<'a>(&self, state: &'a State, slot: usize) -> &'a [u64] {
        self.lookaheads.slot(&state.lookaheads, slot)
    }

    fn item_set(
        &self,
        id: StateId,
        state: &State,
        items: impl Iterator<Item = (Core, usize)>,
    ) -> ItemSet {
        let items = items
            .flat_map(|((rule, position), slot)| {
                self.members(self.slot(state, slot))
                    .map(move |lookahead| LRItem::new(rule, position, lookahead))
            })
            .collect();
        ItemSet { items, id }
    }
}

struct Builder<'a, 'g> {
    rules: &'g RuleIndex<'g>,
    ff: &'a FirstFollowSets,
    lookaheads: &'a Lookaheads,
    /// Nonterminals that begin an alternative of the key.
    edges: FxHashMap<SymbolId, Vec<(SymbolId, Flow)>>,
    /// Closure of the key as if it had one symbolic lookahead.
    expansions: FxHashMap<SymbolId, Vec<(SymbolId, Flow)>>,
    shape_ids: FxHashMap<Vec<Core>, usize>,
    shapes: Vec<Shape>,
}

impl Builder<'_, '_> {
    fn flow(&self, tail: &[Symbol]) -> Result<Flow, GLRError> {
        let (first, passes) = self.ff.first_and_nullable(tail)?;
        let mut bits = self.lookaheads.empty();
        for bit in first.ones() {
            self.lookaheads.insert(&mut bits, SymbolId(bit as u16));
        }
        Ok(Flow {
            first: bits,
            passes,
        })
    }

    /// Nonterminals after the dots of `cores` that have alternatives.
    fn next_nonterminals(
        &self,
        cores: impl IntoIterator<Item = Core>,
    ) -> Result<Vec<(usize, SymbolId, Flow)>, GLRError> {
        let mut result = Vec::new();
        for (index, (rule, position)) in cores.into_iter().enumerate() {
            let rhs = self
                .rules
                .get(rule)
                .and_then(|rule| rule.rhs.get(position..));
            if let Some([Symbol::NonTerminal(symbol), tail @ ..]) = rhs
                && self.rules.alternatives(*symbol).is_some()
            {
                let flow = self.flow(tail)?;
                // An unproductive tail offers no lookahead, so it adds no item.
                if !flow.is_empty() {
                    result.push((index, *symbol, flow));
                }
            }
        }
        Ok(result)
    }

    fn prepare_expansion(&mut self, root: SymbolId) -> Result<(), GLRError> {
        if self.expansions.contains_key(&root) {
            return Ok(());
        }
        // A symbol is expanded again whenever its lookaheads grow.
        let mut members: IndexMap<SymbolId, Flow> = IndexMap::new();
        members.insert(
            root,
            Flow {
                first: self.lookaheads.empty(),
                passes: true,
            },
        );
        let mut pending = vec![root];
        while let Some(symbol) = pending.pop() {
            if !self.edges.contains_key(&symbol) {
                let alternatives = self.rules.alternatives(symbol).unwrap_or_default();
                let mut edges: IndexMap<SymbolId, Flow> = IndexMap::new();
                for (_, child, flow) in
                    self.next_nonterminals(alternatives.iter().map(|&rule| (rule, 0)))?
                {
                    if let Some(known) = edges.get_mut(&child) {
                        known.merge(&flow.first, flow.passes);
                    } else {
                        edges.insert(child, flow);
                    }
                }
                self.edges.insert(symbol, edges.into_iter().collect());
            }
            let (Some(edges), Some(parent)) =
                (self.edges.get(&symbol), members.get(&symbol).cloned())
            else {
                continue;
            };
            for (child, flow) in edges {
                let mut given = flow.clone();
                if flow.passes {
                    given.passes = parent.passes;
                    union(&mut given.first, &parent.first);
                }
                let grew = if let Some(known) = members.get_mut(child) {
                    known.merge(&given.first, given.passes)
                } else {
                    members.insert(*child, given);
                    true
                };
                if grew {
                    pending.push(*child);
                }
            }
        }
        self.expansions.insert(root, members.into_iter().collect());
        Ok(())
    }

    /// The state before any input. Its only source is the end of input.
    fn initial_shape(&mut self, start: Option<SymbolId>) -> Result<(), GLRError> {
        let flow = Flow {
            first: self.lookaheads.empty(),
            passes: true,
        };
        let sources = start.map(|start| (0, start, flow)).into_iter().collect();
        self.add_shape(&[], 1, sources)?;
        Ok(())
    }

    fn intern_shape(&mut self, kernel: Vec<Core>) -> Result<usize, GLRError> {
        if let Some(&known) = self.shape_ids.get(&kernel) {
            return Ok(known);
        }
        let sources = self.next_nonterminals(kernel.iter().copied())?;
        let id = self.add_shape(&kernel, kernel.len(), sources)?;
        self.shape_ids.insert(kernel, id);
        Ok(id)
    }

    fn add_shape(
        &mut self,
        kernel: &[Core],
        mut slots: usize,
        sources: Vec<(usize, SymbolId, Flow)>,
    ) -> Result<usize, GLRError> {
        let mut grouped: BTreeMap<SymbolId, Vec<(usize, Flow)>> = BTreeMap::new();
        for (slot, symbol, flow) in sources {
            grouped.entry(symbol).or_default().push((slot, flow));
        }
        let mut items: Vec<_> = kernel.iter().copied().zip(0..).collect();
        let mut slot_of: FxHashMap<SymbolId, usize> = FxHashMap::default();
        let mut entries = Vec::with_capacity(grouped.len());
        for (symbol, sources) in grouped {
            self.prepare_expansion(symbol)?;
            let mut targets = Vec::new();
            for (member, _) in self.expansions.get(&symbol).into_iter().flatten() {
                let slot = *slot_of.entry(*member).or_insert_with(|| {
                    let alternatives = self.rules.alternatives(*member).unwrap_or_default();
                    items.extend(alternatives.iter().map(|&rule| ((rule, 0), slots)));
                    slots += 1;
                    slots - 1
                });
                targets.push(slot);
            }
            entries.push(Entry {
                symbol,
                sources,
                targets,
            });
        }
        items.sort_unstable();
        self.shapes.push(Shape {
            items,
            slots,
            entries,
            transitions: None,
            states: FxHashMap::default(),
        });
        Ok(self.shapes.len() - 1)
    }

    /// Take the transitions of a shape, computing them on first use. They are
    /// in [`Symbol`] order.
    fn transitions(&mut self, id: usize) -> Result<Vec<Transition>, GLRError> {
        let Some(shape) = self.shapes.get_mut(id) else {
            return Ok(Vec::new());
        };
        if let Some(known) = shape.transitions.take() {
            return Ok(known);
        }
        let rules = self.rules;
        let mut kernels: BTreeMap<&Symbol, BTreeMap<Core, Vec<usize>>> = BTreeMap::new();
        for &((rule, position), slot) in &shape.items {
            if let Some(symbol) = rules.get(rule).and_then(|rule| rule.rhs.get(position)) {
                let next = position + 1;
                kernels
                    .entry(symbol)
                    .or_default()
                    .entry((rules.stand_in(rule, next), next))
                    .or_default()
                    .push(slot);
            }
        }
        // A scanner token can also carry ordinary token metadata. When both
        // spellings occur in one state the table has only one (state, ID)
        // transition. Combine those kernels before interning the target.
        let shared: Vec<_> = kernels
            .keys()
            .filter_map(|symbol| match symbol {
                Symbol::External(id) if kernels.contains_key(&Symbol::Terminal(*id)) => Some(*id),
                _ => None,
            })
            .collect();
        for id in shared {
            if let Some(external) = kernels.remove(&Symbol::External(id))
                && let Some(kernel) = kernels.get_mut(&Symbol::Terminal(id))
            {
                for (core, slots) in external {
                    kernel.entry(core).or_default().extend(slots);
                }
            }
        }
        let mut transitions = Vec::with_capacity(kernels.len());
        for (symbol, kernel) in kernels {
            let (symbol, terminal) = match symbol {
                Symbol::Terminal(id) | Symbol::External(id) => (*id, true),
                Symbol::NonTerminal(id) => (*id, false),
                Symbol::Epsilon => continue,
                _ => {
                    return Err(GLRError::ComplexSymbolsNotNormalized {
                        operation: "LR(1) construction".into(),
                    });
                }
            };
            let (kernel, sources) = kernel.into_iter().unzip();
            transitions.push(Transition {
                symbol,
                terminal,
                shape: self.intern_shape(kernel)?,
                sources,
            });
        }
        Ok(transitions)
    }

    /// Close a kernel whose lookaheads are `kernel`, one set per kernel slot.
    fn state(&self, id: usize, kernel: &[u64]) -> State {
        let words = self.lookaheads.words;
        let Some(shape) = self.shapes.get(id) else {
            return State {
                shape: id,
                lookaheads: kernel.into(),
                targets: Vec::new(),
            };
        };
        let mut sets = Vec::with_capacity(shape.slots * words);
        sets.extend_from_slice(kernel);
        sets.resize(shape.slots * words, 0);
        let mut given = self.lookaheads.empty();
        for entry in &shape.entries {
            given.fill(0);
            for (slot, flow) in &entry.sources {
                union(&mut given, &flow.first);
                if flow.passes
                    && let Some(set) = kernel.get(slot * words..(slot + 1) * words)
                {
                    union(&mut given, set);
                }
            }
            let members = self.expansions.get(&entry.symbol).into_iter().flatten();
            for ((_, flow), slot) in members.zip(&entry.targets) {
                if let Some(set) = sets.get_mut(slot * words..(slot + 1) * words) {
                    union(set, &flow.first);
                    if flow.passes {
                        union(set, &given);
                    }
                }
            }
        }
        State {
            shape: id,
            lookaheads: sets.into_boxed_slice(),
            targets: Vec::new(),
        }
    }
}
