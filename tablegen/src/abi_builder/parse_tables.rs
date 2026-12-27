use super::AbiLanguageBuilder;
use crate::conflict_abi::{abi_leaf_actions, encode_leaf_action};
use adze_glr_core::Action;
use proc_macro2::TokenStream;
use quote::quote;

impl<'a> AbiLanguageBuilder<'a> {
    /// Both inputs emit the same native stream of (symbol column, action) pairs.
    #[cfg(test)]
    pub(super) fn generate_parse_tables(
        &self,
    ) -> crate::Result<(Vec<TokenStream>, Vec<TokenStream>)> {
        self.generate_small_tables(0)
    }

    pub(super) fn generate_small_tables(
        &self,
        first: usize,
    ) -> crate::Result<(Vec<TokenStream>, Vec<TokenStream>)> {
        let table = self.parse_table;
        if let Some(compressed) = self.compressed_tables {
            let actions = &compressed.action_table;
            let offsets = &actions.row_offsets;
            if offsets.len() != table.state_count + 1
                || offsets.first() != Some(&0)
                || offsets.last().copied().map(usize::from) != Some(actions.data.len())
            {
                return Err(crate::TableGenError::InvalidTable(format!(
                    "grammar '{}' compressed action offsets must span all {} entries in {} states",
                    self.grammar.name,
                    actions.data.len(),
                    table.state_count,
                )));
            }
        }
        let mut terminals = Vec::new();
        let mut nonterminals = Vec::new();
        for (&symbol, &index) in &table.symbol_to_index {
            let column = crate::abi_limits::checked_column(self.grammar, table, symbol, index)?;
            if crate::abi_limits::is_terminal(self.grammar, table, symbol) {
                terminals.push(column);
            } else {
                nonterminals.push((column, symbol));
            }
        }
        terminals.sort_unstable();
        nonterminals.sort_unstable();
        let rule_count = self.grammar.all_rules().count();
        let bound_automaton = self.binds_action_grid();

        let mut table_data = Vec::new();
        let mut map_data = Vec::new();
        let mut push_offset = |words: usize| -> crate::Result<()> {
            let offset = u32::try_from(words).map_err(|_| {
                crate::TableGenError::InvalidTable(format!(
                    "grammar '{}' small table offset {words} exceeds the native u32 domain",
                    self.grammar.name,
                ))
            })?;
            map_data.push(quote! { #offset });
            Ok(())
        };
        for state in (0..=u16::MAX).take(table.state_count).skip(first) {
            // Offsets count u16 words, not pairs.
            push_offset(table_data.len())?;
            let state_idx = usize::from(state);
            let mut emit = |column: u16, action: &Action| -> crate::Result<()> {
                let terminal = terminals.binary_search(&column).is_ok();
                // The automaton inserts a self-shift for a declared
                // extra at each state, including the initial state. An
                // explicit (extra, 0) pair preserves that loop. Missing
                // actions are omitted from this stream entirely.
                let initial_extra = state == 0
                    && terminal
                    && self.grammar.extras.iter().any(|id| {
                        table.symbol_to_index.get(id).copied() == Some(usize::from(column))
                    });
                let value = self
                    .small_value(terminal, initial_extra, action, rule_count)
                    .map_err(|reason| {
                        crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state} column {column}: {reason}",
                            self.grammar.name,
                        ))
                    })?;
                table_data.push(quote! { #column });
                table_data.push(quote! { #value });
                Ok(())
            };
            let mut has_action = vec![false; table.symbol_count];
            if let Some(compressed) = self.compressed_tables {
                let actions = &compressed.action_table;
                let entries = actions
                    .row_offsets
                    .get(state_idx..=state_idx + 1)
                    .and_then(|bounds| match bounds {
                        [start, end] => actions.data.get(usize::from(*start)..usize::from(*end)),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state} has invalid compressed action offsets",
                            self.grammar.name,
                        ))
                    })?;
                for entry in entries {
                    if usize::from(entry.symbol) >= table.symbol_count {
                        return Err(crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state} action column {} outside the native table ({} columns)",
                            self.grammar.name, entry.symbol, table.symbol_count,
                        )));
                    }
                    if bound_automaton && terminals.binary_search(&entry.symbol).is_err() {
                        // The automaton also gives a nonterminal extra a
                        // self-loop. Only its reachable terminal tokens are
                        // lexed. Preserve any real GOTO in the same column.
                        if self.grammar.extras.iter().any(|id| {
                            table.symbol_to_index.get(id).copied()
                                == Some(usize::from(entry.symbol))
                        }) && matches!(entry.action, Action::Shift(target) if target.0 == state)
                        {
                            continue;
                        }
                        return Err(crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state}: compressed action in GOTO column {}",
                            self.grammar.name, entry.symbol,
                        )));
                    }
                    for action in abi_leaf_actions(std::slice::from_ref(&entry.action)) {
                        if let Some(slot) = has_action.get_mut(usize::from(entry.symbol)) {
                            *slot = true;
                        }
                        emit(entry.symbol, &action)?;
                    }
                }
                // A parallel packed stream must still describe this
                // automaton. In-range IDs alone cannot detect a valid
                // reduction copied from a same-shape alternative.
                if bound_automaton {
                    let expected = table
                        .action_table
                        .get(state_idx)
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .flat_map(|(column, cell)| {
                            abi_leaf_actions(cell).into_iter().map(move |a| (column, a))
                        });
                    let actual = entries.iter().flat_map(|entry| {
                        abi_leaf_actions(std::slice::from_ref(&entry.action))
                            .into_iter()
                            .map(move |a| (usize::from(entry.symbol), a))
                    });
                    if !actual.eq(expected) {
                        return Err(crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state}: compressed actions disagree with the automaton",
                            self.grammar.name,
                        )));
                    }
                }
            } else if let Some(row) = table.action_table.get(state_idx) {
                for &column in &terminals {
                    if let Some(cell) = row.get(usize::from(column)) {
                        for action in abi_leaf_actions(cell) {
                            emit(column, &action)?;
                        }
                    }
                }
            }
            // Read through the declared GOTO indexing mode. Sparse direct
            // SymbolIds are storage offsets and must never be emitted as
            // native columns. ParseTable::goto also removes the MAX sentinel.
            for &(column, symbol) in &nonterminals {
                if !has_action
                    .get(usize::from(column))
                    .copied()
                    .unwrap_or(false)
                    && let Some(target) = table.goto(adze_ir::StateId(state), symbol)
                    && target.0 != 0
                {
                    emit(column, &Action::Shift(target))?;
                }
            }
        }
        push_offset(table_data.len())?;
        Ok((table_data, map_data))
    }

    /// A small terminal entry packs its action into one word. A GOTO
    /// column stores a state directly, so its high bit remains available.
    fn small_value(
        &self,
        terminal: bool,
        initial_extra: bool,
        action: &Action,
        rule_count: usize,
    ) -> Result<u16, String> {
        match action {
            Action::Shift(state)
                if (state.0 == 0 && !initial_extra)
                    || usize::from(state.0) >= self.parse_table.state_count =>
            {
                Err(format!(
                    "state {} is unavailable or would encode a missing entry",
                    state.0
                ))
            }
            Action::Shift(state) if !terminal => Ok(state.0),
            _ if !terminal => Err(format!("cannot encode {action:?} in a GOTO column")),
            Action::Shift(state) if state.0 >= 0x8000 => {
                Err(format!("shift {} overlaps the reduction tag", state.0))
            }
            // Rule indices are one-based on the wire. The last three
            // words are reserved for recovery, error and acceptance.
            Action::Reduce(rule) if rule.0 >= 0x7ffc || usize::from(rule.0) >= rule_count => {
                Err(format!(
                    "rule {} is unavailable or outside the small action range",
                    rule.0
                ))
            }
            _ => self.encode_action(action),
        }
    }

    /// Encode an action as u16
    pub(super) fn encode_action(&self, action: &Action) -> Result<u16, String> {
        encode_leaf_action(action)
    }

    /// Generate lex modes
    pub(super) fn generate_lex_modes(&self) -> Vec<TokenStream> {
        let mut modes = Vec::new();

        for state_index in 0..self.parse_table.state_count {
            let mode = self
                .parse_table
                .lex_modes
                .get(state_index)
                .copied()
                .unwrap_or(adze_glr_core::LexMode {
                    lex_state: 0,
                    external_lex_state: 0,
                });
            let lex_state = mode.lex_state;
            let external_lex_state = mode.external_lex_state;
            modes.push(quote! {
                TSLexState {
                    lex_state: #lex_state,
                    external_lex_state: #external_lex_state,
                }
            });
        }

        modes
    }
}
