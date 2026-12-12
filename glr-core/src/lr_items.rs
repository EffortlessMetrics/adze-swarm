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
        self.position >= syntax_width(rule)
    }

    /// Get the symbol after the dot (next symbol to parse)
    pub fn next_symbol<'a>(&self, grammar: &'a Grammar) -> Option<&'a Symbol> {
        grammar.rule_by_id(self.rule_id)?.rhs.get(self.position)
    }

    fn advance(&self) -> Self {
        Self::new(self.rule_id, self.position + 1, self.lookahead)
    }
}

// A normalized empty alternative can be represented by a singleton epsilon
// marker. Neither the LR dot nor a reduction consumes a child in that case.
fn syntax_width(rule: &Rule) -> usize {
    match rule.rhs.as_slice() {
        [Symbol::Epsilon] => 0,
        rhs => rhs.len(),
    }
}

pub(crate) fn parse_rule(rule: &Rule) -> Result<crate::ParseRule, GLRError> {
    Ok(crate::ParseRule {
        lhs: rule.lhs,
        rhs_len: u16::try_from(syntax_width(rule))
            .map_err(|_| GLRError::StateMachine("Rule width exceeds u16".into()))?,
    })
}

/// Borrow the grammar in dense RuleId order once for the duration of a build.
/// ProductionId is metadata and may be shared by different alternatives.
pub(crate) struct RuleIndex<'g> {
    rules: Vec<&'g Rule>,
    alternatives: FxHashMap<SymbolId, Vec<RuleId>>,
}

impl<'g> RuleIndex<'g> {
    pub(crate) fn new(grammar: &'g Grammar) -> Result<Self, GLRError> {
        // all_rules_with_ids only yields representable IDs. The augmented
        // start rule must also fit, or it would silently disappear.
        let count = grammar.rules.values().map(Vec::len).sum::<usize>();
        if count > usize::from(u16::MAX) + 1 {
            return Err(GrammarError::RuleSpaceExhausted.into());
        }

        let mut rules = Vec::with_capacity(count);
        let mut alternatives = FxHashMap::<_, Vec<_>>::default();
        for (id, rule) in grammar.all_rules_with_ids() {
            rules.push(rule);
            alternatives.entry(rule.lhs).or_default().push(id);
        }
        Ok(Self {
            rules,
            alternatives,
        })
    }

    pub(crate) fn get(&self, id: RuleId) -> Option<&'g Rule> {
        self.rules.get(usize::from(id.0)).copied()
    }

    fn next(&self, item: &LRItem) -> Option<&'g Symbol> {
        self.get(item.rule_id)?.rhs.get(item.position)
    }

    fn ids(&self, symbol: SymbolId) -> &[RuleId] {
        self.alternatives.get(&symbol).map_or(&[], Vec::as_slice)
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
        let mut pending: Vec<_> = self.items.iter().cloned().collect();
        let mut expanded = FxHashSet::default();
        while let Some(item) = pending.pop() {
            let Some(rule) = rules.get(item.rule_id) else {
                continue;
            };
            let Some(&Symbol::NonTerminal(lhs)) = rule.rhs.get(item.position) else {
                continue;
            };
            let mut predict = |lookahead| {
                // All occurrences of this pair predict the same alternatives.
                if expanded.insert((lhs, lookahead)) {
                    for &id in rules.ids(lhs) {
                        let prediction = LRItem::new(id, 0, lookahead);
                        if self.items.insert(prediction.clone()) {
                            pending.push(prediction);
                        }
                    }
                }
            };

            // FIRST(β a) is independent of the predicted alternative.
            let suffix = &rule.rhs[item.position + 1..];
            match suffix {
                [] => predict(item.lookahead),
                [Symbol::Terminal(t) | Symbol::External(t), ..] => predict(*t),
                _ => {
                    let mut sequence = suffix.to_vec();
                    sequence.push(Symbol::Terminal(item.lookahead));
                    for index in ff.first_of_sequence(&sequence)?.ones() {
                        predict(SymbolId(index as u16));
                    }
                }
            }
        }
        Ok(())
    }

    /// Compute GOTO for a given symbol. Invalid inputs yield an empty set.
    pub fn goto(
        &self,
        symbol: &Symbol,
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
    ) -> ItemSet {
        let mut result = ItemSet::new(StateId(0));
        if !matches!(
            symbol,
            Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_)
        ) {
            return result;
        }
        let Ok(rules) = RuleIndex::new(grammar) else {
            return result;
        };
        result.items.extend(
            self.items
                .iter()
                .filter(|item| rules.next(item) == Some(symbol))
                .map(LRItem::advance),
        );
        if result.close(&rules, first_follow).is_err() {
            result.items.clear();
        }
        result
    }

    fn transitions<'g>(
        &self,
        rules: &RuleIndex<'g>,
    ) -> Result<BTreeMap<&'g Symbol, Vec<LRItem>>, GLRError> {
        // Group in one pass. BTreeMap preserves the established symbol order
        // and therefore breadth-first state numbers and transition order.
        let mut kernels = BTreeMap::<_, Vec<_>>::new();
        for item in &self.items {
            let Some(symbol) = rules.next(item) else {
                continue;
            };
            match symbol {
                Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) => {
                    kernels.entry(symbol).or_default().push(item.advance());
                }
                Symbol::Epsilon
                    if rules
                        .get(item.rule_id)
                        .is_some_and(|rule| item.reduces(rule)) => {}
                _ => {
                    return Err(GLRError::ComplexSymbolsNotNormalized {
                        operation: "LR(1) state construction".into(),
                    });
                }
            }
        }
        Ok(kernels)
    }
}

/// Collection of all LR(1) item sets (parser states)
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "strict_docs", allow(missing_docs))]
pub struct ItemSetCollection {
    /// All computed LR(1) item sets (parser states).
    pub sets: Vec<ItemSet>,
    /// GOTO transitions: `(from_state, symbol) -> to_state`.
    pub goto_table: IndexMap<(StateId, SymbolId), StateId>,
    /// Track which symbols in goto_table are terminals (true) vs non-terminals (false)
    pub symbol_is_terminal: IndexMap<SymbolId, bool>,
}

impl ItemSetCollection {
    /// Build the augmented LR(1) collection, returning an empty collection on error.
    /// Use [Self::try_build_canonical_collection_augmented] for diagnostics.
    pub fn build_canonical_collection_augmented(
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
        augmented_start: SymbolId,
        _original_start: SymbolId,
        eof_symbol: SymbolId,
    ) -> Self {
        Self::try_build_canonical_collection_augmented(
            grammar,
            first_follow,
            augmented_start,
            eof_symbol,
        )
        .unwrap_or_default()
    }

    /// Build the augmented collection, reporting normalized-grammar and capacity errors.
    pub fn try_build_canonical_collection_augmented(
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
        augmented_start: SymbolId,
        eof_symbol: SymbolId,
    ) -> Result<Self, GLRError> {
        Self::from_start(
            &RuleIndex::new(grammar)?,
            first_follow,
            Some(augmented_start),
            eof_symbol,
        )
    }

    /// Build the canonical LR(1) collection, returning an empty collection on error.
    /// Use [Self::try_build_canonical_collection] for diagnostics.
    ///
    /// # Examples
    ///
    /// ```
    /// use adze_glr_core::{FirstFollowSets, ItemSetCollection};
    /// use adze_ir::*;
    ///
    /// let mut grammar = Grammar::new("simple".into());
    /// let a = SymbolId(1);
    /// let s = SymbolId(10);
    ///
    /// grammar.tokens.insert(a, Token { name: "a".into(), pattern: TokenPattern::String("a".into()), fragile: false });
    /// grammar.rule_names.insert(s, "S".into());
    /// grammar.rules.insert(s, vec![
    ///     Rule { lhs: s, rhs: vec![Symbol::Terminal(a)], precedence: None, associativity: None, fields: vec![], production_id: ProductionId(0) },
    /// ]);
    ///
    /// let ff = FirstFollowSets::compute(&grammar).unwrap();
    /// let collection = ItemSetCollection::build_canonical_collection(&grammar, &ff);
    /// assert!(!collection.sets.is_empty(), "should have at least one state");
    /// ```
    pub fn build_canonical_collection(grammar: &Grammar, first_follow: &FirstFollowSets) -> Self {
        Self::try_build_canonical_collection(grammar, first_follow).unwrap_or_default()
    }

    /// Build the canonical collection, reporting normalized-grammar and capacity errors.
    pub fn try_build_canonical_collection(
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
    ) -> Result<Self, GLRError> {
        Self::from_start(
            &RuleIndex::new(grammar)?,
            first_follow,
            crate::grammar_start::analysis_start_symbol(grammar),
            SymbolId(0),
        )
    }

    pub(crate) fn from_start(
        rules: &RuleIndex<'_>,
        ff: &FirstFollowSets,
        start: Option<SymbolId>,
        eof: SymbolId,
    ) -> Result<Self, GLRError> {
        let mut collection = Self::default();
        let mut initial = ItemSet::new(StateId(0));
        if let Some(start) = start {
            for &id in rules.ids(start) {
                initial.add_item(LRItem::new(id, 0, eof));
            }
        }
        initial.close(rules, ff)?;
        collection.sets.push(initial);

        // Each GOTO kernel has positive dot positions. Closure adds only
        // position-zero items, so equal closed states have equal kernels
        // (including lookaheads), and no kernel can match the initial state.
        // Advancing an ordered subset preserves the full LRItem ordering.
        let mut seen = FxHashMap::default();
        let mut cursor = 0;
        while cursor < collection.sets.len() {
            let state = &collection.sets[cursor];
            let from = state.id;
            for (symbol, kernel) in state.transitions(rules)? {
                let to = if let Some(&id) = seen.get(&kernel) {
                    id
                } else {
                    let id = next_state_id(collection.sets.len())?;
                    let mut target = ItemSet::new(id);
                    target.items.extend(kernel.iter().cloned());
                    target.close(rules, ff)?;
                    seen.insert(kernel, id);
                    collection.sets.push(target);
                    id
                };

                let (id, terminal) = match symbol {
                    Symbol::Terminal(id) | Symbol::External(id) => (*id, true),
                    Symbol::NonTerminal(id) => (*id, false),
                    _ => unreachable!("only consumable symbols have transitions"),
                };
                collection.goto_table.insert((from, id), to);
                collection.symbol_is_terminal.insert(id, terminal);
            }
            cursor += 1;
        }
        Ok(collection)
    }
}

fn next_state_id(index: usize) -> Result<StateId, GLRError> {
    // ParseTable::goto reserves u16::MAX for a missing edge.
    if index >= usize::from(u16::MAX) {
        return Err(GLRError::StateMachine(
            "LR(1) state ID space exhausted".into(),
        ));
    }
    Ok(StateId(index as u16))
}
