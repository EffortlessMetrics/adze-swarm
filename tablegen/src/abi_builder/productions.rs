use super::AbiLanguageBuilder;
use proc_macro2::TokenStream;
use quote::quote;

impl<'a> AbiLanguageBuilder<'a> {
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
            let lhs_idx = self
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

            let lhs_index = self.checked_lhs_column(rule, lhs_idx)?;

            let production_index = rule.production_id.0 as usize;
            if production_index < lhs_indices.len() {
                lhs_indices[production_index] = quote! { #lhs_index };
            }
        }

        Ok(lhs_indices)
    }
    fn checked_lhs_column(&self, rule: &adze_ir::Rule, lhs: usize) -> crate::Result<u16> {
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
        Ok(column)
    }

    pub(super) fn generate_ts_rules(&self) -> crate::Result<Vec<TokenStream>> {
        // Syntax facts cannot be stored in shareable metadata slots: two
        // rules sharing fields/aliases may have different LHS or RHS length.
        let mut ts_rules = Vec::with_capacity(self.grammar.all_rules().count());
        for rule in self.grammar.all_rules() {
            let symbol_id = rule.lhs;
            // `TSRule.lhs` is a parse-table symbol column, not a SymbolId.
            // Emitting the raw id as a column would silently alias whatever
            // symbol owns that column in the table being generated.
            let lhs = self
                .parse_table
                .nonterminal_to_index
                .get(&symbol_id)
                .or_else(|| self.parse_table.symbol_to_index.get(&symbol_id))
                .copied()
                .ok_or_else(|| {
                    crate::TableGenError::InvalidTable(format!(
                        "grammar '{}' rule LHS symbol {} (production {}) has no column in the parse-table symbol index: regenerate the table from the same grammar",
                        self.grammar.name, symbol_id.0, rule.production_id.0
                    ))
                })?;
            let lhs = self.checked_lhs_column(rule, lhs)?;
            let rhs_len = self.checked_rhs_len(rule)?;
            ts_rules.push(quote! {
                TSRule {
                    lhs: #lhs,
                    rhs_len: #rhs_len,
                    _pad: 0,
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
