use super::AbiLanguageBuilder;
use proc_macro2::{Literal, TokenStream};
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};

impl<'a> AbiLanguageBuilder<'a> {
    /// Native ACTION columns are dense even for sparse public symbols.
    /// GOTO storage, in contrast, can be keyed by column or by public ID.
    fn check_executable_grid(&self) -> crate::Result<()> {
        use adze_glr_core::{Action, GotoIndexing};
        let table = self.parse_table;
        let invalid = |detail: String| {
            crate::TableGenError::InvalidTable(format!("grammar '{}': {detail}", self.grammar.name))
        };
        crate::lexical_abi::check_scanner_slots(self.grammar)?;
        let mut owners = vec![None; table.symbol_count];
        if table.symbol_to_index.len() != owners.len()
            || (!table.index_to_symbol.is_empty() && table.index_to_symbol.len() != owners.len())
        {
            return Err(invalid(format!(
                "expected one symbol per native column ({} columns, {} symbols, {} reverse entries)",
                table.symbol_count,
                table.symbol_to_index.len(),
                table.index_to_symbol.len()
            )));
        }
        let terminals = table.token_count + table.external_token_count;
        if table.symbol_to_index.get(&table.eof_symbol) != Some(&0) {
            return Err(invalid(format!(
                "expected EOF column zero for public symbol {}",
                table.eof_symbol.0
            )));
        }
        if table.token_count == 0 || terminals > table.symbol_count {
            return Err(invalid(format!(
                "invalid terminal domain ({terminals} columns including EOF)"
            )));
        }
        let declares_slots =
            !table.grammar.externals.is_empty() || table.grammar.all_rules().next().is_some();
        if (declares_slots && table.grammar.externals != self.grammar.externals)
            || table.external_token_count != self.grammar.externals.len()
        {
            return Err(invalid(
                "external declarations disagree with the automaton's scanner slots".to_string(),
            ));
        }
        if table.external_token_count != 0
            && (table.external_scanner_states.len() != table.state_count
                || table
                    .external_scanner_states
                    .iter()
                    .any(|row| row.len() != table.external_token_count))
        {
            return Err(invalid(format!(
                "external scanner masks must have {} rows of {} slots",
                table.state_count, table.external_token_count
            )));
        }
        // Up to 16 slots, the mode is a mask. Widen it so that a full mask
        // shifts safely. With more slots it only tells whether one is usable.
        let masked = table.external_token_count <= u16::BITS as usize;
        for (state, mode) in table.lex_modes.iter().take(table.state_count).enumerate() {
            if masked && (u32::from(mode.external_lex_state) >> table.external_token_count) != 0 {
                return Err(invalid(format!(
                    "state {state}: external lex mode enables an undeclared scanner slot. Rebuild the scanner masks and lex modes"
                )));
            }
        }
        for (&id, &column) in &table.symbol_to_index {
            let owner = owners.get_mut(column).ok_or_else(|| {
                invalid(format!(
                    "symbol {} outside the grid at column {column}",
                    id.0
                ))
            })?;
            if let Some(other) = owner.replace(id) {
                return Err(invalid(format!(
                    "symbol {} and symbol {} share native column {column}",
                    other.0, id.0
                )));
            }
            if table
                .index_to_symbol
                .get(column)
                .is_some_and(|symbol| *symbol != id)
            {
                return Err(invalid(format!(
                    "reverse symbol map disagrees with symbol {} at column {column}",
                    id.0
                )));
            }
            let external = self.grammar.externals.iter().any(|e| e.symbol_id == id);
            if (column < terminals) != crate::abi_limits::is_terminal(self.grammar, table, id)
                || (table.token_count..terminals).contains(&column) != external
            {
                return Err(invalid(format!(
                    "symbol {} disagrees with terminal partition at column {column}",
                    id.0
                )));
            }
        }
        if table.goto_table.len() != table.state_count {
            return Err(invalid(format!(
                "{} GOTO rows for {} states",
                table.goto_table.len(),
                table.state_count
            )));
        }
        let mut goto_width = 0;
        // An unused empty rule bucket reserves a symbol, not a GOTO.
        for rule in self.grammar.all_rules() {
            let id = &rule.lhs;
            let Some(&column) = table.symbol_to_index.get(id) else {
                return Err(invalid(format!("no column for nonterminal {}", id.0)));
            };
            if column < terminals {
                return Err(invalid(format!(
                    "nonterminal {} in terminal column {column}",
                    id.0
                )));
            }
            let offset = match table.goto_indexing {
                GotoIndexing::NonterminalMap => *table
                    .nonterminal_to_index
                    .get(id)
                    .ok_or_else(|| invalid(format!("no GOTO column for nonterminal {}", id.0)))?,
                GotoIndexing::DirectSymbolId => usize::from(id.0),
            };
            goto_width = goto_width.max(offset + 1);
        }
        for (state, row) in table.goto_table.iter().enumerate() {
            if row.len() < goto_width {
                return Err(invalid(format!(
                    "state {state} has {} GOTO columns, requires at least {goto_width}",
                    row.len()
                )));
            }
        }
        for (state, row) in table.action_table.iter().enumerate() {
            if row.len() != table.symbol_count {
                return Err(invalid(format!(
                    "state {state} has {} action columns for {} symbols",
                    row.len(),
                    table.symbol_count
                )));
            }
            for (column, cell) in row.iter().enumerate().skip(terminals) {
                if cell.is_empty() {
                    continue;
                }
                // The automaton gives a nonterminal declared as an extra
                // a self-loop, even though the lexer shifts only leaves.
                if !matches!(cell.as_slice(), [Action::Shift(target)] if usize::from(target.0) == state)
                    || !owners
                        .get(column)
                        .and_then(Option::as_ref)
                        .is_some_and(|id| self.grammar.extras.contains(id))
                {
                    return Err(invalid(format!(
                        "state {state}: action in GOTO column {column}"
                    )));
                }
            }
        }
        // The LR lexer skips extras before the parser sees them. A token
        // with a semantic shift cannot double as an unconditional extra. In an
        // imported grammar the parser asks each state about a token that a
        // scanner can also give, because Tree-sitter's grammars rely on it.
        let extras = crate::lexical_abi::extra_tokens(self.grammar)?;
        let stays = |cell: &[Action], state| matches!(cell, [Action::Shift(target)] if usize::from(target.0) == state);
        let imported = self.primary_states.is_some();
        let scanned = |id| imported && self.grammar.externals.iter().any(|e| e.symbol_id == id);
        for id in extras.iter().filter(|id| !scanned(**id)) {
            if let Some(token) = self.grammar.tokens.get(id)
                && let Some(&column) = table.symbol_to_index.get(id)
            {
                let inside = table.structured_extra(*id);
                for (state, row) in table.action_table.iter().enumerate() {
                    if state == usize::from(table.initial_state.0) && inside.is_some() {
                        continue;
                    }
                    let cell = row.get(column).ok_or_else(|| {
                        invalid(format!("state {state}: missing extra column {column}"))
                    })?;
                    crate::conflict_abi::validate_abi_cell(cell)?;
                    let leaves = crate::conflict_abi::abi_leaf_actions(cell);
                    if !leaves.is_empty() && !stays(&leaves, state) {
                        return Err(invalid(format!(
                            "state {state}: extra '{}' is also used by a syntax rule. Use distinct terminals for skipped and required input",
                            token.name
                        )));
                    }
                }
            }
        }
        // A scanner token that opens an extra with parts is shifted in the
        // initial state, and in the states where such an extra begins.
        let begins: std::collections::BTreeSet<usize> = extras
            .iter()
            .filter_map(|opening| table.structured_extra(*opening))
            .flat_map(|inside| [table.initial_state, inside])
            .map(|state| usize::from(state.0))
            .collect();
        // A supplied automaton can bind the right symbols and widths but
        // omit a required scanner slot or the loop for a wrapped extra.
        for (slot, token) in self.grammar.externals.iter().enumerate() {
            let extra = extras.contains(&token.symbol_id);
            let Some(&column) = table.symbol_to_index.get(&token.symbol_id) else {
                return Err(invalid(format!(
                    "missing column for external '{}' in scanner slot {slot}",
                    token.name
                )));
            };
            for (state, row) in table.action_table.iter().enumerate() {
                let cell = row.get(column).ok_or_else(|| {
                    invalid(format!("state {state}: missing external column {column}"))
                })?;
                crate::conflict_abi::validate_abi_cell(cell)?;
                let leaves = crate::conflict_abi::abi_leaf_actions(cell);
                let known = stays(&leaves, state) || imported && !leaves.is_empty();
                if extra && !begins.contains(&state) && !known {
                    return Err(invalid(format!(
                        "state {state}: external extra '{}' in scanner slot {slot} requires a self-loop. Register its token as an extra before constructing the automaton and use a distinct token for required input",
                        token.name
                    )));
                }
                let requires_lookahead = leaves.iter().any(Action::uses_lookahead);
                let row = table.external_scanner_states.get(state);
                let valid = row.and_then(|row| row.get(slot)).copied().unwrap_or(false);
                let enabled = table.lex_modes.get(state).is_some_and(|mode| {
                    if masked {
                        mode.external_lex_state & (1u16 << slot) != 0
                    } else {
                        valid && mode.external_lex_state != 0
                    }
                });
                // The parser of an imported grammar asks for a token without a
                // mark once its lexer has found nothing.
                let later = imported && requires_lookahead && !valid;
                if valid != enabled || requires_lookahead != valid && !later {
                    return Err(invalid(format!(
                        "state {state}: external '{}' in scanner slot {slot} has lookahead={requires_lookahead}, mask={valid}, lex mode={enabled}. Rebuild the scanner masks and lex modes",
                        token.name
                    )));
                }
            }
        }
        Ok(())
    }

    /// Raw builders can omit the rule snapshot, but an executable scanner
    /// still relies on the same per-state lookaheads in the action grid
    /// and in any independently supplied compressed stream.
    pub(super) fn binds_action_grid(&self) -> bool {
        let table = self.parse_table;
        // Metadata-only builders can declare scanner names without any
        // syntax rules or executable scanner slots (even with an EOF
        // accept sentinel). A missing count on a syntax table is stale.
        table.grammar.all_rules().next().is_some()
            || table.external_token_count != 0
            || (!self.grammar.externals.is_empty()
                && (!table.rules.is_empty() || self.grammar.all_rules().next().is_some()))
    }

    /// RuleId is positional. The syntax snapshot carried by the automaton
    /// must still describe the alternatives being emitted, even if a
    /// permutation preserved every LHS and width. Raw metadata-only builders
    /// can omit a snapshot or a derived map, but cannot supply a partial one.
    pub(super) fn check_rule_binding(&self) -> crate::Result<()> {
        let table = self.parse_table;
        let count = self.grammar.all_rules().count();
        let invalid = |detail: String| {
            crate::TableGenError::InvalidTable(format!("grammar '{}': {detail}", self.grammar.name))
        };

        let snapshot = table.grammar.all_rules().next().is_some();
        // A metadata-only builder can carry the grammar alongside a grid
        // of empty cells. Once an automaton supplies executable actions,
        // however, its positional reduction array must be complete.
        let executable = table
            .action_table
            .iter()
            .flatten()
            .any(|cell| !cell.is_empty())
            || self
                .compressed_tables
                .is_some_and(|tables| !tables.action_table.data.is_empty());
        let check_grid = executable && self.binds_action_grid();
        if (snapshot || check_grid) && table.action_table.len() != table.state_count {
            return Err(invalid(format!(
                "{} action rows for {} states",
                table.action_table.len(),
                table.state_count,
            )));
        }
        if check_grid {
            self.check_executable_grid()?;
        }
        if ((!table.rules.is_empty() || (snapshot && executable)) && table.rules.len() != count)
            || (snapshot && table.grammar.all_rules().count() != count)
        {
            return Err(invalid(format!(
                "parse table rule count disagrees with {count} grammar rules"
            )));
        }
        for (name, source) in [("grammar", self.grammar), ("parse table", &table.grammar)] {
            if !source.production_ids.is_empty() && source.production_ids.len() != count {
                return Err(invalid(format!(
                    "{name} production map must contain {count} entries"
                )));
            }
        }
        let mut original = table.grammar.all_rules();
        for (id, rule) in self.grammar.all_rules_with_ids() {
            let index = usize::from(id.0);
            // The physical ABI stride can include padding. The semantic
            // vector must address precisely the normalized RHS positions,
            // even for a single owner. Metadata-only builders can exercise
            // raw ABI rows without any executable reductions.
            if executable
                && let Some(row) = self.grammar.alias_sequences.get(&rule.production_id)
                && row.aliases.len() != rule.rhs.len()
            {
                return Err(invalid(format!(
                    "production {} alias sequence has {} entries but rule {index} has {} RHS symbols",
                    rule.production_id.0,
                    row.aliases.len(),
                    rule.rhs.len()
                )));
            }
            if let Some(row) = table.rules.get(index)
                && (row.lhs != rule.lhs || row.rhs_len != u16::from(self.checked_rhs_len(rule)?))
            {
                return Err(invalid(format!(
                    "rule {index} disagrees with the reduction row"
                )));
            }
            if snapshot && original.next() != Some(rule) {
                return Err(invalid(format!(
                    "rule {index} disagrees with the parse table grammar"
                )));
            }
            for (name, source) in [("grammar", self.grammar), ("parse table", &table.grammar)] {
                if !source.production_ids.is_empty()
                    && source.production_id_for_rule(id) != Some(rule.production_id)
                {
                    return Err(invalid(format!(
                        "{name} production map for rule {index} must select slot {}",
                        rule.production_id.0
                    )));
                }
            }
        }
        Ok(())
    }

    /// Generate production ID map
    pub(super) fn generate_production_id_map(&self) -> Vec<TokenStream> {
        // Tree-sitter uses 1-based production IDs in the parse table
        // After decoding to zero-based, runtime indexes this map by RULE ID from parse actions.
        // Therefore this map must be: rule_id -> production_id, with exactly
        // one entry per RuleId in rule order (#1060). ProductionId is
        // shareable metadata: several rules may map to one slot and slots may
        // be sparse, so sizing by production count would pad or truncate.
        // TS_RULES uses the same RuleId order; field/alias metadata stays production-indexed.
        let map_size = self.grammar.all_rules().count();

        // Initialize map with a sentinel value (u16::MAX)
        let mut rule_to_production = vec![u16::MAX; map_size];

        // Fill the map in the same rule-id order used by GLR action generation.
        // `map_size` is the rule count, so every rule has its slot.
        for (rule_id, rule) in self.grammar.all_rules().enumerate() {
            rule_to_production[rule_id] = rule.production_id.0;
        }

        // Convert to TokenStreams
        let mut production_map = Vec::new();
        for val in rule_to_production {
            production_map.push(quote! { #val });
        }

        production_map
    }
    pub(super) fn generate_production_lhs_index(&self) -> crate::Result<Vec<TokenStream>> {
        // Generate a dense array of LHS symbols in table index space, indexed by
        // production ID. Runtime reductions map encoded rule IDs through
        // PRODUCTION_ID_MAP and then index this array by that production ID.
        let production_id_count = self.calculate_counts().production_id_count as usize;
        let mut lhs_indices = vec![quote! { 0u16 }; production_id_count];

        // Get all rules sorted by production ID
        let mut rules: Vec<_> = self
            .grammar
            .rules
            .iter()
            .flat_map(|(_, rules)| rules.iter())
            .collect();
        rules.sort_by_key(|rule| rule.production_id.0);

        // For each production, get its LHS symbol in table index space
        for rule in &rules {
            let lhs_index = self.checked_lhs_column(rule)?;

            let production_index = rule.production_id.0 as usize;
            if production_index < lhs_indices.len() {
                lhs_indices[production_index] = quote! { #lhs_index };
            }
        }

        Ok(lhs_indices)
    }
    // Both rule tables contain native symbol columns. A GOTO storage offset
    // or a raw SymbolId may instead denote a terminal in that space.
    fn checked_lhs_column(&self, rule: &adze_ir::Rule) -> crate::Result<u16> {
        let lhs = self
                .parse_table
                .symbol_to_index
                .get(&rule.lhs)
                .copied()
                .ok_or_else(|| {
                    crate::TableGenError::InvalidTable(format!(
                        "grammar '{}' rule LHS symbol {} (production {}) has no column in the parse-table symbol index: regenerate the table from the same grammar",
                        self.grammar.name, rule.lhs.0, rule.production_id.0
                    ))
                })?;

        let column = u16::try_from(lhs).map_err(|_| {
            crate::TableGenError::InvalidTable(format!(
                "grammar '{}' rule LHS symbol {} (production {}) has table column {}, which exceeds the generated ABI symbol domain",
                self.grammar.name, rule.lhs.0, rule.production_id.0, lhs
            ))
        })?;
        let allowed = self.parse_table.token_count..self.parse_table.symbol_count;
        if !allowed.contains(&lhs) {
            return Err(crate::TableGenError::InvalidTable(format!(
                "grammar '{}' rule LHS symbol {} (production {}) has table column {} outside the nonterminal range {:?}",
                self.grammar.name, rule.lhs.0, rule.production_id.0, lhs, allowed,
            )));
        }
        if rule.lhs == self.parse_table.eof_symbol
            || self.grammar.tokens.contains_key(&rule.lhs)
            || self.grammar.externals.iter().any(|external| {
                self.parse_table.symbol_to_index.get(&external.symbol_id) == Some(&lhs)
            })
        {
            return Err(crate::TableGenError::InvalidTable(format!(
                "grammar '{}' rule LHS symbol {} (production {}) has table column {} reserved for a terminal or EOF",
                self.grammar.name, rule.lhs.0, rule.production_id.0, lhs,
            )));
        }
        Ok(column)
    }

    pub(super) fn generate_ts_rules(&self) -> crate::Result<Vec<TokenStream>> {
        // Syntax facts cannot be stored in shareable metadata slots: two
        // rules sharing fields/aliases may have different LHS or RHS length.
        let mut ts_rules = Vec::with_capacity(self.grammar.all_rules().count());
        // The runtime reads these as `TREE_SITTER_ORDER`, `CONTINUES`,
        // `UNIT`, `COUNTED`, `FOLLOWED` and `ENGINE`.
        let order = if self.primary_states.is_some() {
            0b1001 | u8::from(self.follows_steps) << 4 | u8::from(self.engine.is_some()) << 5
        } else {
            0
        };
        let units = unit_rules(self.grammar, self.repetitions);
        let continues = continuing_rules(self.grammar, self.repetitions);
        for ((rule, unit), continues) in self.grammar.all_rules().zip(units).zip(continues) {
            let lhs = self.checked_lhs_column(rule)?;
            let rhs_len = self.checked_rhs_len(rule)?;
            let unit = order != 0 && unit;
            let order =
                Literal::u8_unsuffixed(order | u8::from(continues) << 1 | u8::from(unit) << 2);
            ts_rules.push(quote! {
                TSRule {
                    lhs: #lhs,
                    rhs_len: #rhs_len,
                    _pad: #order,
                }
            });
        }

        Ok(ts_rules)
    }

    pub(super) fn generate_alias_tables(&self) -> crate::Result<crate::alias_abi::AliasTables> {
        crate::alias_abi::checked_alias_tables(
            self.grammar,
            self.parse_table,
            self.calculate_production_count(),
        )
    }
}

/// For each rule, whether it only gives its one part another hidden name.
fn unit_rules(
    grammar: &adze_ir::Grammar,
    repetitions: Option<&BTreeSet<adze_ir::SymbolId>>,
) -> Vec<bool> {
    // Where a rule has another name, its own node is of use.
    let mut renamed = BTreeSet::new();
    for rule in grammar.all_rules() {
        if let Some(names) = grammar.alias_sequences.get(&rule.production_id) {
            let named = rule.rhs.iter().zip(&names.aliases);
            renamed.extend(named.filter_map(|(symbol, name)| match symbol {
                adze_ir::Symbol::NonTerminal(id) if name.is_some() => Some(*id),
                _ => None,
            }));
        }
    }
    let hidden = |id| {
        repetitions.is_some_and(|known| known.contains(&id))
            || (grammar.rule_names.get(&id)).is_some_and(|name| name.starts_with('_'))
    };
    let unit = |rule: &adze_ir::Rule| {
        rule.rhs.len() == 1
            && rule.fields.is_empty()
            && hidden(rule.lhs)
            && !renamed.contains(&rule.lhs)
            && !grammar.supertypes.contains(&rule.lhs)
            && !grammar.extras.contains(&rule.lhs)
            && (grammar.alias_sequences.get(&rule.production_id))
                .is_none_or(|names| names.aliases.iter().all(Option::is_none))
    };
    grammar.all_rules().map(unit).collect()
}

/// For each rule, whether it adds to a repetition what the rule before it begins
/// one with.
fn continuing_rules(
    grammar: &adze_ir::Grammar,
    repetitions: Option<&BTreeSet<adze_ir::SymbolId>>,
) -> Vec<bool> {
    let mut before: Option<&adze_ir::Rule> = None;
    let continues = |rule| {
        let one = before.replace(rule);
        repetitions.is_some_and(|known| known.contains(&rule.lhs))
            && rule.rhs.split_first().is_some_and(|(first, element)| {
                *first == adze_ir::Symbol::NonTerminal(rule.lhs)
                    && one.is_some_and(|one| one.lhs == rule.lhs && one.rhs == element)
            })
    };
    grammar.all_rules().map(continues).collect()
}

/// Take the score from each hidden rule that Tree-sitter's parser never reduces.
///
/// Its `remove_unit_reductions` leaves out a state that can only give one
/// hidden name to what is before it, and does not look at the score of the
/// rule. In SystemVerilog, one decides between two kinds of declaration.
/// `primary_states` are those of an imported automaton.
pub fn drop_skipped_scores(
    table: &mut adze_glr_core::ParseTable,
    grammar: &adze_ir::Grammar,
    repetitions: Option<&BTreeSet<adze_ir::SymbolId>>,
    primary_states: &[u16],
) {
    use adze_glr_core::Action;

    // An extra with parts can begin in every state, so none is left out.
    let mut extras = grammar.extras.iter();
    if extras.any(|extra| grammar.rules.contains_key(extra)) {
        return;
    }
    let mut units = unit_rules(grammar, repetitions);
    // Tree-sitter has one rule for the first element and for a later one.
    for (rule, continues) in continuing_rules(grammar, repetitions).iter().enumerate() {
        if *continues && let Some([first, later]) = units.get_mut(rule.wrapping_sub(1)..=rule) {
            *later = *first;
        }
    }
    // The rules of each state of Tree-sitter, and whether it is left out.
    let mut states: BTreeMap<u16, (BTreeSet<u16>, bool)> = BTreeMap::new();
    for (first, row) in primary_states.iter().zip(&table.action_table) {
        let (rules, skipped) = states
            .entry(*first)
            .or_insert_with(|| (BTreeSet::new(), true));
        for (column, cell) in row.iter().enumerate() {
            let mut pending: Vec<&Action> = cell.iter().collect();
            while let Some(action) = pending.pop() {
                match action {
                    Action::Reduce(rule) => {
                        rules.insert(rule.0);
                    }
                    Action::Fork(branches) => pending.extend(branches),
                    Action::Error => {}
                    Action::Shift(_) => {
                        let symbol = table.index_to_symbol.get(column);
                        *skipped &= symbol.is_some_and(|symbol| grammar.extras.contains(symbol));
                    }
                    _ => *skipped = false,
                }
            }
        }
    }
    let (mut dropped, mut kept) = (BTreeSet::new(), BTreeSet::new());
    for (rules, skipped) in states.into_values() {
        let unit = |rule: &u16| units.get(usize::from(*rule)).copied().unwrap_or(false);
        let names = rules.iter().map(|rule| table.rules.get(usize::from(*rule)));
        let names: BTreeSet<_> = names.map(|rule| rule.map(|rule| rule.lhs)).collect();
        let skipped = skipped && names.len() == 1 && rules.iter().all(unit);
        (if skipped { &mut dropped } else { &mut kept }).extend(rules);
    }
    for rule in dropped.difference(&kept) {
        if let Some(score) = table.dynamic_prec_by_rule.get_mut(usize::from(*rule)) {
            *score = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{Grammar, ProductionId, Rule, SymbolId};

    fn map_value(token: &TokenStream) -> u16 {
        token.to_string().trim_end_matches("u16").parse().unwrap()
    }

    fn rule(lhs: SymbolId, production_id: ProductionId) -> Rule {
        Rule {
            lhs,
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id,
        }
    }

    /// Encode-side half of the #1060 production-map sizing contract: when a
    /// shared-ProductionId grammar has MORE rules than production slots, every
    /// rule still gets exactly one map entry in rule order. Sizing by
    /// production count (max slot + 1 = 2 here) silently drops RuleId(2),
    /// which no decoder can recover.
    #[test]
    fn test_production_id_map_keeps_rules_beyond_production_slot_count() {
        let mut grammar = Grammar::new("more_rules_than_slots".to_string());
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        // Symbol 1 is a terminal in this fixture. Use the actual nonterminal
        // so both syntax rows and the shared-production map are valid.
        let start = table.start_symbol;
        grammar.add_rule(rule(start, ProductionId(0)));
        grammar.add_rule(rule(start, ProductionId(1)));
        grammar.add_rule(rule(start, ProductionId(0)));

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let map = builder.generate_production_id_map();
        let values: Vec<u16> = map.iter().map(map_value).collect();

        assert_eq!(
            values,
            vec![0, 1, 0],
            "one entry per RuleId in rule order, even when rule count exceeds production slot count"
        );
        assert_eq!(
            builder.generate_ts_rules().unwrap().len(),
            values.len(),
            "map length must match TS_RULES (rule) count for the decode-side rule-id index"
        );
    }

    /// `TS_RULES.lhs` is a parse-table symbol column, never a `SymbolId`.
    ///
    /// A grammar/table skew (rule LHS with no table column) must fail closed.
    /// The pre-fix fallback emitted the raw `SymbolId` as the column, so the
    /// generated entry silently pointed at whichever symbol happened to own
    /// that column in the target table instead of aborting codegen.
    #[test]
    fn test_ts_rules_skewed_lhs_returns_structured_error() {
        let mut grammar = Grammar::new("skewed_ts_rules".to_string());
        // SymbolId(9) is outside the empty table's 0..4 identity index.
        grammar.add_rule(rule(SymbolId(9), ProductionId(0)));

        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        match builder.generate_ts_rules() {
            Err(crate::TableGenError::InvalidTable(message)) => {
                assert!(
                    message.contains("symbol 9"),
                    "error must name the missing LHS symbol: {message}"
                );
                assert!(
                    message.contains("production 0"),
                    "error must name the production slot: {message}"
                );
            }
            other => panic!("expected structured InvalidTable error, got {other:?}"),
        }
    }

    /// An alias that names a declared symbol still compiles to that symbol's
    /// table column (regression guard for the fail-closed change below).
    #[test]
    fn test_alias_symbol_uses_table_column_not_symbol_id() {
        let mut grammar = Grammar::new("alias_column".to_string());
        let mut table = crate::empty_table!(states: 1, terms: 3, nonterms: 1);
        let start = table.start_symbol;
        let alias_token = SymbolId(2);
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            alias_token,
            adze_ir::Token {
                name: "operator".to_string(),
                pattern: adze_ir::TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(rule(start, ProductionId(0)));
        grammar.alias_sequences.insert(
            ProductionId(0),
            adze_ir::AliasSequence {
                aliases: vec![Some("operator".to_string())],
            },
        );

        // Swap two terminals in both indexes to keep a valid non-identity map.
        table.symbol_to_index.insert(alias_token, 3);
        table.symbol_to_index.insert(SymbolId(3), 2);
        table.index_to_symbol.swap(2, 3);

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let aliases = builder
            .generate_alias_tables()
            .expect("resolvable alias compiles");
        assert_eq!(aliases.cells, [3], "alias must emit table column 3");
    }

    /// `resolve_alias_symbol` must not fall back to the raw `SymbolId` when
    /// the alias target has no parse-table column: the emitted value is a
    /// table column, so an arbitrary `SymbolId` aliases an unrelated symbol.
    #[test]
    fn test_alias_symbol_missing_table_column_returns_structured_error() {
        let mut grammar = Grammar::new("skewed_alias".to_string());
        let alias_token = SymbolId(9);
        grammar.tokens.insert(
            alias_token,
            adze_ir::Token {
                name: "operator".to_string(),
                pattern: adze_ir::TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(rule(SymbolId(1), ProductionId(0)));
        grammar.alias_sequences.insert(
            ProductionId(0),
            adze_ir::AliasSequence {
                aliases: vec![Some("operator".to_string())],
            },
        );

        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        match builder.generate_alias_tables() {
            Err(crate::TableGenError::InvalidTable(message)) => {
                assert!(
                    message.contains("operator"),
                    "error must name the alias: {message}"
                );
                assert!(
                    message.contains("symbol 9"),
                    "error must name the resolved symbol: {message}"
                );
            }
            other => panic!("expected structured InvalidTable error, got {other:?}"),
        }
    }

    /// A production whose alias-row start does not fit `u16` must fail closed
    /// with the same refusal as the legacy builder instead of truncating the
    /// offset modulo 65536 and silently presenting another production's row.
    #[test]
    fn test_alias_map_offset_out_of_u16_domain_is_refused() {
        let grammar = crate::test_helpers::test::wide_alias_grammar();
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);

        match builder.generate_alias_tables() {
            Err(err @ crate::TableGenError::InvalidTable(_)) => assert_eq!(
                err.to_string(),
                crate::test_helpers::test::WIDE_ALIAS_MAP_REFUSAL,
                "refusal must name the production, offset, and domain"
            ),
            other => panic!("expected structured InvalidTable error, got {other:?}"),
        }
    }

    #[test]
    fn equal_alias_rows_share_one_start_where_there_are_too_many() {
        let mut grammar = crate::test_helpers::test::wide_alias_grammar();
        // Only one production has a name now, and the table declares it.
        let mut row = grammar.alias_sequences[&ProductionId(2)].clone();
        row.aliases[0] = Some("start".into());
        grammar.alias_sequences.clear();
        grammar.alias_sequences.insert(ProductionId(2), row);
        let mut table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let start = SymbolId(1);
        grammar.rule_names.insert(start, "start".into());
        table.symbol_to_index.clear();
        table.symbol_to_index.insert(start, 1);
        table.index_to_symbol[1] = start;
        let builder = AbiLanguageBuilder::new(&grammar, &table);

        let width = crate::test_helpers::test::WIDE_ALIAS_STRIDE;
        let tables = builder.generate_alias_tables().unwrap();
        assert_eq!(tables.map, [0, 0, 40_000]);
        assert_eq!(tables.cells.len(), 3 * width);
        assert_eq!(tables.cells.iter().position(|cell| *cell == 1), Some(width));
    }

    #[test]
    fn abi_bounds_reject_terminal_and_outside_lhs_columns_in_both_tables() {
        let mut table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let mut grammar = Grammar::new("lhs_columns".into());
        grammar.add_rule(rule(table.start_symbol, ProductionId(2)));
        for column in [0, table.symbol_count] {
            table.symbol_to_index.insert(table.start_symbol, column);
            table
                .nonterminal_to_index
                .insert(table.start_symbol, column);
            let builder = AbiLanguageBuilder::new(&grammar, &table);
            for result in [
                builder.generate_production_lhs_index(),
                builder.generate_ts_rules(),
            ] {
                let Err(crate::TableGenError::InvalidTable(message)) = result else {
                    panic!("invalid rule LHS column {column} must be refused")
                };
                assert!(
                    message.contains("production 2")
                        && message.contains(&format!("column {column}")),
                    "{message}"
                );
            }
        }
    }

    #[test]
    fn abi_bounds_production_lhs_column_cannot_wrap_to_zero() {
        let mut table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let mut grammar = Grammar::new("lhs_bounds".to_owned());
        grammar.add_rule(rule(table.start_symbol, ProductionId(2)));
        table.symbol_to_index.insert(table.start_symbol, 65_536);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let Err(crate::TableGenError::InvalidTable(message)) =
            builder.generate_production_lhs_index()
        else {
            panic!("expected a structured LHS overflow error");
        };
        assert!(
            message.contains("production 2") && message.contains("65536"),
            "{message}"
        );
    }

    /// A grammar/table skew (rule LHS with no table column) must fail closed.
    /// Codegen pairs a grammar with the table built from it, so every rule
    /// LHS has a symbol-to-index column. The error names the LHS and
    /// production instead of aborting codegen (#879, Gate B6).
    #[test]
    fn test_production_lhs_index_skewed_pair_returns_structured_error() {
        let mut grammar = Grammar::new("skewed".to_string());
        // SymbolId(9) is outside the empty table's 0..4 identity index.
        grammar.add_rule(rule(SymbolId(9), ProductionId(0)));

        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        match builder.generate_production_lhs_index() {
            Err(crate::TableGenError::InvalidTable(message)) => {
                assert!(
                    message.contains('9'),
                    "error must name the missing LHS symbol: {message}"
                );
                assert!(
                    message.contains("production 0"),
                    "error must name the production slot: {message}"
                );
            }
            other => panic!("expected structured InvalidTable error, got {other:?}"),
        }
    }
}
