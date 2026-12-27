use crate::{FirstFollowSets, GLRError};
use adze_ir::*;
use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// LR(1) item for GLR parsing
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LRItem {
    /// Owning rule for this item/state
    pub rule_id: RuleId,
    /// Position within the rule's RHS
    pub position: usize,
    /// Lookahead symbol for LR(1) parsing
    pub lookahead: SymbolId,
}

impl LRItem {
    /// Construct an `LRItem` from its owning rule, dot position, and lookahead symbol.
    pub fn new(rule_id: RuleId, position: usize, lookahead: SymbolId) -> Self {
        Self {
            rule_id,
            position,
            lookahead,
        }
    }

    /// Check if this item is at the end of the rule (reduce item)
    pub fn is_reduce_item(&self, grammar: &Grammar) -> bool {
        grammar
            .rule_by_id(self.rule_id)
            .is_some_and(|rule| self.reduces(rule))
    }

    pub(crate) fn reduces(&self, rule: &Rule) -> bool {
        self.position >= rule.rhs.len() || matches!(rule.rhs.as_slice(), [Symbol::Epsilon])
    }

    fn advanced(&self) -> Self {
        Self::new(self.rule_id, self.position + 1, self.lookahead)
    }

    /// Get the symbol after the dot (next symbol to parse)
    pub fn next_symbol<'a>(&self, grammar: &'a Grammar) -> Option<&'a Symbol> {
        if let Some(rule) = grammar.rule_by_id(self.rule_id) {
            rule.rhs.get(self.position)
        } else {
            None
        }
    }
}

/// Scoped to one construction. Grammar is mutable between calls, and production
/// metadata can be shared across alternatives, so neither is a cache key.
pub(crate) struct RuleIndex<'g> {
    ordered: Vec<&'g Rule>,
    by_lhs: FxHashMap<SymbolId, Vec<RuleId>>,
}

impl<'g> RuleIndex<'g> {
    pub(crate) fn new(grammar: &'g Grammar) -> Result<Self, GLRError> {
        let count = grammar.rules.values().map(Vec::len).sum::<usize>();
        if count > usize::from(u16::MAX) + 1 {
            return Err(GLRError::StateMachine(
                "Rule ID overflow in LR(1) collection".into(),
            ));
        }
        let mut ordered = Vec::with_capacity(count);
        let mut by_lhs: FxHashMap<_, Vec<_>> = FxHashMap::default();
        for (id, rule) in grammar.all_rules_with_ids() {
            // Kernel construction orders symbol keys. Refuse composites
            // before comparing two arbitrarily deep source trees. This
            // check includes unreachable alternatives in the indexed table.
            if rule.rhs.iter().any(|symbol| match symbol {
                Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) => false,
                Symbol::Epsilon => rule.rhs.len() != 1,
                _ => true,
            }) {
                return Err(GLRError::ComplexSymbolsNotNormalized {
                    operation: "LR(1) construction".into(),
                });
            }
            ordered.push(rule);
            by_lhs.entry(rule.lhs).or_default().push(id);
        }
        Ok(Self { ordered, by_lhs })
    }

    pub(crate) fn get(&self, id: RuleId) -> Option<&'g Rule> {
        self.ordered.get(usize::from(id.0)).copied()
    }

    fn suffix(&self, item: &LRItem) -> Option<&'g [Symbol]> {
        self.get(item.rule_id)?.rhs.get(item.position..)
    }
}

/// Set of LR(1) items representing a parser state
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemSet {
    /// The LR(1) item set that defines this state's closure
    pub items: BTreeSet<LRItem>,
    /// Unique identifier for this state in the canonical collection
    pub id: StateId,
}

impl ItemSet {
    /// Create a new empty item set with the given state ID
    pub fn new(id: StateId) -> Self {
        Self {
            items: BTreeSet::new(),
            id,
        }
    }

    /// Add an LR(1) item to this item set
    pub fn add_item(&mut self, item: LRItem) {
        self.items.insert(item);
    }

    /// Compute closure of this item set
    pub fn closure(
        &mut self,
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
    ) -> Result<(), GLRError> {
        self.close(&RuleIndex::new(grammar)?, first_follow)
    }

    fn close(&mut self, rules: &RuleIndex<'_>, ff: &FirstFollowSets) -> Result<(), GLRError> {
        // Each newly inserted item has to expose its suffix only once.
        let mut pending: Vec<_> = self.items.iter().cloned().collect();
        let mut expanded = FxHashSet::default();
        while let Some(item) = pending.pop() {
            let Some([Symbol::NonTerminal(lhs), tail @ ..]) = rules.suffix(&item) else {
                continue;
            };
            let Some(alternatives) = rules.by_lhs.get(lhs) else {
                continue;
            };
            // FIRST(β a) depends on the parent, not the individual alternatives.
            // Expanding (B, b) always produces the same B → • γ, b items.
            let mut expand = |lookahead| {
                if expanded.insert((*lhs, lookahead)) {
                    for &rule in alternatives {
                        let next = LRItem::new(rule, 0, lookahead);
                        if self.items.insert(next.clone()) {
                            pending.push(next);
                        }
                    }
                }
            };
            if tail.is_empty() {
                expand(item.lookahead);
            } else {
                for bit in ff.first_with_lookahead(tail, item.lookahead)?.ones() {
                    expand(SymbolId(bit as u16));
                }
            }
        }
        Ok(())
    }

    /// Advance all items over one terminal, external or nonterminal and close
    /// the result. Requires a normalized grammar with representable rule IDs.
    pub fn goto(
        &self,
        symbol: &Symbol,
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
    ) -> ItemSet {
        let mut next = ItemSet::new(StateId(0));
        if !matches!(
            symbol,
            Symbol::Terminal(_) | Symbol::External(_) | Symbol::NonTerminal(_)
        ) {
            return next;
        }
        let Ok(rules) = RuleIndex::new(grammar) else {
            return next;
        };
        let alias = match symbol {
            Symbol::Terminal(id) => Some(Symbol::External(*id)),
            Symbol::External(id) if grammar.externals.iter().any(|e| e.symbol_id == *id) => {
                Some(Symbol::Terminal(*id))
            }
            _ => None,
        };
        for item in &self.items {
            if let Some([next_symbol, ..]) = rules.suffix(item)
                && (next_symbol == symbol || Some(next_symbol) == alias.as_ref())
            {
                next.add_item(item.advanced());
            }
        }
        if next.close(&rules, first_follow).is_err() {
            next.items.clear();
        }
        next
    }

    /// Distinct transitions in the same Symbol order as the reference scan.
    /// The source is sorted and the dot always advances by exactly one, so the
    /// members of each spelling's kernel are already sorted and distinct.
    fn kernels<'g>(&self, rules: &RuleIndex<'g>) -> BTreeMap<&'g Symbol, Vec<LRItem>> {
        let mut kernels: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut has_external = false;
        for item in &self.items {
            if let Some([symbol, ..]) = rules.suffix(item) {
                has_external |= matches!(symbol, Symbol::External(_));
                kernels.entry(symbol).or_default().push(item.advanced());
            }
        }
        // A scanner token can also carry ordinary token metadata. When both
        // spellings occur in one state the table has only one (state, ID)
        // transition. Combine those kernels before interning the target.
        // Keep the old discovery order in every state without an overlap.
        if has_external {
            let shared: Vec<_> = kernels
                .keys()
                .filter_map(|symbol| match symbol {
                    Symbol::External(id) if kernels.contains_key(&Symbol::Terminal(*id)) => {
                        Some(*id)
                    }
                    _ => None,
                })
                .collect();
            for id in shared {
                if let Some(external) = kernels.remove(&Symbol::External(id))
                    && let Some(kernel) = kernels.get_mut(&Symbol::Terminal(id))
                {
                    kernel.extend(external);
                    kernel.sort_unstable();
                }
            }
        }
        kernels
    }
}

/// Canonical collection of LR(1) item sets.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "strict_docs", allow(missing_docs))]
pub struct ItemSetCollection {
    /// States in breadth-first discovery order, indexed by state ID.
    pub sets: Vec<ItemSet>,
    /// Transitions over both terminal and nonterminal symbols.
    pub goto_table: IndexMap<(StateId, SymbolId), StateId>,
    /// Terminal classification of the symbols used by transitions.
    pub symbol_is_terminal: IndexMap<SymbolId, bool>,
}

impl ItemSetCollection {
    /// Build the collection from an explicitly augmented, normalized grammar.
    /// This compatibility API returns no states on construction failure. Use
    /// [`crate::build_lr1_automaton`] on the original grammar for diagnostics.
    pub fn build_canonical_collection_augmented(
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
        augmented_start: SymbolId,
        _original_start: SymbolId,
        eof_symbol: SymbolId,
    ) -> Self {
        Self::from_grammar(grammar, first_follow, Some(augmented_start), eof_symbol)
    }

    /// Build a collection from the grammar's analysis start, with lookahead 0.
    /// This compatibility API returns no states on construction failure. Use
    /// [`crate::build_lr1_automaton`] for a checked parse table.
    pub fn build_canonical_collection(grammar: &Grammar, first_follow: &FirstFollowSets) -> Self {
        Self::from_grammar(
            grammar,
            first_follow,
            crate::grammar_start::analysis_start_symbol(grammar),
            SymbolId(0),
        )
    }

    fn from_grammar(
        grammar: &Grammar,
        ff: &FirstFollowSets,
        start: Option<SymbolId>,
        eof: SymbolId,
    ) -> Self {
        // An absent seed would otherwise produce one empty initial state,
        // even when the grammar explicitly requests an unresolvable rule.
        if grammar.explicit_start_symbol().is_some() && grammar.start_symbol().is_none() {
            return Self::empty();
        }
        RuleIndex::new(grammar)
            .and_then(|rules| Self::try_build(&rules, ff, start, eof))
            .unwrap_or_else(|_err| {
                debug_trace!("LR(1) construction failed: {_err}");
                Self::empty()
            })
    }

    fn empty() -> Self {
        Self {
            sets: Vec::new(),
            goto_table: IndexMap::new(),
            symbol_is_terminal: IndexMap::new(),
        }
    }

    pub(crate) fn try_build(
        rules: &RuleIndex<'_>,
        ff: &FirstFollowSets,
        start: Option<SymbolId>,
        eof: SymbolId,
    ) -> Result<Self, GLRError> {
        let mut initial = ItemSet::new(StateId(0));
        if let Some(seeds) = start.and_then(|lhs| rules.by_lhs.get(&lhs)) {
            for &id in seeds {
                initial.add_item(LRItem::new(id, 0, eof));
            }
        }
        initial.close(rules, ff)?;
        debug_trace!("Initial LR(1) state: {:?}", initial.items);
        let mut sets = vec![initial];
        let mut goto_table = IndexMap::new();
        let mut symbol_is_terminal = IndexMap::new();

        // Closure adds only dot-zero items. Every noninitial kernel consists
        // solely of advanced items, so it uniquely identifies the closed set.
        // Retain the full LR(1) lookahead. Never enumerate this map for IDs.
        let mut seen: FxHashMap<Vec<LRItem>, StateId> = FxHashMap::default();
        let mut position = 0;
        while let Some(current) = sets.get(position) {
            let source = current.id;
            for (symbol, kernel) in current.kernels(rules) {
                let (id, terminal) = match symbol {
                    Symbol::Terminal(id) | Symbol::External(id) => (*id, true),
                    Symbol::NonTerminal(id) => (*id, false),
                    Symbol::Epsilon => continue,
                    _ => {
                        return Err(GLRError::ComplexSymbolsNotNormalized {
                            operation: "LR(1) construction".into(),
                        });
                    }
                };
                let target = if let Some(&existing) = seen.get(&kernel) {
                    existing
                } else {
                    let id = next_state_id(sets.len())?;
                    let mut state = ItemSet {
                        id,
                        items: kernel.iter().cloned().collect(),
                    };
                    state.close(rules, ff)?;
                    sets.push(state);
                    seen.insert(kernel, id);
                    id
                };
                goto_table.insert((source, id), target);
                symbol_is_terminal.insert(id, terminal);
                debug_trace!("State {} GOTO {:?} -> {}", source.0, symbol, target.0);
            }
            position += 1;
        }
        Ok(Self {
            sets,
            goto_table,
            symbol_is_terminal,
        })
    }
}

fn next_state_id(count: usize) -> Result<StateId, GLRError> {
    // ParseTable::goto reserves u16::MAX for a missing transition.
    match u16::try_from(count) {
        Ok(id) if id != u16::MAX => Ok(StateId(id)),
        _ => Err(GLRError::StateMachine(
            "State ID overflow in LR(1) collection".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_state_id_capacity_is_checked_before_narrowing() {
        let last = usize::from(u16::MAX - 1);
        assert_eq!(next_state_id(last).unwrap(), StateId(u16::MAX - 1));
        assert!(matches!(
            next_state_id(last + 2),
            Err(GLRError::StateMachine(_))
        ));
        assert!(matches!(
            next_state_id(last + 1),
            Err(GLRError::StateMachine(_))
        ));
    }
}
