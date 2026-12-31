use crate::canonical::CanonicalCollection;
use crate::{FirstFollowSets, GLRError};
use adze_ir::*;
use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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
    /// The rule that stands for each item, by rule and dot position. Empty
    /// while every item stands for itself.
    stand_ins: Vec<Vec<RuleId>>,
}

/// The symbols that an item of `rule` moves over. An empty rule may be
/// written as a lone [`Symbol::Epsilon`], which no dot ever passes.
fn symbols(rule: &Rule) -> &[Symbol] {
    match rule.rhs.as_slice() {
        [Symbol::Epsilon] => &[],
        symbols => symbols,
    }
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
        Ok(Self {
            ordered,
            by_lhs,
            stand_ins: Vec::new(),
        })
    }

    /// Treat items as one when they differ only in what was already read.
    ///
    /// Two items join if their rules have the same left side and length, the
    /// same symbols follow the dot, `alike` finds no other difference that
    /// matters from there on, and [`Self::order_groups`] lets one reduction
    /// stand for the other. An item at the start stays itself.
    pub(crate) fn join_items(&mut self, alike: impl Fn(&Rule, &Rule, usize) -> bool) {
        let groups = self.order_groups(|left, right| alike(left, right, left.rhs.len()));
        let mut known: FxHashMap<_, Vec<(RuleId, &Rule)>> = FxHashMap::default();
        self.stand_ins = (0..)
            .map(RuleId)
            .zip(self.ordered.iter().zip(groups))
            .map(|(id, (&rule, group))| {
                let mut stand_in = |position: usize| {
                    let known = known
                        .entry((group, symbols(rule).get(position..)))
                        .or_default();
                    let joined = known.iter().find(|(_, other)| alike(rule, other, position));
                    if let Some((joined, _)) = joined {
                        return *joined;
                    }
                    known.push((id, rule));
                    id
                };
                let after_first = (1..=symbols(rule).len()).map(&mut stand_in);
                std::iter::once(id).chain(after_first).collect()
            })
            .collect();
    }

    /// For each rule, the first rule whose reduction may stand for its own.
    ///
    /// Reductions of one state that nothing else ranks compete in the order
    /// of their rules. A rule therefore only joins an earlier one if no rule
    /// between the two can be complete at the same time as the later one.
    fn order_groups(&self, alike: impl Fn(&Rule, &Rule) -> bool) -> Vec<RuleId> {
        let mut last: FxHashMap<_, Vec<(RuleId, &Rule)>> = FxHashMap::default();
        let mut open: FxHashMap<_, Vec<(RuleId, &Rule)>> = FxHashMap::default();
        let mut last_empty = None;
        let rules = (0..).map(RuleId).zip(&self.ordered);
        rules
            .map(|(id, &rule)| {
                // An empty rule can be complete together with any other. It
                // has no item past the start that could join.
                if symbols(rule).is_empty() {
                    last_empty = Some(id);
                    return id;
                }
                // Every path into a state spells the same symbols backwards,
                // so two rules are complete together only if one ends with
                // the other.
                let rivals = last.entry(rule.rhs.last()).or_default();
                let mut rivals_after = rivals.iter().rev();
                let rival = rivals_after.find(|(_, other)| {
                    rule.rhs.ends_with(&other.rhs) || other.rhs.ends_with(&rule.rhs)
                });
                let rival = rival.map(|(id, _)| *id).max(last_empty);
                rivals.push((id, rule));

                // An empty rule pops nothing, however it is written.
                let popped = rule.rhs.iter().filter(|s| **s != Symbol::Epsilon).count();
                let open = open.entry((rule.lhs, popped)).or_default();
                match open.iter_mut().find(|(_, first)| alike(rule, first)) {
                    Some((first, _)) if rival.is_none_or(|rival| rival <= *first) => *first,
                    Some(group) => {
                        *group = (id, rule);
                        id
                    }
                    None => {
                        open.push((id, rule));
                        id
                    }
                }
            })
            .collect()
    }

    /// The rule that stands for `rule` once the dot is at `position`.
    pub(crate) fn stand_in(&self, rule: RuleId, position: usize) -> RuleId {
        let known = self.stand_ins.get(usize::from(rule.0));
        let known = known.and_then(|known| known.get(position));
        known.copied().unwrap_or(rule)
    }

    pub(crate) fn get(&self, id: RuleId) -> Option<&'g Rule> {
        self.ordered.get(usize::from(id.0)).copied()
    }

    pub(crate) fn alternatives(&self, lhs: SymbolId) -> Option<&[RuleId]> {
        self.by_lhs.get(&lhs).map(Vec::as_slice)
    }

    pub(crate) fn rules(&self) -> impl Iterator<Item = &'g Rule> + '_ {
        self.ordered.iter().copied()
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
            .and_then(|rules| {
                Ok(CanonicalCollection::build(&rules, ff, start, eof, MAX_STATES)?.expand())
            })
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
}

/// How many states [`StateId`] can number. [`ParseTable::goto`] reserves
/// `u16::MAX` for a missing transition.
///
/// [`ParseTable::goto`]: crate::ParseTable::goto
pub(crate) const MAX_STATES: usize = u16::MAX as usize;

/// Number the next state after `count` others, up to `limit` in total.
pub(crate) fn next_state_id(count: usize, limit: usize) -> Result<u32, GLRError> {
    match u32::try_from(count) {
        Ok(id) if count < limit => Ok(id),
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
        assert_eq!(
            next_state_id(last, MAX_STATES).unwrap(),
            u32::from(u16::MAX - 1)
        );
        assert!(matches!(
            next_state_id(last + 2, MAX_STATES),
            Err(GLRError::StateMachine(_))
        ));
        assert!(matches!(
            next_state_id(last + 1, MAX_STATES),
            Err(GLRError::StateMachine(_))
        ));
    }
}
