//! Restore which rules are in progress in a parser state.

use adze_glr_core::{Action, GotoIndexing, ParseTable, StateId};
use adze_ir::{Grammar, Rule, RuleId, Symbol, SymbolId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The rules in progress in a state.
///
/// A parse table does not keep its item sets. Every path into a state reads
/// the same symbols of the same rules, so one path is enough to restore them.
/// A large grammar has few states with a conflict, so only the states on the
/// way to those are restored.
pub(super) struct Kernels<'a> {
    rules: BTreeMap<RuleId, &'a Rule>,
    by_symbol: BTreeMap<SymbolId, Vec<RuleId>>,
    /// The state before each one on a shortest path, and the symbol between.
    arrivals: Vec<Option<(usize, &'a Symbol)>>,
    states: BTreeMap<usize, BTreeSet<(RuleId, usize)>>,
}

impl<'a> Kernels<'a> {
    pub(super) fn new(grammar: &'a Grammar, table: &ParseTable) -> Self {
        let rules: BTreeMap<RuleId, &Rule> = grammar.all_rules_with_ids().collect();
        let mut by_symbol: BTreeMap<SymbolId, Vec<RuleId>> = BTreeMap::new();
        for (id, rule) in &rules {
            by_symbol.entry(rule.lhs).or_default().push(*id);
        }
        let initial = usize::from(table.initial_state.0);
        let start = by_symbol.get(&table.start_symbol).into_iter().flatten();
        let start = start.map(|&rule| (rule, 0)).collect();
        Self {
            arrivals: arrivals(&rules, table, initial),
            states: BTreeMap::from([(initial, start)]),
            rules,
            by_symbol,
        }
    }

    /// Restore the rules in progress in `state`.
    fn restore(&mut self, state: usize) {
        let mut path = Vec::new();
        let mut known = state;
        while !self.states.contains_key(&known) {
            let Some(&Some((before, symbol))) = self.arrivals.get(known) else {
                return;
            };
            path.push((known, symbol));
            known = before;
        }
        for (state, symbol) in path.into_iter().rev() {
            let kernel = self.states.get(&known).into_iter().flatten().copied();
            let kernel = self.advance(kernel.collect(), symbol);
            self.states.insert(state, kernel);
            known = state;
        }
    }

    /// The rules in progress after `items` read `symbol`.
    fn advance(
        &self,
        mut items: Vec<(RuleId, usize)>,
        symbol: &Symbol,
    ) -> BTreeSet<(RuleId, usize)> {
        let mut advanced = BTreeSet::new();
        let mut opened = BTreeSet::new();
        while let Some((id, dot)) = items.pop() {
            let Some(next) = self.rules.get(&id).and_then(|rule| rule.rhs.get(dot)) else {
                continue;
            };
            if next == symbol {
                advanced.insert((id, dot + 1));
            }
            if let Symbol::NonTerminal(symbol) = next
                && opened.insert(*symbol)
            {
                let starts = self.by_symbol.get(symbol).into_iter().flatten();
                items.extend(starts.map(|&rule| (rule, 0)));
            }
        }
        advanced
    }

    /// Rules in progress in `state` that shift `token` next.
    pub(super) fn continuing(&mut self, state: usize, token: SymbolId) -> BTreeSet<RuleId> {
        self.restore(state);
        let mut found = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = self.states.get(&state).into_iter().flatten().collect();
        let mut opened: Vec<(RuleId, usize)> = Vec::new();
        loop {
            let next = pending.pop().copied().or_else(|| opened.pop());
            let Some((id, dot)) = next else { return found };
            let Some(rule) = self.rules.get(&id) else {
                continue;
            };
            let Some(symbol) = rule.rhs.get(dot) else {
                continue;
            };
            if !seen.insert((id, dot)) || !self.shifts(symbol, token) {
                continue;
            }
            // Before the first token only the start rule is in progress. If
            // it stands for another rule, the choice is between that rule's
            // alternatives.
            match (dot, rule.rhs.as_slice()) {
                (0, [Symbol::NonTerminal(target)]) => {
                    let rules = self.by_symbol.get(target).into_iter().flatten();
                    opened.extend(rules.map(|&rule| (rule, 0)));
                }
                _ => {
                    found.insert(id);
                }
            }
        }
    }

    /// Whether `token` can be shifted at the start of `symbol`. An empty rule
    /// in front of the token must be reduced first, so it doesn't count.
    fn shifts(&self, symbol: &Symbol, token: SymbolId) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![symbol];
        while let Some(symbol) = pending.pop() {
            match symbol {
                Symbol::Terminal(id) | Symbol::External(id) if *id == token => return true,
                Symbol::NonTerminal(id) if seen.insert(*id) => {
                    let rules = self.by_symbol.get(id).into_iter().flatten();
                    let rules = rules.filter_map(|rule| self.rules.get(rule));
                    pending.extend(rules.filter_map(|rule| rule.rhs.first()));
                }
                _ => {}
            }
        }
        false
    }
}

/// The first way into each state, going through the table from `initial`.
fn arrivals<'a>(
    rules: &BTreeMap<RuleId, &'a Rule>,
    table: &ParseTable,
    initial: usize,
) -> Vec<Option<(usize, &'a Symbol)>> {
    let symbols: BTreeSet<&Symbol> = rules.values().flat_map(|rule| &rule.rhs).collect();
    // Look up the columns once, not again for every state.
    let columns: Vec<_> = symbols
        .into_iter()
        .filter_map(|symbol| {
            let column = match symbol {
                Symbol::Terminal(id) | Symbol::External(id) => {
                    table.symbol_to_index.get(id).copied()?
                }
                Symbol::NonTerminal(id) => match table.goto_indexing {
                    GotoIndexing::NonterminalMap => table.nonterminal_to_index.get(id).copied()?,
                    GotoIndexing::DirectSymbolId => usize::from(id.0),
                },
                _ => return None,
            };
            Some((column, symbol))
        })
        .collect();

    let mut arrivals = vec![None; table.action_table.len()];
    let mut pending = VecDeque::from([initial]);
    while let Some(state) = pending.pop_front() {
        let actions = table.action_table.get(state);
        let gotos = table.goto_table.get(state);
        for &(column, symbol) in &columns {
            let mut arrive = |target: StateId| {
                // The marker for a missing GOTO is no state, so it has no slot.
                let target = usize::from(target.0);
                if let Some(slot @ None) = arrivals.get_mut(target)
                    && target != initial
                {
                    *slot = Some((state, symbol));
                    pending.push_back(target);
                }
            };
            if let Symbol::NonTerminal(_) = symbol {
                if let Some(target) = gotos.and_then(|row| row.get(column)) {
                    arrive(*target);
                }
            } else if let Some(cell) = actions.and_then(|row| row.get(column)) {
                for action in cell {
                    each_shift(action, &mut arrive);
                }
            }
        }
    }
    arrivals
}

fn each_shift(action: &Action, visit: &mut dyn FnMut(StateId)) {
    match action {
        Action::Shift(target) => visit(*target),
        Action::Fork(actions) => actions.iter().for_each(|action| each_shift(action, visit)),
        _ => {}
    }
}
