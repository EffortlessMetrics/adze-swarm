use super::AbiLanguageBuilder;
use crate::conflict_abi::{abi_leaf_actions, encode_leaf_action};
use adze_glr_core::Action;
use proc_macro2::TokenStream;
use quote::quote;

impl<'a> AbiLanguageBuilder<'a> {
    /// Both inputs emit the same native stream of (symbol column, action) pairs.
    pub(super) fn generate_parse_tables(
        &self,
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
            if symbol == table.eof_symbol
                || self.grammar.tokens.contains_key(&symbol)
                || self.grammar.externals.iter().any(|e| e.symbol_id == symbol)
            {
                terminals.push(column);
            } else {
                nonterminals.push((column, symbol));
            }
        }
        terminals.sort_unstable();
        nonterminals.sort_unstable();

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
        for state in (0..=u16::MAX).take(table.state_count) {
            // Offsets count u16 words, not pairs.
            push_offset(table_data.len())?;
            let state_idx = usize::from(state);
            let mut emit = |column: u16, action: &Action| -> crate::Result<()> {
                let value = self.encode_action(action).map_err(|reason| {
                    crate::TableGenError::InvalidTable(format!(
                        "grammar '{}' state {state} column {column}: {reason}",
                        self.grammar.name,
                    ))
                })?;
                table_data.push(quote! { #column });
                table_data.push(quote! { #value });
                Ok(())
            };
            let mut action_columns = std::collections::HashSet::new();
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
                    action_columns.insert(entry.symbol);
                    for action in abi_leaf_actions(std::slice::from_ref(&entry.action)) {
                        emit(entry.symbol, &action)?;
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
                if !action_columns.contains(&column)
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

    /// Encode an action as u16
    pub(super) fn encode_action(&self, action: &Action) -> Result<u16, String> {
        encode_leaf_action(action)
    }

    /// Generate parse actions
    pub(super) fn generate_parse_actions(&self) -> crate::Result<Vec<TokenStream>> {
        // Generate production information for reduce actions
        // The array must be indexed by production ID, not sequential

        // We need to size the array based on production_id_count
        let counts = self.calculate_counts();
        let production_id_count = counts.production_id_count as usize;

        // Create array with dummy entries (Shift to state 0, which is normally Error in state 0)
        let mut actions = vec![
            quote! {
                TSParseAction {
                    action_type: 3, // Error
                    extra: 0,
                    child_count: 0,
                    dynamic_precedence: 0,
                    symbol: 0,
                }
            };
            production_id_count
        ];

        // Fill in the actual productions at their correct indices
        // We MUST use the same rule ordering as generate_ts_rules
        let mut rules: Vec<_> = self
            .grammar
            .rules
            .iter()
            .flat_map(|(_, rules)| rules.iter())
            .collect();
        rules.sort_by_key(|rule| rule.production_id.0);

        for rule in rules {
            let index = rule.production_id.0 as usize;
            let child_count = self.checked_rhs_len(rule)?;

            // Store the production ID because PARSE_ACTIONS is production-indexed.
            let symbol = rule.production_id.0;

            if index < actions.len() {
                actions[index] = quote! {
                    TSParseAction {
                        action_type: 1, // Reduce
                        extra: 0,
                        child_count: #child_count,
                        dynamic_precedence: 0,
                        symbol: #symbol,
                    }
                };
            }
        }

        Ok(actions)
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
