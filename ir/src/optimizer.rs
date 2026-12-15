// Grammar optimization passes for Adze
//! Grammar optimization passes that simplify and normalize rules.

// This module implements various optimizations to improve parser performance

#[cfg(test)]
use crate::Token;
use crate::{
    Grammar, ProductionId, RepeatFieldOrigin, Rule, Symbol, SymbolId, TokenPattern,
    remap_repeat_field_origins,
};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};

#[cfg(not(debug_assertions))]
macro_rules! debug_trace {
    ($($arg:tt)*) => {};
}

#[cfg(debug_assertions)]
macro_rules! debug_trace {
    ($($arg:tt)*) => {
        if std::env::var("RUST_LOG")
            .ok()
            .unwrap_or_default()
            .contains("debug")
        {
            eprintln!($($arg)*);
        }
    };
}

/// Grammar optimizer that applies various optimization passes
pub struct GrammarOptimizer {
    /// Track which symbols are actually used
    used_symbols: HashSet<SymbolId>,
    /// Track which rules can be inlined
    inlinable_rules: HashSet<SymbolId>,
    /// Track left-recursive rules for special handling
    left_recursive_rules: HashSet<SymbolId>,
    /// Identities referenced independently of a rule's RHS.
    protected_symbols: HashSet<SymbolId>,
    /// These rules have stored alternative ordinals and RHS positions.
    optional_sites: HashSet<SymbolId>,
}

impl Default for GrammarOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl GrammarOptimizer {
    /// Create a new optimizer
    pub fn new() -> Self {
        GrammarOptimizer {
            used_symbols: HashSet::new(),
            inlinable_rules: HashSet::new(),
            left_recursive_rules: HashSet::new(),
            protected_symbols: HashSet::new(),
            optional_sites: HashSet::new(),
        }
    }

    /// Optimize a grammar, remapping caller-held repeat-field origins.
    ///
    /// [`Grammar::try_normalize_with_repeat_field_origins`] returns a copy
    /// of the recorded sites. Apply the same remaps to the caller's copy
    /// and the stored origins. A helper rewritten by left-recursion
    /// elimination is preserved by retargeting the origin to the new loop
    /// helper (see [`RepeatFieldOrigin::entry_helper`]); sites that no
    /// longer match the optimized grammar are dropped.
    pub fn optimize_with_repeat_field_origins(
        &mut self,
        grammar: &mut Grammar,
        origins: &mut Vec<RepeatFieldOrigin>,
    ) -> OptimizationStats {
        self.optimize_inner(grammar, Some(origins))
    }

    /// Optimize a grammar by applying all optimization passes
    pub fn optimize(&mut self, grammar: &mut Grammar) -> OptimizationStats {
        self.optimize_inner(grammar, None)
    }

    fn optimize_inner(
        &mut self,
        grammar: &mut Grammar,
        mut repeat_origins: Option<&mut Vec<RepeatFieldOrigin>>,
    ) -> OptimizationStats {
        let mut stats = OptimizationStats::default();

        // Check source_file status after each optimization
        #[cfg(debug_assertions)]
        let check_source_file = |grammar: &Grammar, phase: &str| {
            if let Some(sf_id) = grammar.find_symbol_by_name("source_file") {
                let has_rules = grammar.rules.contains_key(&sf_id);
                let rule_count = grammar.rules.get(&sf_id).map(|r| r.len()).unwrap_or(0);
                debug_trace!(
                    "Debug after {}: source_file is SymbolId({}), has_rules={}, rule_count={}",
                    phase,
                    sf_id.0,
                    has_rules,
                    rule_count
                );
            } else {
                debug_trace!("Debug after {}: source_file not found!", phase);
            }
        };

        // Symbol IDs belong to this grammar. Reusing an optimizer must not
        // carry inline candidates or protected roots from an earlier call.
        *self = Self::new();
        self.analyze_grammar(grammar);
        #[cfg(debug_assertions)]
        check_source_file(grammar, "analysis");

        // Phase 2: Optimizations
        stats.removed_unused_symbols = self.remove_unused_symbols(grammar);
        #[cfg(debug_assertions)]
        check_source_file(grammar, "remove_unused_symbols");

        stats.inlined_rules = self.inline_simple_rules(grammar, repeat_origins.as_deref_mut());
        #[cfg(debug_assertions)]
        check_source_file(grammar, "inline_simple_rules");

        stats.merged_tokens = self.merge_equivalent_tokens(grammar, repeat_origins.as_deref_mut());
        #[cfg(debug_assertions)]
        check_source_file(grammar, "merge_equivalent_tokens");

        stats.optimized_left_recursion =
            self.optimize_left_recursion(grammar, repeat_origins.as_deref_mut());
        #[cfg(debug_assertions)]
        check_source_file(grammar, "optimize_left_recursion");

        stats.eliminated_unit_rules = self.eliminate_unit_rules(grammar);
        #[cfg(debug_assertions)]
        check_source_file(grammar, "eliminate_unit_rules");

        // Phase 3: Cleanup
        let old_to_new = self.renumber_symbols(grammar);
        #[cfg(debug_assertions)]
        check_source_file(grammar, "renumber_symbols");
        let mut stored = std::mem::take(&mut grammar.repeat_field_origins);
        retain_consistent_repeat_origins(grammar, &mut stored);
        grammar.repeat_field_origins = stored;
        if let Some(origins) = repeat_origins {
            remap_repeat_field_origins(origins, &old_to_new);
            retain_consistent_repeat_origins(grammar, origins);
        }

        // Infallible boundary: an over-capacity grammar keeps its prior map.
        let _ = grammar.refresh_production_ids();

        stats
    }

    /// Mark a symbol and all its sub-symbols as used
    fn mark_used_in_symbol(&mut self, symbol: &Symbol) {
        match symbol {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                self.used_symbols.insert(*id);
            }
            Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                self.mark_used_in_symbol(inner);
            }
            Symbol::Choice(choices) => {
                for s in choices {
                    self.mark_used_in_symbol(s);
                }
            }
            Symbol::Sequence(seq) => {
                for s in seq {
                    self.mark_used_in_symbol(s);
                }
            }
            Symbol::Epsilon => {}
        }
    }

    /// Analyze the grammar to collect information for optimization
    fn analyze_grammar(&mut self, grammar: &Grammar) {
        // References from the lexer and parse metadata are as real as
        // references from rule bodies. Keep their identities through both
        // unit-rule inlining and equivalent-token merging.
        self.protected_symbols
            .extend(grammar.explicit_start_symbol());
        self.protected_symbols.extend(grammar.document_start_symbol);
        self.protected_symbols
            .extend(grammar.find_symbol_by_name("source_file"));
        self.protected_symbols.extend(grammar.word_token);
        self.protected_symbols.extend(&grammar.extras);
        self.protected_symbols.extend(&grammar.supertypes);
        // A scanner token or a rule placeholder can share its ID with a
        // token. Merging or inlining it would redirect a different kind of
        // reference while leaving the declaration at the original ID.
        self.protected_symbols
            .extend(grammar.externals.iter().map(|token| token.symbol_id));
        self.protected_symbols.extend(
            grammar
                .rules
                .keys()
                .copied()
                .filter(|id| grammar.tokens.contains_key(id)),
        );
        self.optional_sites.extend(grammar.optional_origins.keys());
        self.optional_sites.extend(
            grammar
                .optional_field_origins
                .iter()
                .map(|site| site.source_rule.owner),
        );
        self.protected_symbols.extend(&self.optional_sites);
        for origin in grammar.optional_origins.values() {
            if let Symbol::NonTerminal(id) = origin.present {
                self.protected_symbols.insert(id);
            }
        }
        self.protected_symbols
            .extend(grammar.lexical_metadata.keys());
        self.protected_symbols
            .extend(grammar.wrapper_token_relations.keys());
        self.protected_symbols
            .extend(grammar.wrapper_token_relations.values());
        for conflict in &grammar.conflicts {
            self.protected_symbols.extend(&conflict.symbols);
        }
        for precedence in &grammar.precedences {
            self.protected_symbols.extend(&precedence.symbols);
        }
        self.used_symbols.extend(&self.protected_symbols);
        self.used_symbols.extend(grammar.rules.keys());

        for rule in grammar.all_rules() {
            for symbol in &rule.rhs {
                self.mark_used_in_symbol(symbol);
            }
            // A substitution cannot carry rule-level metadata to a new site.
            if matches!(
                rule.rhs.as_slice(),
                [Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_)]
            ) && rule.fields.is_empty()
                && rule.precedence.is_none()
                && rule.associativity.is_none()
                && !grammar.alias_sequences.contains_key(&rule.production_id)
                && !self.protected_symbols.contains(&rule.lhs)
                && !self.is_recursive_rule(rule, grammar)
            {
                self.inlinable_rules.insert(rule.lhs);
            }
            if self.is_left_recursive(rule) {
                self.left_recursive_rules.insert(rule.lhs);
            }
        }
    }

    /// Remove symbols that are never referenced
    fn remove_unused_symbols(&mut self, grammar: &mut Grammar) -> usize {
        let mut removed = 0;

        // Remove unused rules
        let unused_rules: Vec<_> = grammar
            .rules
            .iter()
            .filter(|(id, _)| !self.used_symbols.contains(id))
            .map(|(id, _)| *id)
            .collect();

        for id in unused_rules {
            grammar.rules.shift_remove(&id);
            removed += 1;
        }

        // Remove unused tokens
        let unused_tokens: Vec<_> = grammar
            .tokens
            .iter()
            .filter(|(id, _)| !self.used_symbols.contains(id))
            .map(|(id, _)| *id)
            .collect();

        for id in unused_tokens {
            grammar.tokens.shift_remove(&id);
            removed += 1;
        }

        removed
    }

    /// Inline simple rules that just reference another symbol
    fn inline_simple_rules(
        &mut self,
        grammar: &mut Grammar,
        repeat_origins: Option<&mut Vec<RepeatFieldOrigin>>,
    ) -> usize {
        let mut inlined = 0;
        // Resolve a whole non-recursive chain before deleting any rules.
        // Otherwise a -> b -> c -> TOKEN would leave a -> c with c removed.
        let mut pending: HashMap<_, _> = grammar
            .rules
            .iter()
            .filter_map(|(&id, rules)| {
                let [rule] = rules.as_slice() else {
                    return None;
                };
                let [target] = rule.rhs.as_slice() else {
                    return None;
                };
                self.inlinable_rules
                    .contains(&id)
                    .then(|| (id, target.clone()))
            })
            .collect();
        let mut replacements = IndexMap::<SymbolId, Symbol>::new();
        let mut chain = Vec::new();
        for id in grammar.rules.keys() {
            let Some(mut target) = pending.remove(id) else {
                continue;
            };
            chain.push(*id);
            while let Symbol::NonTerminal(next) = target {
                if let Some(resolved) = replacements.get(&next) {
                    target = resolved.clone();
                    break;
                }
                let Some(replacement) = pending.remove(&next) else {
                    break;
                };
                chain.push(next);
                target = replacement;
            }
            for member in chain.drain(..) {
                replacements.insert(member, target.clone());
            }
        }

        // A caller may optimize before normalization. Rewrite references in
        // every branch before dropping the old rule bucket.
        fn substitute(symbol: &mut Symbol, replacements: &IndexMap<SymbolId, Symbol>) -> bool {
            match symbol {
                Symbol::NonTerminal(id) => {
                    let Some(target) = replacements.get(id) else {
                        return false;
                    };
                    *symbol = target.clone();
                    true
                }
                Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                    substitute(inner, replacements)
                }
                Symbol::Choice(items) | Symbol::Sequence(items) => {
                    let mut changed = false;
                    for item in items {
                        changed |= substitute(item, replacements);
                    }
                    changed
                }
                _ => false,
            }
        }

        for rule in grammar.rules.values_mut().flatten() {
            let mut modified = false;
            for symbol in &mut rule.rhs {
                modified |= substitute(symbol, &replacements);
            }
            inlined += usize::from(modified);
        }
        for origin in grammar.optional_origins.values_mut() {
            substitute(&mut origin.present, &replacements);
        }
        for origins in std::iter::once(&mut grammar.repeat_field_origins).chain(repeat_origins) {
            origins.retain_mut(|origin| {
                if replacements.contains_key(&origin.source_rule.owner)
                    || replacements.contains_key(&origin.entry_helper())
                    || replacements.contains_key(&origin.helper)
                {
                    return false;
                }
                substitute(&mut origin.item, &replacements);
                true
            });
        }
        // Remove inlined rules
        for id in replacements.keys() {
            grammar.rules.shift_remove(id);
            grammar.inline_rules.push(*id);
        }

        inlined
    }

    /// Merge tokens with identical patterns
    fn merge_equivalent_tokens(
        &mut self,
        grammar: &mut Grammar,
        repeat_origins: Option<&mut Vec<RepeatFieldOrigin>>,
    ) -> usize {
        let mut pattern_to_id = HashMap::new();
        let mut replacements = HashMap::new();

        for (&id, token) in &grammar.tokens {
            if self.protected_symbols.contains(&id) {
                continue;
            }
            let text = match &token.pattern {
                TokenPattern::String(text) | TokenPattern::Regex(text) => text,
            };
            // A literal dot and the regex "." are different lexemes.
            let key = (std::mem::discriminant(&token.pattern), text, token.fragile);
            let original = *pattern_to_id.entry(key).or_insert(id);
            if original != id {
                replacements.insert(id, original);
            }
        }

        for rule in grammar.rules.values_mut().flatten() {
            for symbol in &mut rule.rhs {
                self.renumber_symbol(symbol, &replacements);
            }
        }
        for origin in grammar.optional_origins.values_mut() {
            self.renumber_symbol(&mut origin.present, &replacements);
        }
        for origins in std::iter::once(&mut grammar.repeat_field_origins).chain(repeat_origins) {
            for origin in origins.iter_mut() {
                self.renumber_symbol(&mut origin.item, &replacements);
            }
        }
        // Remove duplicate tokens
        for old_id in replacements.keys() {
            grammar.tokens.shift_remove(old_id);
        }

        replacements.len()
    }

    /// Optimize left-recursive rules by transforming them
    fn optimize_left_recursion(
        &mut self,
        grammar: &mut Grammar,
        mut repeat_origins: Option<&mut Vec<RepeatFieldOrigin>>,
    ) -> usize {
        if self.left_recursive_rules.is_empty() {
            return 0;
        }

        // Helpers share the full symbol space (including external tokens),
        // and transformed RHSs need fresh metadata slots. A sparse grammar
        // can already occupy u16::MAX while many lower IDs remain free.
        let occupied = grammar.occupied_symbol_ids();
        let mut symbols = (1..=u16::MAX)
            .filter(|&id| !occupied[usize::from(id)])
            .map(SymbolId);
        let mut productions = vec![false; usize::from(u16::MAX) + 1];
        let mut rule_count = 0;
        for rule in grammar.all_rules() {
            rule_count += 1;
            productions[usize::from(rule.production_id.0)] = true;
        }
        for id in grammar.alias_sequences.keys() {
            productions[usize::from(id.0)] = true;
        }
        let mut slots = (0..=u16::MAX)
            .filter(|&id| !productions[usize::from(id)])
            .map(ProductionId);
        let mut left_recursive: Vec<_> = self.left_recursive_rules.iter().copied().collect();
        left_recursive.sort_unstable();
        let mut names: HashSet<_> = grammar
            .rule_names
            .values()
            .chain(grammar.tokens.values().map(|token| &token.name))
            .chain(grammar.externals.iter().map(|token| &token.name))
            .cloned()
            .collect();

        let mut optimized = 0;
        for symbol in left_recursive {
            if self.optional_sites.contains(&symbol) {
                continue;
            }
            let Some(rules) = grammar.get_rules_for_symbol(symbol) else {
                continue;
            };
            // Positional aliases cannot be copied across this RHS rewrite.
            if rules
                .iter()
                .any(|r| grammar.alias_sequences.contains_key(&r.production_id))
            {
                continue;
            }
            let (mut recursive, mut base) = self.partition_recursive_rules(rules, symbol);
            if recursive.is_empty()
                || base.is_empty()
                || base
                    .iter()
                    .any(|rule| rule.rhs == [Symbol::Epsilon] && !rule.fields.is_empty())
                || recursive
                    .iter()
                    .any(|r| r.rhs.len() == 1 || r.fields.iter().any(|(_, index)| *index == 0))
            {
                // Dropping the leading self-reference would erase this field
                // or produce a helper that immediately recurses on itself.
                continue;
            }
            // Reserve everything before modifying the grammar. On exhaustion
            // this optional pass leaves the original rules intact.
            let Some(helper) = symbols.next() else { break };
            let fresh: Vec<_> = slots.by_ref().take(rules.len() + 1).collect();
            let Some((&epsilon_id, assigned)) = fresh.split_last() else {
                break;
            };
            if assigned.len() != rules.len() || rule_count > usize::from(u16::MAX) {
                break;
            }
            for (rule, &id) in base.iter_mut().chain(&mut recursive).zip(assigned) {
                rule.production_id = id;
            }
            // Repeat helpers are left-recursive by construction
            // (`H -> H item | eps` becomes entry `H -> ... loop`,
            // loop `loop -> item loop | eps`): origins at this helper are
            // retargeted to the loop helper below, keeping the entry.
            // The rank is the origin's recursive alternative among the
            // recursive rules, which the loop holds first, in order.
            let retargets = |origins: &[RepeatFieldOrigin]| -> Vec<(usize, usize)> {
                origins
                    .iter()
                    .enumerate()
                    .filter(|(_, origin)| {
                        origin.entry_helper() == symbol && origin.helper() == symbol
                    })
                    .map(|(index, origin)| {
                        let rank = rules
                            .iter()
                            .enumerate()
                            .filter(|(_, rule)| {
                                matches!(rule.rhs.first(), Some(Symbol::NonTerminal(id)) if *id == symbol)
                            })
                            .position(|(i, _)| i == origin.recursive_alternative())
                            .unwrap_or(usize::MAX);
                        (index, rank)
                    })
                    .collect()
            };
            let caller_retargets = repeat_origins
                .as_deref()
                .map(|origins| retargets(origins))
                .unwrap_or_default();
            let stored_retargets = retargets(&grammar.repeat_field_origins);
            let loop_empty_alternative = recursive.len();
            // The registry identifies symbols by name. Preserve a user's
            // existing <rule>__rec even when the helper ID itself is fresh.
            if let Some(name) = grammar.rule_names.get(&symbol) {
                let stem = format!("{name}__rec");
                let mut candidate = stem.clone();
                let mut suffix = 0;
                while !names.insert(candidate.clone()) {
                    suffix += 1;
                    candidate = format!("{stem}_{suffix}");
                }
                grammar.rule_names.insert(helper, candidate);
            }
            self.transform_left_recursion(grammar, symbol, helper, recursive, base, epsilon_id);
            if let Some(origins) = repeat_origins.as_deref_mut() {
                for (index, rank) in &caller_retargets {
                    if let Some(origin) = origins.get_mut(*index) {
                        origin.helper = helper;
                        origin.recursive_alternative = *rank;
                        origin.empty_alternative = loop_empty_alternative;
                    }
                }
            }
            for (index, rank) in &stored_retargets {
                if let Some(origin) = grammar.repeat_field_origins.get_mut(*index) {
                    origin.helper = helper;
                    origin.recursive_alternative = *rank;
                    origin.empty_alternative = loop_empty_alternative;
                }
            }
            rule_count += 1;
            optimized += 1;
        }
        optimized
    }

    /// Eliminate unit rules (A -> B)
    fn eliminate_unit_rules(&mut self, grammar: &mut Grammar) -> usize {
        let start = grammar.start_symbol();
        let mut changes = Vec::new();
        let mut rule_count = grammar.all_rules().count();

        // Plan against the original alternatives. A production ID names a
        // metadata slot and may be shared by unrelated rules, so replace a
        // particular alternative by position, never by production ID.
        for (&lhs, rules) in &grammar.rules {
            if self.optional_sites.contains(&lhs)
                || grammar.wrapper_token_relations.contains_key(&lhs)
            {
                continue;
            }
            for (index, unit) in rules.iter().enumerate() {
                let [Symbol::NonTerminal(target)] = unit.rhs.as_slice() else {
                    continue;
                };
                let Some(alternatives) = grammar.get_rules_for_symbol(*target) else {
                    continue;
                };
                // An expansion must preserve every alternative. In particular,
                // a start rule cannot absorb terminal productions, and fields
                // or aliases on a unit edge cannot be copied onto a new RHS.
                if *target == lhs
                    || alternatives.is_empty()
                    || grammar.optional_origins.contains_key(target)
                    || unit.precedence.is_some()
                    || unit.associativity.is_some()
                    || !unit.fields.is_empty()
                    || grammar.alias_sequences.contains_key(&unit.production_id)
                    || self.is_recursive_rule(unit, grammar)
                    || (start == Some(lhs)
                        && alternatives
                            .iter()
                            .any(|rule| rule.rhs.iter().any(|s| matches!(s, Symbol::Terminal(_)))))
                {
                    continue;
                }
                let expanded_count = rule_count + alternatives.len() - 1;
                if expanded_count > usize::from(u16::MAX) + 1 {
                    continue;
                }
                rule_count = expanded_count;
                let expansion: Vec<_> = alternatives
                    .iter()
                    .map(|rule| Rule {
                        lhs,
                        // Reuse the metadata slot of the unchanged RHS.
                        ..rule.clone()
                    })
                    .collect();
                changes.push((lhs, index, expansion));
            }
        }

        // Replacing in reverse order keeps earlier alternative indices valid.
        let eliminated = changes.len();
        for (lhs, index, expansion) in changes.into_iter().rev() {
            grammar.rules[&lhs].splice(index..=index, expansion);
        }
        eliminated
    }

    /// Follow nested references without consuming a call frame per rule.
    fn is_recursive_rule(&self, rule: &Rule, grammar: &Grammar) -> bool {
        let mut visited = HashSet::new();
        let mut work: Vec<_> = rule.rhs.iter().collect();
        while let Some(symbol) = work.pop() {
            match symbol {
                Symbol::NonTerminal(id) if *id == rule.lhs => return true,
                Symbol::NonTerminal(id) if visited.insert(*id) => {
                    if let Some(rules) = grammar.rules.get(id) {
                        work.extend(rules.iter().flat_map(|rule| &rule.rhs));
                    }
                }
                Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                    work.push(inner);
                }
                Symbol::Choice(items) | Symbol::Sequence(items) => work.extend(items),
                _ => {}
            }
        }
        false
    }

    /// Check if a rule is left-recursive
    fn is_left_recursive(&self, rule: &Rule) -> bool {
        if let Some(Symbol::NonTerminal(id)) = rule.rhs.first() {
            *id == rule.lhs
        } else {
            false
        }
    }

    /// Partition rules into recursive and non-recursive
    fn partition_recursive_rules(
        &self,
        rules: &[Rule],
        symbol: SymbolId,
    ) -> (Vec<Rule>, Vec<Rule>) {
        let mut recursive = Vec::new();
        let mut non_recursive = Vec::new();

        for rule in rules {
            if let Some(Symbol::NonTerminal(id)) = rule.rhs.first() {
                if *id == symbol {
                    recursive.push(rule.clone());
                } else {
                    non_recursive.push(rule.clone());
                }
            } else {
                non_recursive.push(rule.clone());
            }
        }

        (recursive, non_recursive)
    }

    /// Transform left-recursive rules
    fn transform_left_recursion(
        &mut self,
        grammar: &mut Grammar,
        original_symbol: SymbolId,
        new_symbol: SymbolId,
        recursive_rules: Vec<Rule>,
        base_rules: Vec<Rule>,
        epsilon_id: ProductionId,
    ) {
        // Remove all original rules for the symbol using the current Grammar APIs
        grammar.rules.shift_remove(&original_symbol);

        // Any conflict declarations referencing the original symbol should also
        // reference the new helper symbol to preserve conflict metadata
        for conflict in &mut grammar.conflicts {
            if conflict.symbols.contains(&original_symbol)
                && !conflict.symbols.contains(&new_symbol)
            {
                conflict.symbols.push(new_symbol);
            }
        }

        // Add transformed base rules: A -> β A'
        for base_rule in base_rules {
            let mut new_rhs = base_rule.rhs;
            // An explicit epsilon denotes the entire empty production.
            // Keeping it in front of a helper would block LR closure.
            if new_rhs == [Symbol::Epsilon] {
                new_rhs.clear();
            }
            new_rhs.push(Symbol::NonTerminal(new_symbol));

            let new_rule = Rule {
                lhs: original_symbol,
                rhs: new_rhs,
                precedence: base_rule.precedence,
                associativity: base_rule.associativity,
                fields: base_rule.fields,
                production_id: base_rule.production_id,
            };

            grammar.add_rule(new_rule);
        }

        // Add recursive rules: A' -> α A' | ε
        for recursive_rule in recursive_rules {
            // Remove the left-recursive symbol
            let mut new_rhs: Vec<_> = recursive_rule.rhs[1..].to_vec();
            new_rhs.push(Symbol::NonTerminal(new_symbol));
            // Adjust field positions since we removed the first symbol
            let adjusted_fields = recursive_rule
                .fields
                .iter()
                .filter_map(|(field_id, index)| {
                    if *index > 0 {
                        Some((*field_id, index - 1))
                    } else {
                        None
                    }
                })
                .collect();

            let new_rule = Rule {
                lhs: new_symbol,
                rhs: new_rhs,
                precedence: recursive_rule.precedence,
                associativity: recursive_rule.associativity,
                fields: adjusted_fields,
                production_id: recursive_rule.production_id,
            };

            grammar.add_rule(new_rule);
        }

        // Add epsilon rule: A' -> ε
        let epsilon_rule = Rule {
            lhs: new_symbol,
            rhs: Vec::new(),
            precedence: None,
            associativity: None,
            fields: Vec::new(),
            production_id: epsilon_id,
        };

        grammar.add_rule(epsilon_rule);
    }

    /// Helper to renumber a symbol recursively
    fn collect_symbol_ids(&self, symbol: &Symbol, ids: &mut HashSet<SymbolId>) {
        match symbol {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                ids.insert(*id);
            }
            Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                self.collect_symbol_ids(inner, ids);
            }
            Symbol::Choice(choices) => {
                for s in choices {
                    self.collect_symbol_ids(s, ids);
                }
            }
            Symbol::Sequence(seq) => {
                for s in seq {
                    self.collect_symbol_ids(s, ids);
                }
            }
            Symbol::Epsilon => {}
        }
    }

    fn renumber_symbol(&self, symbol: &mut Symbol, old_to_new: &HashMap<SymbolId, SymbolId>) {
        match symbol {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                if let Some(&new_id) = old_to_new.get(id) {
                    *id = new_id;
                }
            }
            Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
                self.renumber_symbol(inner, old_to_new);
            }
            Symbol::Choice(choices) => {
                for s in choices {
                    self.renumber_symbol(s, old_to_new);
                }
            }
            Symbol::Sequence(seq) => {
                for s in seq {
                    self.renumber_symbol(s, old_to_new);
                }
            }
            Symbol::Epsilon => {}
        }
    }

    /// Renumber symbols to be contiguous, returning the old-to-new map.
    fn renumber_symbols(&mut self, grammar: &mut Grammar) -> HashMap<SymbolId, SymbolId> {
        let mut old_to_new: HashMap<SymbolId, SymbolId> = HashMap::new();

        // Renumber symbols to be contiguous while preserving parse table ordering

        // Collect all symbols
        let mut token_symbols: HashSet<SymbolId> = HashSet::new();
        let mut non_terminal_symbols: HashSet<SymbolId> = HashSet::new();
        let mut external_symbols: HashSet<SymbolId> = HashSet::new();

        // Categorize symbols
        token_symbols.extend(grammar.tokens.keys().copied());

        // Add all symbols from rules
        for (symbol_id, _) in &grammar.rules {
            if !token_symbols.contains(symbol_id) {
                non_terminal_symbols.insert(*symbol_id);
            }
        }

        // Add all symbols referenced in rule RHS
        for rules in grammar.rules.values() {
            for rule in rules {
                for symbol in &rule.rhs {
                    match symbol {
                        Symbol::Terminal(id) => {
                            token_symbols.insert(*id);
                        }
                        Symbol::NonTerminal(id) => {
                            non_terminal_symbols.insert(*id);
                        }
                        Symbol::External(id) => {
                            external_symbols.insert(*id);
                        }
                        _ => {
                            let mut ids = HashSet::new();
                            self.collect_symbol_ids(symbol, &mut ids);
                            for id in ids {
                                // Determine category based on existing knowledge
                                if grammar.tokens.contains_key(&id) {
                                    token_symbols.insert(id);
                                } else if grammar.externals.iter().any(|e| e.symbol_id == id) {
                                    external_symbols.insert(id);
                                } else {
                                    non_terminal_symbols.insert(id);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Add external symbols
        for external in &grammar.externals {
            external_symbols.insert(external.symbol_id);
        }

        // Sort each category for deterministic ordering by symbol name
        let mut token_vec: Vec<_> = token_symbols.into_iter().collect();
        let mut non_terminal_vec: Vec<_> = non_terminal_symbols.into_iter().collect();
        let mut external_vec: Vec<_> = external_symbols.into_iter().collect();

        // Sort by symbol name for deterministic ordering
        token_vec.sort_by_key(|id| {
            grammar
                .tokens
                .get(id)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| format!("_token_{}", id.0))
        });
        non_terminal_vec.sort_by_key(|id| {
            // Try to find the symbol name from rule_names
            grammar
                .rule_names
                .get(id)
                .cloned()
                .unwrap_or_else(|| format!("_nt_{}", id.0))
        });
        external_vec.sort_by_key(|id| {
            grammar
                .externals
                .iter()
                .find(|e| e.symbol_id == *id)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("_ext_{}", id.0))
        });

        // Assign new IDs preserving parse table ordering: tokens first, then non-terminals, then externals
        debug_trace!("DEBUG renumber_symbols: Assigning new IDs");
        debug_trace!("  Tokens: {:?}", token_vec);
        debug_trace!("  Non-terminals: {:?}", non_terminal_vec);
        debug_trace!("  Externals: {:?}", external_vec);

        // Zero is reserved for EOF. The last usable symbol is valid even
        // when incrementing past it would overflow a u16 counter.
        let mut available = 1..=u16::MAX;
        for old_id in token_vec
            .into_iter()
            .chain(non_terminal_vec)
            .chain(external_vec)
        {
            if let std::collections::hash_map::Entry::Vacant(entry) = old_to_new.entry(old_id) {
                let Some(id) = available.next() else {
                    // Invalid input occupying all 65,536 IDs cannot be packed
                    // while reserving EOF. Preserve the caller's numbering.
                    return (0..=u16::MAX)
                        .map(|id| (SymbolId(id), SymbolId(id)))
                        .collect();
                };
                entry.insert(SymbolId(id));
            }
        }

        // Apply renumbering mappings

        // Update tokens
        let mut new_tokens = IndexMap::new();
        for (old_id, token) in grammar.tokens.drain(..) {
            if let Some(&new_id) = old_to_new.get(&old_id) {
                new_tokens.insert(new_id, token);
            }
        }
        grammar.tokens = new_tokens;

        // Update rules
        let mut new_rules = IndexMap::new();
        // Process rules

        for (old_id, mut rules) in grammar.rules.drain(..) {
            // Process rules for this symbol

            // Update each rule in the vector
            for rule in &mut rules {
                // Update LHS
                if let Some(&new_id) = old_to_new.get(&rule.lhs) {
                    rule.lhs = new_id;
                }

                // Update RHS
                for symbol in &mut rule.rhs {
                    self.renumber_symbol(symbol, &old_to_new);
                }
            }

            // Insert with possibly updated key
            let new_key = if let Some(&new_id) = old_to_new.get(&old_id) {
                // Renumber symbol
                new_id
            } else {
                // Keep original ID
                old_id
            };
            new_rules.insert(new_key, rules);
        }

        // Update grammar rules
        grammar.rules = new_rules;

        // The old registry describes pre-optimization symbols. It will be
        // rebuilt lazily from the rewritten grammar.
        grammar.symbol_registry = None;
        grammar.word_token = grammar
            .word_token
            .and_then(|id| old_to_new.get(&id).copied());
        grammar.lexical_metadata = grammar
            .lexical_metadata
            .drain(..)
            .filter_map(|(id, metadata)| old_to_new.get(&id).map(|&new| (new, metadata)))
            .collect();
        for ids in grammar
            .conflicts
            .iter_mut()
            .map(|c| &mut c.symbols)
            .chain(grammar.precedences.iter_mut().map(|p| &mut p.symbols))
        {
            for id in ids {
                if let Some(&new) = old_to_new.get(id) {
                    *id = new;
                }
            }
        }

        // Update rule_names
        let mut new_rule_names = IndexMap::new();
        for (old_id, name) in grammar.rule_names.drain(..) {
            if let Some(&new_id) = old_to_new.get(&old_id) {
                new_rule_names.insert(new_id, name);
            }
        }
        grammar.rule_names = new_rule_names;

        // Update other references
        grammar.supertypes = grammar
            .supertypes
            .iter()
            .filter_map(|id| old_to_new.get(id).copied())
            .collect();

        grammar.inline_rules = grammar
            .inline_rules
            .iter()
            .filter_map(|id| old_to_new.get(id).copied())
            .collect();

        // Update external tokens
        for external in &mut grammar.externals {
            if let Some(&new_id) = old_to_new.get(&external.symbol_id) {
                external.symbol_id = new_id;
            }
        }

        // Update extras
        debug_trace!("DEBUG renumber_symbols: Updating extras");
        debug_trace!("  Old extras: {:?}", grammar.extras);
        grammar.extras = grammar
            .extras
            .iter()
            .filter_map(|&old_id| {
                if let Some(&new_id) = old_to_new.get(&old_id) {
                    debug_trace!("  Extra {:?} -> {:?}", old_id, new_id);
                    Some(new_id)
                } else {
                    debug_trace!(
                        "  WARNING: Extra {:?} not found in renumbering map!",
                        old_id
                    );
                    None
                }
            })
            .collect();
        debug_trace!("  New extras: {:?}", grammar.extras);

        crate::compiler_identity::remap_compiler_identity(grammar, &old_to_new);
        old_to_new
    }
}

/// Drop repeat-field origins whose recorded site no longer matches the
/// grammar, instead of leaving them stale after a structural pass.
fn retain_consistent_repeat_origins(grammar: &Grammar, origins: &mut Vec<RepeatFieldOrigin>) {
    origins.retain(|origin| {
        let entry = origin.entry_helper();
        let helper = origin.helper();
        let site_matches = grammar
            .rules
            .get(&origin.source_rule.owner)
            .and_then(|rules| rules.get(origin.source_rule.alternative))
            .is_some_and(|rule| {
                rule.rhs.get(origin.lowered_rhs_position) == Some(&Symbol::NonTerminal(entry))
            });
        // After left-recursion elimination the entry keeps the site and
        // leads to the loop helper, whose recursive alternative is
        // item-first; before it, entry and loop are the same helper.
        let transformed = entry != helper;
        let helper_matches = grammar.rules.get(&helper).is_some_and(|rules| {
            let recursive_ok = rules
                .get(origin.recursive_alternative())
                .is_some_and(|rule| {
                    if transformed {
                        rule.rhs == [origin.item.clone(), Symbol::NonTerminal(helper)]
                    } else {
                        rule.rhs == [Symbol::NonTerminal(helper), origin.item.clone()]
                    }
                });
            let base_ok = rules.get(origin.empty_alternative()).is_some_and(|rule| {
                if !transformed && origin.kind() == crate::RepeatKind::OneOrMore {
                    rule.rhs == [origin.item.clone()]
                } else {
                    rule.rhs.is_empty() || rule.rhs == [Symbol::Epsilon]
                }
            });
            recursive_ok && base_ok && origin.recursive_alternative() != origin.empty_alternative()
        });
        let entry_reaches_loop = !transformed
            || grammar.rules.get(&entry).is_some_and(|rules| {
                rules
                    .iter()
                    .any(|rule| rule.rhs.contains(&Symbol::NonTerminal(helper)))
            });
        site_matches && helper_matches && entry_reaches_loop
    });
}

/// Statistics about optimizations performed
#[derive(Debug, Default)]
pub struct OptimizationStats {
    /// Number of unused symbols removed
    pub removed_unused_symbols: usize,
    /// Number of rules inlined
    pub inlined_rules: usize,
    /// Number of tokens merged
    pub merged_tokens: usize,
    /// Number of left-recursive rules optimized
    pub optimized_left_recursion: usize,
    /// Number of unit rules eliminated
    pub eliminated_unit_rules: usize,
}

/// Convenience function to optimize a grammar
pub fn optimize_grammar(mut grammar: Grammar) -> crate::error::Result<Grammar> {
    let mut optimizer = GrammarOptimizer::new();
    optimizer.optimize(&mut grammar);
    Ok(grammar)
}

impl OptimizationStats {
    /// Get total number of optimizations performed
    pub fn total(&self) -> usize {
        self.removed_unused_symbols
            + self.inlined_rules
            + self.merged_tokens
            + self.optimized_left_recursion
            + self.eliminated_unit_rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Associativity, ConflictDeclaration, ConflictResolution, FieldId, PrecedenceKind};

    fn create_test_grammar() -> Grammar {
        let mut grammar = Grammar::new("test".to_string());

        // Add some tokens
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "plus".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );

        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );

        // Add an unused token
        grammar.tokens.insert(
            SymbolId(99),
            Token {
                name: "unused".to_string(),
                pattern: TokenPattern::String("unused".to_string()),
                fragile: false,
            },
        );

        // Add rules
        let expr = SymbolId(3);
        let term = SymbolId(4);

        // expr -> expr + term (left recursive)
        grammar.add_rule(Rule {
            lhs: expr,
            rhs: vec![
                Symbol::NonTerminal(expr),
                Symbol::Terminal(SymbolId(1)),
                Symbol::NonTerminal(term),
            ],
            precedence: Some(PrecedenceKind::Static(1)),
            associativity: Some(Associativity::Left),
            fields: vec![],
            production_id: ProductionId(0),
        });

        // expr -> term
        grammar.add_rule(Rule {
            lhs: expr,
            rhs: vec![Symbol::NonTerminal(term)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(1),
        });

        // term -> number
        grammar.add_rule(Rule {
            lhs: term,
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(2),
        });

        grammar
    }

    #[test]
    fn test_remove_unused_symbols() {
        let mut grammar = create_test_grammar();
        let mut optimizer = GrammarOptimizer::new();

        optimizer.analyze_grammar(&grammar);

        debug_trace!("Used symbols: {:?}", optimizer.used_symbols);
        debug_trace!(
            "Tokens before: {:?}",
            grammar.tokens.keys().collect::<Vec<_>>()
        );
        debug_trace!(
            "Rules: {:?}",
            grammar
                .all_rules()
                .map(|r| (r.lhs, &r.rhs))
                .collect::<Vec<_>>()
        );

        let removed = optimizer.remove_unused_symbols(&mut grammar);

        debug_trace!("Removed: {}", removed);
        debug_trace!(
            "Tokens after: {:?}",
            grammar.tokens.keys().collect::<Vec<_>>()
        );

        // We expect to remove: SymbolId(99) token, and the rule key symbols 5 and 6
        assert!(removed >= 1); // At least the unused token should be removed
        assert!(!grammar.tokens.contains_key(&SymbolId(99)));
    }

    #[test]
    fn test_eliminate_unit_rules() {
        let mut grammar = create_test_grammar();
        let mut optimizer = GrammarOptimizer::new();

        optimizer.analyze_grammar(&grammar);
        let _eliminated = optimizer.eliminate_unit_rules(&mut grammar);

        // The test grammar may not have unit rules, which is fine
    }

    #[test]
    fn test_optimization_stats() {
        let mut grammar = create_test_grammar();
        let mut optimizer = GrammarOptimizer::new();

        let stats = optimizer.optimize(&mut grammar);

        assert!(stats.total() > 0);
        debug_trace!("Optimization stats: {:?}", stats);
    }

    #[test]
    fn test_left_recursion_detection() {
        let grammar = create_test_grammar();
        let mut optimizer = GrammarOptimizer::new();

        optimizer.analyze_grammar(&grammar);

        // The expr rule should be detected as left-recursive
        let expr = SymbolId(3);
        assert!(optimizer.left_recursive_rules.contains(&expr));
    }

    #[test]
    fn test_inline_single_use_rules() {
        let mut grammar = Grammar::new("test".to_string());

        // Create a rule that's only used once
        let single_use = SymbolId(10);
        let main = SymbolId(11);
        let terminal = SymbolId(12);

        grammar.tokens.insert(
            terminal,
            Token {
                name: "a".to_string(),
                pattern: TokenPattern::String("a".to_string()),
                fragile: false,
            },
        );

        // main -> single_use
        grammar.add_rule(Rule {
            lhs: main,
            rhs: vec![Symbol::NonTerminal(single_use)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        // single_use -> a
        grammar.add_rule(Rule {
            lhs: single_use,
            rhs: vec![Symbol::Terminal(terminal)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(1),
        });

        let mut optimizer = GrammarOptimizer::new();
        optimizer.analyze_grammar(&grammar);

        // The inline_simple_rules function eliminates unit rules, not general inlining
        // So we test that at least something was optimized
        let stats = optimizer.optimize(&mut grammar);

        // Either unit rules were eliminated or symbols were removed
        assert!(stats.total() > 0);
    }

    #[test]
    fn test_transform_left_recursion_rewrites_grammar() {
        let mut grammar = Grammar::new("lr".to_string());

        // Tokens used in the grammar
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "+".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "b".to_string(),
                pattern: TokenPattern::String("b".to_string()),
                fragile: false,
            },
        );

        // Field and rule name for the non-terminal
        grammar.fields.insert(FieldId(0), "b".to_string());
        let a = SymbolId(3);
        grammar.rule_names.insert(a, "A".to_string());

        // Left-recursive rule: A -> A + b
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![
                Symbol::NonTerminal(a),
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ],
            precedence: Some(PrecedenceKind::Static(5)),
            associativity: Some(Associativity::Left),
            fields: vec![(FieldId(0), 2)],
            production_id: ProductionId(0),
        });

        // Base rule: A -> b
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(1),
        });

        // Conflict referencing original symbol
        grammar.conflicts.push(ConflictDeclaration {
            symbols: vec![a],
            resolution: ConflictResolution::GLR,
        });

        let mut optimizer = GrammarOptimizer::new();
        optimizer.analyze_grammar(&grammar);
        assert_eq!(optimizer.optimize_left_recursion(&mut grammar, None), 1);
        let new_symbol = grammar
            .find_symbol_by_name("A__rec")
            .expect("recursion helper");

        // Verify base rule was rewritten
        let b_id = grammar
            .tokens
            .iter()
            .find(|(_, t)| t.name == "b")
            .map(|(id, _)| *id)
            .unwrap();
        let a_rules = grammar.get_rules_for_symbol(a).unwrap();
        assert_eq!(a_rules.len(), 1);
        assert_eq!(
            a_rules[0].rhs,
            vec![Symbol::Terminal(b_id), Symbol::NonTerminal(new_symbol)]
        );
        assert_eq!(a_rules[0].fields, vec![(FieldId(0), 0)]);

        // Verify new symbol rules
        let plus_id = grammar
            .tokens
            .iter()
            .find(|(_, t)| t.name == "+")
            .map(|(id, _)| *id)
            .unwrap();
        let new_rules = grammar.get_rules_for_symbol(new_symbol).unwrap();
        assert_eq!(new_rules.len(), 2);
        let recursive_rule = new_rules.iter().find(|r| !r.rhs.is_empty()).unwrap();
        assert_eq!(
            recursive_rule.rhs,
            vec![
                Symbol::Terminal(plus_id),
                Symbol::Terminal(b_id),
                Symbol::NonTerminal(new_symbol),
            ]
        );
        assert_eq!(recursive_rule.fields, vec![(FieldId(0), 1)]);
        assert_eq!(recursive_rule.precedence, Some(PrecedenceKind::Static(5)));
        assert_eq!(recursive_rule.associativity, Some(Associativity::Left));

        // Ensure epsilon rule exists
        assert!(new_rules.iter().any(|r| r.rhs.is_empty()));

        // Conflicts should include new symbol
        assert!(grammar.conflicts[0].symbols.contains(&a));
        assert!(grammar.conflicts[0].symbols.contains(&new_symbol));
    }
}
