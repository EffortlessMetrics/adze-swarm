//! FIRST/FOLLOW set computation for normalized GLR grammars.

use crate::GLRError;
use adze_ir::*;
use fixedbitset::FixedBitSet;
use indexmap::IndexMap;
use std::collections::VecDeque;

const FIRST_FOLLOW_OPERATION: &str = "FIRST/FOLLOW computation";

/// Classify the source before expansion can move references to helper rules.
/// A token entry can describe a rule or a scanner token. A *reference* must
/// be executable with distinct input columns, goto columns and FOLLOW EOF.
/// Both LR builders consume exactly these sets, including RHS-only terminals.
pub(crate) struct InputSymbols {
    pub(crate) nonterminal_symbols: std::collections::BTreeSet<SymbolId>,
    pub(crate) external_symbols: std::collections::BTreeSet<SymbolId>,
    pub(crate) rhs_terminals: std::collections::BTreeSet<SymbolId>,
}

pub(crate) enum SymbolUse {
    FirstFollow,
    Table,
}

pub(crate) fn validate_input_symbols(
    grammar: &Grammar,
    purpose: SymbolUse,
) -> Result<InputSymbols, GLRError> {
    use std::collections::BTreeSet;

    let owners: BTreeSet<_> = grammar.all_rules().map(|rule| rule.lhs).collect();
    let mut externals = BTreeSet::new();
    let mut terminals = BTreeSet::new();
    for external in &grammar.externals {
        let id = external.symbol_id;
        if owners.contains(&id) || !externals.insert(id) {
            return Err(GLRError::InvalidSymbolState {
                operation: format!(
                    "analysis of grammar '{}', external token '{}' uses symbol {}. Assign each scanner slot a unique symbol ID distinct from all rule owners",
                    grammar.name, external.name, id.0,
                ),
            });
        }
    }

    let mut pending = Vec::new();
    for rule in grammar.all_rules() {
        pending.extend(rule.rhs.iter().rev());
        while let Some(symbol) = pending.pop() {
            let (id, kind) = match symbol {
                Symbol::Terminal(id) => (*id, "a terminal"),
                Symbol::External(id) => (*id, "an external token"),
                Symbol::NonTerminal(id) if !owners.contains(id) => {
                    let defined_as = if grammar.tokens.contains_key(id) {
                        "token"
                    } else if externals.contains(id) {
                        "external token"
                    } else if matches!(purpose, SymbolUse::FirstFollow) {
                        // Partial grammars can ask for FIRST on a forward
                        // reference. It contributes no tokens. Executable
                        // tables still require an actual goto owner.
                        continue;
                    } else {
                        return Err(GLRError::InvalidSymbolState {
                            operation: format!(
                                "analysis of grammar '{}', rule {} uses symbol {} as a nonterminal with no rule. Define the symbol before building a table",
                                grammar.name, rule.lhs.0, id.0,
                            ),
                        });
                    };
                    return Err(GrammarError::SymbolCategoryMismatch {
                        symbol: *id,
                        referencing_rule: rule.lhs,
                        referenced_as: "nonterminal",
                        defined_as,
                    }
                    .into());
                }
                Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                    pending.push(inner.as_ref());
                    continue;
                }
                Symbol::Sequence(items) | Symbol::Choice(items) => {
                    pending.extend(items.iter().rev());
                    continue;
                }
                Symbol::NonTerminal(_) | Symbol::Epsilon => continue,
            };
            let reason = if id == SymbolId(0)
                && !owners.contains(&id)
                && !grammar.tokens.contains_key(&id)
                && !externals.contains(&id)
            {
                "undeclared symbol 0 denotes EOF"
            } else if owners.contains(&id) {
                // Preserve the typed IR error for a reference whose only
                // declaration is a rule.
                if matches!(symbol, Symbol::Terminal(_)) && !grammar.tokens.contains_key(&id) {
                    return Err(GrammarError::SymbolCategoryMismatch {
                        symbol: id,
                        referencing_rule: rule.lhs,
                        referenced_as: "terminal",
                        defined_as: "rule",
                    }
                    .into());
                }
                "the same symbol owns a rule and cannot supply a terminal column"
            } else if matches!(symbol, Symbol::External(_)) && !externals.contains(&id) {
                "no scanner slot declares that ID"
            } else {
                if matches!(symbol, Symbol::Terminal(_)) {
                    terminals.insert(id);
                }
                continue;
            };
            return Err(GLRError::InvalidSymbolState {
                operation: format!(
                    "analysis of grammar '{}', rule {} uses symbol {} as {kind}, but {reason}. Declare the input with a distinct symbol ID",
                    grammar.name, rule.lhs.0, id.0,
                ),
            });
        }
    }

    for id in &grammar.extras {
        // A lexical wrapper may be a nonterminal. No extra can name a
        // synthetic EOF or augmented start allocated after this check.
        if !(grammar.tokens.contains_key(id)
            || terminals.contains(id)
            || externals.contains(id)
            || owners.contains(id))
        {
            return Err(GLRError::InvalidSymbolState {
                operation: format!(
                    "analysis of grammar '{}', extra symbol {} must identify an existing token or rule",
                    grammar.name, id.0,
                ),
            });
        }
    }
    Ok(InputSymbols {
        nonterminal_symbols: owners,
        external_symbols: externals,
        rhs_terminals: terminals,
    })
}

/// FIRST/FOLLOW sets computation for GLR parsing
#[derive(Debug, Clone)]
pub struct FirstFollowSets {
    pub(crate) first: IndexMap<SymbolId, FixedBitSet>,
    pub(crate) follow: IndexMap<SymbolId, FixedBitSet>,
    pub(crate) nullable: FixedBitSet,
    #[allow(dead_code)]
    symbol_count: usize,
}

#[derive(Debug)]
struct FirstFollowBuilder<'grammar> {
    grammar: &'grammar Grammar,
    external_symbols: std::collections::BTreeSet<SymbolId>,
    first: IndexMap<SymbolId, FixedBitSet>,
    follow: IndexMap<SymbolId, FixedBitSet>,
    nullable: FixedBitSet,
    symbol_count: usize,
}

/// Rules waiting to add to their sets. A rule returns only when a set that it
/// reads has grown, so a long chain of rules settles without a sweep over the
/// whole grammar per link. Sets only grow, so the order does not matter.
struct RuleQueue<'grammar> {
    waiting: VecDeque<usize>,
    rules: Vec<(&'grammar Rule, bool)>,
    readers: IndexMap<SymbolId, Vec<usize>>,
}

impl<'grammar> RuleQueue<'grammar> {
    /// `reads` reports each symbol whose sets a rule depends on.
    fn new(grammar: &'grammar Grammar, reads: impl Fn(&Rule, &mut dyn FnMut(SymbolId))) -> Self {
        let rules: Vec<_> = grammar.all_rules().map(|rule| (rule, true)).collect();
        let mut readers: IndexMap<SymbolId, Vec<usize>> = IndexMap::new();
        for (index, (rule, _)) in rules.iter().enumerate() {
            reads(rule, &mut |id| readers.entry(id).or_default().push(index));
        }
        Self {
            waiting: (0..rules.len()).collect(),
            rules,
            readers,
        }
    }

    fn next(&mut self) -> Option<&'grammar Rule> {
        let (rule, queued) = self.rules.get_mut(self.waiting.pop_front()?)?;
        *queued = false;
        Some(*rule)
    }

    fn changed(&mut self, symbol: SymbolId) {
        for &index in self.readers.get(&symbol).into_iter().flatten() {
            if let Some((_, queued)) = self.rules.get_mut(index)
                && !std::mem::replace(queued, true)
            {
                self.waiting.push_back(index);
            }
        }
    }
}

impl<'grammar> FirstFollowBuilder<'grammar> {
    fn new(
        grammar: &'grammar Grammar,
        external_symbols: std::collections::BTreeSet<SymbolId>,
    ) -> Self {
        let symbol_count = symbol_count(grammar);
        let mut first = IndexMap::new();
        let mut follow = IndexMap::new();

        for symbol_id in grammar
            .rules
            .keys()
            .chain(grammar.tokens.keys())
            .copied()
            .chain(grammar.externals.iter().map(|external| external.symbol_id))
        {
            first.insert(symbol_id, FixedBitSet::with_capacity(symbol_count));
            follow.insert(symbol_id, FixedBitSet::with_capacity(symbol_count));
        }

        Self {
            grammar,
            external_symbols,
            first,
            follow,
            nullable: FixedBitSet::with_capacity(symbol_count),
            symbol_count,
        }
    }

    fn compute(mut self) -> Result<FirstFollowSets, GLRError> {
        self.compute_first_sets()?;
        self.compute_follow_sets()?;

        Ok(FirstFollowSets {
            first: self.first,
            follow: self.follow,
            nullable: self.nullable,
            symbol_count: self.symbol_count,
        })
    }

    fn first_queue(&self) -> RuleQueue<'grammar> {
        RuleQueue::new(self.grammar, |rule, id| {
            rule.rhs
                .iter()
                .filter_map(|symbol| match symbol {
                    Symbol::NonTerminal(read) => Some(*read),
                    _ => None,
                })
                .for_each(id);
        })
    }

    fn compute_first_sets(&mut self) -> Result<(), GLRError> {
        let mut work = self.first_queue();
        while let Some(rule) = work.next() {
            if self.absorb_rule_first_set(rule)? {
                work.changed(rule.lhs);
            }
        }

        Ok(())
    }

    fn absorb_rule_first_set(&mut self, rule: &Rule) -> Result<bool, GLRError> {
        let mut changed = false;
        let mut rule_nullable = true;

        for symbol in &rule.rhs {
            match symbol {
                Symbol::Terminal(id) => {
                    changed |= insert_symbol(&mut self.first, rule.lhs, *id);
                    rule_nullable = false;
                    break;
                }
                Symbol::NonTerminal(id) => {
                    changed |= union_symbol_set(&mut self.first, rule.lhs, *id);

                    if !self.nullable.contains(id.0 as usize) {
                        rule_nullable = false;
                        break;
                    }
                }
                Symbol::External(id) => {
                    changed |= insert_symbol(&mut self.first, rule.lhs, *id);
                    rule_nullable = false;
                    break;
                }
                Symbol::Epsilon => {
                    // Epsilon doesn't contribute to FIRST set but keeps the rule nullable.
                }
                Symbol::Optional(_)
                | Symbol::Repeat(_)
                | Symbol::RepeatOne(_)
                | Symbol::Choice(_)
                | Symbol::Sequence(_) => return Err(complex_symbol_error()),
            }
        }

        if rule_nullable && !self.nullable.contains(rule.lhs.0 as usize) {
            self.nullable.insert(rule.lhs.0 as usize);
            changed = true;
        }

        Ok(changed)
    }

    fn compute_follow_sets(&mut self) -> Result<(), GLRError> {
        self.seed_start_follow_set();

        let mut work = RuleQueue::new(self.grammar, |rule, id| id(rule.lhs));
        while let Some(rule) = work.next() {
            if self.propagate_left_recursive_follow(rule) {
                work.changed(rule.lhs);
            }
            self.propagate_rule_follow_sets(rule, |id| work.changed(id))?;
        }

        Ok(())
    }

    fn seed_start_follow_set(&mut self) {
        if let Some(start_symbol) = crate::grammar_start::analysis_start_symbol(self.grammar)
            && let Some(follow_set) = self.follow.get_mut(&start_symbol)
        {
            // Public grammar IDs and compact table columns are distinct
            // domains. Preserve the historical FOLLOW bit unless zero is
            // declared. symbol_count reserves one spare bit above every
            // possible input, including when u16::MAX is in use.
            let zero = SymbolId(0);
            let declared =
                self.grammar.tokens.contains_key(&zero) || self.external_symbols.contains(&zero);
            follow_set.insert(if declared { self.symbol_count - 1 } else { 0 });
        }
    }

    fn propagate_left_recursive_follow(&mut self, rule: &Rule) -> bool {
        // Special handling for rules of the form A -> A B (left recursion).
        if rule.rhs.len() >= 2
            && let (Symbol::NonTerminal(first_id), Symbol::NonTerminal(second_id)) =
                (&rule.rhs[0], &rule.rhs[1])
            && *first_id == rule.lhs
        {
            return union_symbol_set_from(&mut self.follow, rule.lhs, &self.first, *second_id);
        }

        false
    }

    fn propagate_rule_follow_sets(
        &mut self,
        rule: &Rule,
        mut on_change: impl FnMut(SymbolId),
    ) -> Result<(), GLRError> {
        for (i, symbol) in rule.rhs.iter().enumerate() {
            let id = match symbol {
                Symbol::NonTerminal(id) | Symbol::External(id) => id,
                // The scanner has a single input column even when a rule
                // references it as a terminal. Keep both sets of suffixes.
                Symbol::Terminal(id) if self.external_symbols.contains(id) => id,
                _ => continue,
            };

            let remaining = &rule.rhs[i + 1..];
            let first_of_remaining =
                first_of_sequence_static(remaining, &self.first, &self.nullable)?;
            let mut changed = union_fixed_set(&mut self.follow, *id, &first_of_remaining);

            if sequence_is_nullable(remaining, &self.nullable)
                && let Some(lhs_follow) = self.follow.get(&rule.lhs).cloned()
            {
                changed |= union_fixed_set(&mut self.follow, *id, &lhs_follow);
            }
            if changed {
                on_change(*id);
            }
        }

        Ok(())
    }
}

impl FirstFollowSets {
    /// Compute FIRST/FOLLOW sets for the given grammar with automatic normalization.
    ///
    /// This method automatically normalizes complex symbols (Repeat, Choice, etc.) before computation.
    ///
    /// # Errors
    ///
    /// Rejects input symbols that collide with EOF or a rule owner before
    /// rewriting the grammar. Propagates IR normalization errors, including
    /// helper exhaustion, through [`GLRError::GrammarError`].
    ///
    /// # Examples
    ///
    /// ```
    /// use adze_glr_core::FirstFollowSets;
    /// use adze_ir::*;
    ///
    /// // Build a tiny grammar: E → a | E '+' E
    /// let mut grammar = Grammar::new("expr".into());
    /// let a = SymbolId(1);
    /// let plus = SymbolId(2);
    /// let e = SymbolId(10);
    ///
    /// grammar.tokens.insert(a, Token { name: "a".into(), pattern: TokenPattern::String("a".into()), fragile: false });
    /// grammar.tokens.insert(plus, Token { name: "+".into(), pattern: TokenPattern::String("+".into()), fragile: false });
    /// grammar.rule_names.insert(e, "E".into());
    /// grammar.rules.insert(e, vec![
    ///     Rule { lhs: e, rhs: vec![Symbol::Terminal(a)], precedence: None, associativity: None, fields: vec![], production_id: ProductionId(0) },
    ///     Rule { lhs: e, rhs: vec![Symbol::NonTerminal(e), Symbol::Terminal(plus), Symbol::NonTerminal(e)], precedence: None, associativity: None, fields: vec![], production_id: ProductionId(1) },
    /// ]);
    ///
    /// let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    /// // 'a' (SymbolId 1) should be in FIRST(E)
    /// assert!(ff.first(e).unwrap().contains(a.0 as usize));
    /// ```
    #[must_use = "computation result must be checked"]
    pub fn compute_normalized(grammar: &mut Grammar) -> Result<Self, GLRError> {
        let inputs = validate_input_symbols(grammar, SymbolUse::FirstFollow)?;
        // Normalize the grammar to convert complex symbols to simple rules
        grammar.try_normalize()?;

        // Now compute FIRST/FOLLOW sets on the normalized grammar
        FirstFollowBuilder::new(grammar, inputs.external_symbols).compute()
    }

    /// Compute FIRST/FOLLOW sets for the given grammar.
    ///
    /// Checks the same input symbol constraints as [`Self::compute_normalized`]
    /// and leaves the caller's grammar unchanged.
    ///
    /// # Examples
    ///
    /// ```
    /// use adze_glr_core::FirstFollowSets;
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
    /// assert!(ff.first(s).unwrap().contains(a.0 as usize));
    /// assert!(!ff.is_nullable(s));
    /// ```
    #[must_use = "computation result must be checked"]
    pub fn compute(grammar: &Grammar) -> Result<Self, GLRError> {
        let inputs = validate_input_symbols(grammar, SymbolUse::FirstFollow)?;
        let mut normalized_grammar = grammar.clone();
        // A refusal leaves the full source tree in the private snapshot.
        let result = normalized_grammar
            .try_normalize()
            .map_err(GLRError::from)
            .and_then(|_| {
                FirstFollowBuilder::new(&normalized_grammar, inputs.external_symbols).compute()
            });
        normalized_grammar.drop_iterative();
        result
    }

    /// Get FIRST set of a sequence of symbols
    #[must_use = "computation result must be checked"]
    pub fn first_of_sequence(&self, symbols: &[Symbol]) -> Result<FixedBitSet, GLRError> {
        first_of_sequence_static(symbols, &self.first, &self.nullable)
    }

    /// FIRST of a suffix followed by a lookahead, without cloning the suffix.
    pub(crate) fn first_with_lookahead(
        &self,
        suffix: &[Symbol],
        lookahead: SymbolId,
    ) -> Result<FixedBitSet, GLRError> {
        let end = Symbol::Terminal(lookahead);
        first_of_sequence_static(suffix.iter().chain([&end]), &self.first, &self.nullable)
    }

    /// FIRST of `suffix`, and whether all of it can be empty.
    pub(crate) fn first_and_nullable(
        &self,
        suffix: &[Symbol],
    ) -> Result<(FixedBitSet, bool), GLRError> {
        let first = first_of_sequence_static(suffix, &self.first, &self.nullable)?;
        Ok((first, sequence_is_nullable(suffix, &self.nullable)))
    }

    /// Get FIRST set for a symbol
    pub fn first(&self, symbol: SymbolId) -> Option<&FixedBitSet> {
        self.first.get(&symbol)
    }

    /// Get the FOLLOW set for a symbol. Input bits use public grammar IDs.
    /// EOF is bit zero unless a token or external declares ID zero. In that
    /// case EOF is the spare bit at `set.len() - 1`. Keep this index as
    /// `usize` since it can exceed the range of [`SymbolId`].
    pub fn follow(&self, symbol: SymbolId) -> Option<&FixedBitSet> {
        self.follow.get(&symbol)
    }

    /// Check if a symbol is nullable
    pub fn is_nullable(&self, symbol: SymbolId) -> bool {
        self.nullable.contains(symbol.0 as usize)
    }
}

fn symbol_count(grammar: &Grammar) -> usize {
    let max_rule_id = grammar.rules.keys().map(|id| id.0).max().unwrap_or(0);
    let max_token_id = grammar.tokens.keys().map(|id| id.0).max().unwrap_or(0);
    let max_external_id = grammar
        .externals
        .iter()
        .map(|external| external.symbol_id.0)
        .max()
        .unwrap_or(0);
    let max_rhs_id = grammar
        .rules
        .values()
        .flatten()
        .flat_map(|rule| rule.rhs.iter())
        .map(max_symbol_id)
        .max()
        .unwrap_or(0);

    // Widen before the capacity arithmetic: adding in the u16 domain wraps
    // (or panics in checked builds) for grammars using SymbolId(u16::MAX)
    // or u16::MAX - 1, collapsing the bitset capacity.
    let max_id = max_rule_id
        .max(max_token_id)
        .max(max_external_id)
        .max(max_rhs_id) as usize;
    max_id + 2
}

fn max_symbol_id(symbol: &Symbol) -> u16 {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => id.0,
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            max_symbol_id(inner)
        }
        Symbol::Choice(choices) => choices.iter().map(max_symbol_id).max().unwrap_or(0),
        Symbol::Sequence(seq) => seq.iter().map(max_symbol_id).max().unwrap_or(0),
        Symbol::Epsilon => 0,
    }
}

fn first_of_sequence_static<'a>(
    symbols: impl IntoIterator<Item = &'a Symbol>,
    first: &IndexMap<SymbolId, FixedBitSet>,
    nullable: &FixedBitSet,
) -> Result<FixedBitSet, GLRError> {
    let mut result = FixedBitSet::with_capacity(nullable.len());

    for symbol in symbols {
        match symbol {
            Symbol::Terminal(id) | Symbol::External(id) => {
                // Callers can append a lookahead above the grammar's largest
                // symbol. Grow only this result, preserving the nullable prefix.
                result.grow_and_insert(usize::from(id.0));
                break;
            }
            Symbol::Epsilon => {
                // Epsilon doesn't contribute to FIRST set, continue to next symbol
            }
            Symbol::NonTerminal(id) => {
                if let Some(symbol_first) = first.get(id) {
                    result.union_with(symbol_first);
                }

                if !nullable.contains(id.0 as usize) {
                    break;
                }
            }
            Symbol::Optional(_)
            | Symbol::Repeat(_)
            | Symbol::RepeatOne(_)
            | Symbol::Choice(_)
            | Symbol::Sequence(_) => return Err(complex_symbol_error()),
        }
    }

    Ok(result)
}

fn sequence_is_nullable(symbols: &[Symbol], nullable: &FixedBitSet) -> bool {
    symbols.iter().all(|symbol| match symbol {
        Symbol::Terminal(_) | Symbol::External(_) => false,
        Symbol::NonTerminal(id) => nullable.contains(id.0 as usize),
        Symbol::Epsilon => true,
        Symbol::Optional(_)
        | Symbol::Repeat(_)
        | Symbol::RepeatOne(_)
        | Symbol::Choice(_)
        | Symbol::Sequence(_) => {
            panic!("Complex symbols should be normalized before FIRST/FOLLOW computation");
        }
    })
}

fn insert_symbol(
    sets: &mut IndexMap<SymbolId, FixedBitSet>,
    destination: SymbolId,
    symbol: SymbolId,
) -> bool {
    let Some(destination_set) = sets.get_mut(&destination) else {
        return false;
    };

    if destination_set.contains(symbol.0 as usize) {
        return false;
    }

    destination_set.insert(symbol.0 as usize);
    true
}

fn union_symbol_set(
    sets: &mut IndexMap<SymbolId, FixedBitSet>,
    destination: SymbolId,
    source: SymbolId,
) -> bool {
    let Some(source_set) = sets.get(&source).cloned() else {
        return false;
    };

    union_fixed_set(sets, destination, &source_set)
}

fn union_symbol_set_from(
    destination_sets: &mut IndexMap<SymbolId, FixedBitSet>,
    destination: SymbolId,
    source_sets: &IndexMap<SymbolId, FixedBitSet>,
    source: SymbolId,
) -> bool {
    let Some(source_set) = source_sets.get(&source) else {
        return false;
    };

    union_fixed_set(destination_sets, destination, source_set)
}

fn union_fixed_set(
    sets: &mut IndexMap<SymbolId, FixedBitSet>,
    destination: SymbolId,
    source: &FixedBitSet,
) -> bool {
    let Some(destination_set) = sets.get_mut(&destination) else {
        return false;
    };

    let old_len = destination_set.count_ones(..);
    destination_set.union_with(source);
    destination_set.count_ones(..) > old_len
}

fn complex_symbol_error() -> GLRError {
    GLRError::ComplexSymbolsNotNormalized {
        operation: FIRST_FOLLOW_OPERATION.to_string(),
    }
}

#[cfg(test)]
mod queue_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn grammar_with_rules(
        rules: impl IntoIterator<Item = (SymbolId, &'static str, Vec<Vec<Symbol>>)>,
    ) -> Grammar {
        let mut grammar = Grammar::new("first_follow_test".to_string());
        let mut start_symbol = None;

        for (lhs, name, productions) in rules {
            if start_symbol.is_none() {
                start_symbol = Some(lhs);
            }
            grammar.rule_names.insert(lhs, name.to_string());
            for (index, rhs) in productions.into_iter().enumerate() {
                grammar.add_rule(Rule {
                    lhs,
                    rhs,
                    precedence: None,
                    associativity: None,
                    fields: vec![],
                    production_id: ProductionId(index as u16),
                });
            }
        }

        if let Some(start) = start_symbol {
            grammar.set_start_symbol(start);
        }

        grammar
    }

    fn add_token(grammar: &mut Grammar, id: SymbolId, name: &str) {
        grammar.tokens.insert(
            id,
            Token {
                name: name.to_string(),
                pattern: TokenPattern::String(name.to_string()),
                fragile: false,
            },
        );
    }

    fn assert_set_contains_exactly(set: &FixedBitSet, expected: &[SymbolId]) {
        let mut actual = set.ones().map(|id| SymbolId(id as u16)).collect::<Vec<_>>();
        let mut expected = expected.to_vec();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_first_follow_max_token_id_does_not_overflow_capacity() {
        // Public-entry witness from #982: SymbolId(u16::MAX) as a token used
        // to wrap the capacity to 1 and panic inside fixedbitset.
        let s = SymbolId(1);
        let max_token = SymbolId(u16::MAX);
        let mut grammar = grammar_with_rules([(s, "S", vec![vec![Symbol::Terminal(max_token)]])]);
        add_token(&mut grammar, max_token, "a");

        let sets = FirstFollowSets::compute(&grammar)
            .expect("high token IDs must compute without overflow");
        assert!(sets.first(s).unwrap().contains(max_token.0 as usize));
        assert!(
            sets.follow(s).unwrap().contains(0),
            "EOF bit must remain representable and distinct"
        );

        // Deterministic on recomputation.
        let again = FirstFollowSets::compute(&grammar).expect("recompute succeeds");
        assert!(again.first(s).unwrap().contains(max_token.0 as usize));
    }

    #[test]
    fn test_first_follow_max_minus_one_token_id_does_not_overflow_capacity() {
        let s = SymbolId(1);
        let near_max = SymbolId(u16::MAX - 1);
        let mut grammar = grammar_with_rules([(s, "S", vec![vec![Symbol::Terminal(near_max)]])]);
        add_token(&mut grammar, near_max, "a");

        let sets = FirstFollowSets::compute(&grammar)
            .expect("u16::MAX - 1 must not cross the capacity boundary");
        assert!(sets.first(s).unwrap().contains(near_max.0 as usize));
    }

    #[test]
    fn test_first_follow_max_lhs_and_rhs_only_ids_do_not_overflow_capacity() {
        let max_lhs = SymbolId(u16::MAX);
        let low = SymbolId(1);
        let rhs_only = SymbolId(u16::MAX - 2);
        let mut grammar = grammar_with_rules([
            (low, "S", vec![vec![Symbol::NonTerminal(max_lhs)]]),
            (max_lhs, "MaxRule", vec![vec![Symbol::Terminal(rhs_only)]]),
        ]);
        add_token(&mut grammar, rhs_only, "z");

        let sets = FirstFollowSets::compute(&grammar)
            .expect("high LHS/RHS IDs must compute without overflow");
        assert!(sets.first(low).unwrap().contains(rhs_only.0 as usize));
        assert!(sets.first(max_lhs).unwrap().contains(rhs_only.0 as usize));
        assert!(
            !sets.first(low).unwrap().contains(low.0 as usize),
            "high IDs must not alias low IDs through wraparound"
        );

        // The highest ID is also a valid explicit start. Only its FOLLOW
        // set should be seeded, even though the low rule was inserted first.
        grammar.set_start_symbol(max_lhs);
        let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        assert_set_contains_exactly(sets.first(max_lhs).unwrap(), &[rhs_only]);
        assert_set_contains_exactly(sets.follow(max_lhs).unwrap(), &[SymbolId(0)]);
        assert_set_contains_exactly(sets.follow(low).unwrap(), &[]);
    }

    #[test]
    fn test_first_follow_max_external_id_does_not_overflow_capacity() {
        let s = SymbolId(1);
        let max_external = SymbolId(u16::MAX);
        let mut grammar =
            grammar_with_rules([(s, "S", vec![vec![Symbol::External(max_external)]])]);
        grammar.externals.push(ExternalToken {
            name: "ext".to_string(),
            symbol_id: max_external,
        });

        let sets = FirstFollowSets::compute(&grammar)
            .expect("high external IDs must compute without overflow");
        assert!(sets.first(s).unwrap().contains(max_external.0 as usize));
    }

    #[test]
    fn test_nullable_prefix_allows_first_to_continue_to_next_symbol() {
        let s = SymbolId(10);
        let maybe_a = SymbolId(11);
        let a = SymbolId(1);
        let b = SymbolId(2);

        let mut grammar = grammar_with_rules([
            (
                s,
                "Program",
                vec![vec![Symbol::NonTerminal(maybe_a), Symbol::Terminal(b)]],
            ),
            (
                maybe_a,
                "MaybeA",
                vec![vec![Symbol::Terminal(a)], vec![Symbol::Epsilon]],
            ),
        ]);
        add_token(&mut grammar, a, "a");
        add_token(&mut grammar, b, "b");

        let sets = FirstFollowSets::compute(&grammar).expect("FIRST/FOLLOW computation succeeds");

        assert!(sets.is_nullable(maybe_a));
        assert!(!sets.is_nullable(s));
        assert_set_contains_exactly(sets.first(s).unwrap(), &[a, b]);
        assert_set_contains_exactly(sets.first(maybe_a).unwrap(), &[a]);
    }

    #[test]
    fn test_follow_propagates_first_of_suffix_and_lhs_follow_when_suffix_nullable() {
        let s = SymbolId(10);
        let item = SymbolId(11);
        let maybe_tail = SymbolId(12);
        let tail = SymbolId(1);

        let mut grammar = grammar_with_rules([
            (
                s,
                "Program",
                vec![vec![
                    Symbol::NonTerminal(item),
                    Symbol::NonTerminal(maybe_tail),
                ]],
            ),
            (item, "Item", vec![vec![Symbol::Epsilon]]),
            (
                maybe_tail,
                "MaybeTail",
                vec![vec![Symbol::Terminal(tail)], vec![Symbol::Epsilon]],
            ),
        ]);
        add_token(&mut grammar, tail, "tail");

        let sets = FirstFollowSets::compute(&grammar).expect("FIRST/FOLLOW computation succeeds");

        assert_set_contains_exactly(sets.follow(s).unwrap(), &[SymbolId(0)]);
        assert_set_contains_exactly(sets.follow(item).unwrap(), &[SymbolId(0), tail]);
        assert_set_contains_exactly(sets.follow(maybe_tail).unwrap(), &[SymbolId(0)]);
    }

    #[test]
    fn test_first_of_sequence_skips_epsilon_and_nullable_nonterminals() {
        let nullable = SymbolId(10);
        let a = SymbolId(1);
        let b = SymbolId(2);

        let mut grammar = grammar_with_rules([(nullable, "Program", vec![vec![Symbol::Epsilon]])]);
        add_token(&mut grammar, a, "a");
        add_token(&mut grammar, b, "b");

        let sets = FirstFollowSets::compute(&grammar).expect("FIRST/FOLLOW computation succeeds");
        let first = sets
            .first_of_sequence(&[
                Symbol::Epsilon,
                Symbol::NonTerminal(nullable),
                Symbol::Terminal(b),
            ])
            .expect("normalized sequence is accepted");

        assert!(sets.is_nullable(nullable));
        assert_set_contains_exactly(&first, &[b]);
    }

    #[test]
    fn test_sequence_lookahead_above_grammar_capacity() {
        let prefix = SymbolId(1);
        let token = SymbolId(2);
        let mut grammar = grammar_with_rules([(
            prefix,
            "Prefix",
            vec![vec![Symbol::Terminal(token)], vec![Symbol::Epsilon]],
        )]);
        add_token(&mut grammar, token, "x");
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        let high = SymbolId(u16::MAX);
        for lookahead in [Symbol::External(high), Symbol::Terminal(high)] {
            let first = sets
                .first_of_sequence(&[Symbol::NonTerminal(prefix), lookahead])
                .unwrap();
            assert_set_contains_exactly(&first, &[token, high]);
        }
        assert_set_contains_exactly(sets.first(prefix).unwrap(), &[token]);
    }

    #[test]
    fn test_closure_lookahead_above_grammar_capacity() {
        use crate::{ItemSet, LRItem};

        let child = SymbolId(2);
        let grammar = grammar_with_rules([
            (SymbolId(1), "S", vec![vec![Symbol::NonTerminal(child)]]),
            (child, "Child", vec![vec![Symbol::Epsilon]]),
        ]);
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        let mut items = ItemSet::new(StateId(0));
        let high = SymbolId(u16::MAX);
        items.add_item(LRItem::new(RuleId(0), 0, high));
        items.closure(&grammar, &sets).unwrap();
        assert_eq!(items.items.len(), 2);
        assert!(items.items.contains(&LRItem::new(RuleId(1), 0, high)));
    }

    #[test]
    fn test_complex_symbols_are_normalized_before_computation() {
        let s = SymbolId(10);
        let a = SymbolId(1);
        let b = SymbolId(2);

        let mut grammar = grammar_with_rules([(
            s,
            "Program",
            vec![vec![
                Symbol::Optional(Box::new(Symbol::Terminal(a))),
                Symbol::Choice(vec![Symbol::Terminal(a), Symbol::Terminal(b)]),
            ]],
        )]);
        add_token(&mut grammar, a, "a");
        add_token(&mut grammar, b, "b");

        let sets = FirstFollowSets::compute(&grammar).expect("normalization permits computation");

        assert!(!sets.is_nullable(s));
        assert_set_contains_exactly(sets.first(s).unwrap(), &[a, b]);
    }

    #[test]
    fn test_external_symbols_participate_in_first_and_follow_sets() {
        let s = SymbolId(10);
        let external = SymbolId(20);
        let trailing = SymbolId(1);

        let mut grammar = grammar_with_rules([(
            s,
            "Program",
            vec![vec![Symbol::External(external), Symbol::Terminal(trailing)]],
        )]);
        grammar.externals.push(ExternalToken {
            name: "indent".to_string(),
            symbol_id: external,
        });
        add_token(&mut grammar, trailing, "trailing");

        let sets = FirstFollowSets::compute(&grammar).expect("FIRST/FOLLOW computation succeeds");

        assert_set_contains_exactly(sets.first(s).unwrap(), &[external]);
        assert_set_contains_exactly(sets.follow(external).unwrap(), &[trailing]);
    }
}
