//! High-level language builder producing validated Language structures.
//!
//! [`LanguageBuilder`] builds a runtime `TSLanguage` value directly; the
//! admitted code-generation pipeline uses [`crate::AbiLanguageBuilder`]. Both
//! refuse grammar/table skew instead of emitting a raw `SymbolId` where a
//! parse-table column is required.

use crate::compress::CompressedParseTable;
use crate::validation::TSLanguage;
use adze_glr_core::ParseTable;
use adze_ir::{Grammar, SymbolId};
use proc_macro2::TokenStream;
use quote::quote;
use std::os::raw::c_char;

/// Language builder that produces validated Language structs
pub struct LanguageBuilder {
    grammar: Grammar,
    parse_table: ParseTable,
    start_can_be_empty: bool,
}

impl LanguageBuilder {
    /// Create a new generator
    pub fn new(grammar: Grammar, parse_table: ParseTable) -> Self {
        Self {
            grammar,
            parse_table,
            start_can_be_empty: false,
        }
    }

    /// Set whether the start symbol can be empty (nullable)
    pub fn set_start_can_be_empty(&mut self, value: bool) {
        self.start_can_be_empty = value;
    }

    /// Generate a static Language struct with full validation
    ///
    /// # Errors
    ///
    /// - [`crate::TableGenError::InvalidTable`] when a declared alias target
    ///   lacks a unique nonzero `u16` column in the parse table, or the
    ///   reverse mapping would identify a different symbol.
    /// - [`crate::TableGenError::InvalidTable`] when the alias row width or
    ///   a row start exceeds 65,535 cells.
    /// - [`crate::TableGenError::InvalidTable`] when native table dimensions
    ///   or symbol columns exceed the reader's representation.
    /// - [`crate::TableGenError::TableGeneration`] when a token, external or
    ///   rule name cannot be represented as a NUL-terminated C string.
    #[must_use = "generation result must be checked"]
    pub fn generate_language(&self) -> crate::Result<TSLanguage> {
        // Create compressed tables
        let compressed = CompressedParseTable::from_parse_table(&self.parse_table);

        // Build the Language struct
        let language = self.build_language_struct(&compressed)?;

        // Note: Validation would be done separately by the caller
        // to avoid lifetime issues

        Ok(language)
    }

    /// Build the Language struct with all required fields
    fn build_language_struct(
        &self,
        compressed: &CompressedParseTable,
    ) -> crate::Result<TSLanguage> {
        // Count various elements
        let symbol_count = self.parse_table.symbol_count as u32;
        let state_count = self.parse_table.state_count as u32;
        // token_count includes EOF (symbol 0) plus all user-defined tokens
        let token_count = (self.grammar.tokens.len() + 1) as u32;
        let external_token_count = self.grammar.externals.len() as u32;
        let field_count = self.grammar.fields.len() as u32;

        let large_state_count = 0;
        let production_count = self.calculate_alias_production_count();
        let aliases = crate::alias_abi::checked_alias_tables(
            &self.grammar,
            &self.parse_table,
            production_count,
        )?;
        crate::abi_limits::check_native_indices(&self.grammar, &self.parse_table)?;

        // Build symbol names array
        let symbol_names = self.build_symbol_names()?;

        // Build field names array
        let field_names = self.build_field_names()?;

        // Build symbol metadata
        let symbol_metadata = self.build_symbol_metadata();

        // Build minimal parse tables for validation
        // For now, create dummy tables - in real implementation these would be
        // generated from the compressed parse table data
        let small_parse_table = self.build_small_parse_table(compressed);
        let (alias_map_ptr, alias_sequences_ptr) = if aliases.map.is_empty() {
            (std::ptr::null(), std::ptr::null())
        } else {
            (
                Box::leak(aliases.map.into_boxed_slice()).as_ptr(),
                Box::leak(aliases.cells.into_boxed_slice()).as_ptr(),
            )
        };

        Ok(TSLanguage {
            version: 15,
            symbol_count,
            alias_count: aliases.alias_count,
            token_count,
            external_token_count,
            state_count,
            large_state_count,
            production_id_count: production_count as u32,
            field_count,
            max_alias_sequence_length: aliases.stride,
            parse_table: std::ptr::null(),
            small_parse_table: Box::leak(Box::new(small_parse_table)).as_ptr(),
            small_parse_table_map: std::ptr::null(),
            parse_actions: std::ptr::null(),
            symbol_names: Box::leak(Box::new(symbol_names)).as_ptr(),
            field_names: if field_count > 0 {
                Box::leak(Box::new(field_names)).as_ptr()
            } else {
                std::ptr::null()
            },
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: Box::leak(Box::new(symbol_metadata)).as_ptr(),
            public_symbol_map: std::ptr::null(),
            alias_map: alias_map_ptr,
            alias_sequences: alias_sequences_ptr,
            lex_modes: std::ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: crate::lexical_abi::keyword_capture_index(
                &self.grammar,
                &self.parse_table.symbol_to_index,
            ),
            external_scanner_data: crate::validation::TSExternalScannerData {
                states: std::ptr::null(),
                symbol_map: std::ptr::null(),
                create: None,
                destroy: None,
                scan: None,
                serialize: None,
                deserialize: None,
            },
            primary_state_ids: std::ptr::null(),
        })
    }

    fn build_symbol_names(&self) -> Result<Vec<*const c_char>, String> {
        self.validate_symbol_name_inputs()?;

        let mut names = Vec::with_capacity(self.parse_table.symbol_count);

        for column in (0..=u16::MAX).take(self.parse_table.symbol_count) {
            let index = usize::from(column);
            let symbol_id = self
                .parse_table
                .index_to_symbol
                .get(index)
                .copied()
                .unwrap_or(SymbolId(column));
            let (name, kind) = self.symbol_name_for_index(index, symbol_id);
            names.push(Self::leak_c_string(kind, name)?);
        }

        Ok(names)
    }

    fn validate_symbol_name_inputs(&self) -> Result<(), String> {
        for token in self.grammar.tokens.values() {
            Self::check_c_string("token symbol", &token.name)?;
        }

        for external in &self.grammar.externals {
            Self::check_c_string("external symbol", &external.name)?;
        }

        for rule_name in self.grammar.rule_names.values() {
            Self::check_c_string("rule symbol", rule_name)?;
        }

        Ok(())
    }

    fn symbol_name_for_index(&self, index: usize, symbol_id: SymbolId) -> (String, &'static str) {
        if index == 0 {
            return ("end".to_string(), "symbol");
        }

        if let Some(token) = self.grammar.tokens.get(&symbol_id) {
            return (token.name.clone(), "token symbol");
        }

        if let Some(external) = self
            .grammar
            .externals
            .iter()
            .find(|external| external.symbol_id == symbol_id)
        {
            return (
                external.kind_name(&self.grammar).to_owned(),
                "external symbol",
            );
        }

        let name = self
            .grammar
            .rule_names
            .get(&symbol_id)
            .cloned()
            .unwrap_or_else(|| format!("rule_{}", symbol_id.0));
        (name, "rule symbol")
    }

    fn calculate_alias_production_count(&self) -> usize {
        self.grammar
            .alias_sequences
            .keys()
            .map(|production_id| production_id.0 as usize + 1)
            .max()
            .unwrap_or(0)
    }

    fn build_field_names(&self) -> Result<Vec<*const c_char>, String> {
        let mut names = Vec::new();

        // Add field names in lexicographic order
        let mut field_names: Vec<_> = self.grammar.fields.values().collect();
        field_names.sort_unstable_by_key(|name| name.as_str());
        for field_name in field_names {
            names.push(Self::leak_c_string("field", field_name.clone())?);
        }

        Ok(names)
    }

    fn leak_c_string(kind: &str, name: String) -> Result<*const c_char, String> {
        std::ffi::CString::new(name)
            .map(|name| Box::leak(Box::new(name)).as_ptr())
            .map_err(|err| {
                format!(
                    "{kind} name contains interior NUL at byte {}",
                    err.nul_position()
                )
            })
    }

    fn check_c_string(kind: &str, name: &str) -> Result<(), String> {
        std::ffi::CString::new(name).map(|_| ()).map_err(|err| {
            format!(
                "{kind} name contains interior NUL at byte {}",
                err.nul_position()
            )
        })
    }

    fn build_symbol_metadata(&self) -> Vec<crate::validation::TSSymbolMetadata> {
        (0..=u16::MAX)
            .take(self.parse_table.symbol_count)
            .map(|column| {
                let index = usize::from(column);
                let symbol_id = self
                    .parse_table
                    .index_to_symbol
                    .get(index)
                    .copied()
                    .unwrap_or(SymbolId(column));
                self.symbol_metadata_for_index(index, symbol_id)
            })
            .collect()
    }

    fn symbol_metadata_for_index(
        &self,
        index: usize,
        symbol_id: SymbolId,
    ) -> crate::validation::TSSymbolMetadata {
        if index == 0 {
            return crate::validation::TSSymbolMetadata {
                visible: false,
                named: false,
            };
        }

        if let Some(token) = self.grammar.tokens.get(&symbol_id) {
            let visible = !token.name.starts_with('_');
            let named = matches!(&token.pattern, adze_ir::TokenPattern::Regex(_)) && visible;
            return crate::validation::TSSymbolMetadata { visible, named };
        }

        if let Some(external) = self
            .grammar
            .externals
            .iter()
            .find(|external| external.symbol_id == symbol_id)
        {
            let visible = !external.kind_name(&self.grammar).starts_with('_');
            return crate::validation::TSSymbolMetadata {
                visible,
                named: visible,
            };
        }

        let rule_name = self
            .grammar
            .rule_names
            .get(&symbol_id)
            .cloned()
            .unwrap_or_else(|| format!("rule_{}", symbol_id.0));
        let visible = !rule_name.starts_with('_');
        crate::validation::TSSymbolMetadata {
            visible,
            named: visible,
        }
    }

    /// Build a minimal small parse table for testing
    fn build_small_parse_table(&self, _compressed: &CompressedParseTable) -> Vec<u16> {
        // Create a minimal parse table with the right dimensions
        // In real implementation, this would be generated from compressed data
        let table_size = self.parse_table.state_count * self.parse_table.symbol_count;
        vec![0xFFFE; table_size] // Fill with error actions for now
    }

    /// Generate Rust code that defines `language()`, which returns the language.
    ///
    /// Include the output in a module that imports
    /// `adze::pure_parser::TSLanguage`. The output of
    /// [`AbiLanguageBuilder::try_generate_for_module`](crate::AbiLanguageBuilder::try_generate_for_module)
    /// sits in a private module, so its names and imports stay apart from yours.
    /// A grammar and table that it refuses produce a `compile_error!` with the
    /// reason. Call it directly to handle the error.
    pub fn generate_language_code(&self) -> TokenStream {
        crate::AbiLanguageBuilder::new(&self.grammar, &self.parse_table)
            .try_generate_for_module()
            .map(|module| {
                quote! {
                    #[allow(dead_code)]
                    mod adze_generated_language {
                        #module
                    }

                    /// Return a pointer to the static Adze language.
                    pub fn language() -> *const TSLanguage {
                        &adze_generated_language::LANGUAGE
                    }
                }
            })
            .unwrap_or_else(|error| {
                let message = format!("cannot generate `{}`: {error}", self.grammar.name);
                quote! { compile_error!(#message); }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_glr_core::Action;
    use adze_ir::*;

    fn create_test_grammar() -> Grammar {
        let mut grammar = Grammar {
            name: "test".to_string(),
            ..Default::default()
        };

        // Add a simple token
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );

        // Add a simple rule
        grammar.add_rule(Rule {
            lhs: SymbolId(0),
            rhs: vec![Symbol::Terminal(SymbolId(1))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        // Add field names
        grammar.fields.insert(FieldId(0), "value".to_string());

        grammar
    }

    fn create_test_parse_table() -> ParseTable {
        let mut table = crate::test_helpers::test::make_minimal_table(
            vec![vec![vec![]; 2]; 3], // 3 states, 2 symbols
            vec![vec![crate::test_helpers::test::INVALID; 2]; 3],
            vec![],
            adze_ir::SymbolId(1), // start_symbol
            adze_ir::SymbolId(1), // eof_symbol
            0,                    // external_token_count
        );

        // Add some basic actions
        // Since we don't have an actions field, just initialize the action table with proper size
        table.action_table = vec![vec![vec![Action::Error]; table.symbol_count]; table.state_count];

        table
    }

    #[test]
    fn test_language_builder_creation() {
        let grammar = create_test_grammar();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        // Just verify it can be created
        assert!(builder.grammar.name == "test");
    }

    /// The legacy authority must refuse the same oversized alias row with the
    /// same text as `AbiLanguageBuilder`, not clamp the offset to `u16::MAX`.
    #[test]
    fn test_alias_map_offset_out_of_u16_domain_is_refused() {
        let grammar = crate::test_helpers::test::wide_alias_grammar();
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = LanguageBuilder::new(grammar, table);

        let err = match builder.generate_language() {
            Ok(_) => panic!("out-of-range alias-map offset must be refused"),
            Err(err) => err,
        };
        let message = match err {
            crate::TableGenError::InvalidTable(_) => err.to_string(),
            other => panic!("expected structured InvalidTable error, got {other:?}"),
        };
        assert_eq!(message, crate::test_helpers::test::WIDE_ALIAS_MAP_REFUSAL);
    }

    #[test]
    fn test_generate_language() {
        let grammar = create_test_grammar();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let result = builder.generate_language();
        assert!(result.is_ok());

        let language = result.unwrap();
        assert_eq!(language.version, 15);
        assert_eq!(language.symbol_count, 2);
        assert_eq!(language.state_count, 3);
    }

    #[test]
    fn test_build_symbol_names() {
        let grammar = create_test_grammar();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let names = builder.build_symbol_names().expect("symbol names");
        assert_eq!(names.len(), builder.parse_table.symbol_count);
        assert_eq!(
            // SAFETY: `names[0]` is a leaked CString pointer from `build_symbol_names`.
            unsafe { std::ffi::CStr::from_ptr(names[0]).to_str().unwrap() },
            "end"
        );
        // Should have at least the token name
        assert!(
            // SAFETY: `name` points to a string literal leaked by `build_symbol_names`,
            // so it is valid, null-terminated, and lives for 'static.
            names.iter().any(|&name| unsafe {
                std::ffi::CStr::from_ptr(name).to_str().unwrap() == "number"
            })
        );
    }

    #[test]
    fn unrelated_rule_label_cannot_reassign_a_visible_scanner_kind() {
        for label in ["root", "_unused", "source_file", "_adze_external_1"] {
            let mut grammar = builder::GrammarBuilder::new("unrelated_label")
                .external("scan")
                .rule("root", vec!["scan"])
                .start("root")
                .try_build()
                .unwrap();
            let scan = grammar.externals[0].symbol_id;
            let declared = crate::TypedCstGenerator::new(&grammar)
                .generate()
                .to_string();
            assert!(declared.contains("pub struct Scan"));
            grammar.rule_names.insert(scan, label.into());
            assert_eq!(
                crate::TypedCstGenerator::new(&grammar)
                    .generate()
                    .to_string(),
                declared
            );
            grammar.rules.entry(scan).or_default();
            assert_eq!(
                crate::TypedCstGenerator::new(&grammar)
                    .generate()
                    .to_string(),
                declared
            );
            let ff = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
            let table = adze_glr_core::build_lr1_automaton(&grammar, &ff).unwrap();
            let meta = table
                .symbol_metadata
                .iter()
                .find(|m| m.symbol_id == scan)
                .unwrap();
            assert_eq!(meta.name, "scan");
            assert!(meta.is_visible && meta.is_named && meta.is_terminal);
            let types = crate::node_types::NodeTypesGenerator::new(&grammar)
                .generate_static()
                .unwrap();
            let inventory: Vec<serde_json::Value> = serde_json::from_str(&types).unwrap();
            for kind in ["root", "scan"] {
                assert_eq!(
                    inventory.iter().filter(|row| row["type"] == kind).count(),
                    1
                );
            }
            let col = table.symbol_to_index[&scan];
            let builder = LanguageBuilder::new(grammar, table);
            assert_eq!(builder.symbol_name_for_index(col, scan).0, "scan");
            let flags = builder.build_symbol_metadata();
            assert!(flags[col].visible && flags[col].named);
        }
    }

    #[test]
    fn named_empty_bucket_has_no_static_node_or_typed_wrapper() {
        let mut grammar = builder::GrammarBuilder::new("reservation")
            .token("a", "a")
            .rule("root", vec!["a"])
            .start("root")
            .try_build()
            .unwrap();
        let inventory = |g: &adze_ir::Grammar| {
            crate::node_types::NodeTypesGenerator::new(g)
                .generate_static()
                .unwrap()
        };
        let expected = inventory(&grammar);
        let wrappers = crate::TypedCstGenerator::new(&grammar)
            .generate()
            .to_string();
        let ff = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &ff).unwrap();
        let serialize =
            |g: &adze_ir::Grammar| crate::serializer::serialize_language(g, &table, None).unwrap();
        let serialized = serialize(&grammar);
        grammar.rules.entry(adze_ir::SymbolId(5)).or_default();
        grammar
            .rule_names
            .insert(adze_ir::SymbolId(5), "unused".into());
        assert_eq!(serialize(&grammar), serialized);
        assert_eq!(inventory(&grammar), expected);
        assert_eq!(
            crate::TypedCstGenerator::new(&grammar)
                .generate()
                .to_string(),
            wrappers
        );
    }

    #[test]
    fn shadowed_scanner_is_private_in_the_language_and_static_inventory() {
        let grammar = builder::GrammarBuilder::new("shadow")
            .external("item")
            .rule("root", vec!["item"])
            .rule("item", vec!["value"])
            .token("value", "a")
            .start("root")
            .try_build()
            .unwrap();
        let scanner = grammar.externals[0].symbol_id;
        let item = grammar.find_symbol_by_name("item").unwrap();
        let types = crate::node_types::NodeTypesGenerator::new(&grammar)
            .generate_static()
            .unwrap();
        let inventory: Vec<serde_json::Value> = serde_json::from_str(&types).unwrap();
        assert_eq!(
            inventory.iter().filter(|row| row["type"] == "item").count(),
            1
        );
        let ff = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &ff).unwrap();
        let scanner_column = table.symbol_to_index[&scanner];
        let item_column = table.symbol_to_index[&item];
        let static_flags = crate::language_gen::LanguageGenerator::new(&grammar, &table)
            .generate_symbol_metadata_public();
        assert_eq!(static_flags[scanner_column] & 3, 0);
        assert_eq!(static_flags[item_column] & 3, 3);
        let builder = LanguageBuilder::new(grammar, table);
        let scanner_name = builder.symbol_name_for_index(scanner_column, scanner).0;
        assert!(scanner_name.starts_with('_'));
        assert_eq!(builder.symbol_name_for_index(item_column, item).0, "item");
        let flags = builder.build_symbol_metadata();
        assert!(!flags[scanner_column].named && !flags[scanner_column].visible);
        assert!(flags[item_column].named && flags[item_column].visible);
    }

    #[test]
    fn test_build_field_names() {
        let grammar = create_test_grammar();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let names = builder.build_field_names().expect("field names");
        assert_eq!(names.len(), builder.grammar.fields.len());
        assert_eq!(
            // SAFETY: `names[0]` is a leaked CString pointer from `build_field_names`.
            unsafe { std::ffi::CStr::from_ptr(names[0]).to_str().unwrap() },
            "value"
        );
    }

    #[test]
    fn test_generate_language_rejects_token_name_with_nul() {
        let mut grammar = create_test_grammar();
        grammar
            .tokens
            .get_mut(&SymbolId(1))
            .expect("test token")
            .name = "num\0ber".to_string();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let err = match builder.generate_language() {
            Ok(_) => panic!("interior NUL token name should be rejected"),
            Err(err) => err.to_string(),
        };
        assert!(
            err.contains("token symbol name contains interior NUL"),
            "{err}"
        );
    }

    #[test]
    fn test_generate_language_rejects_external_name_with_nul() {
        let mut grammar = create_test_grammar();
        grammar.externals.push(ExternalToken {
            name: "external\0token".to_string(),
            symbol_id: SymbolId(2),
        });
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let err = match builder.generate_language() {
            Ok(_) => panic!("interior NUL external name should be rejected"),
            Err(err) => err.to_string(),
        };
        assert!(
            err.contains("external symbol name contains interior NUL"),
            "{err}"
        );
    }

    #[test]
    fn test_generate_language_rejects_field_name_with_nul() {
        let mut grammar = create_test_grammar();
        grammar.fields.insert(FieldId(1), "bad\0field".to_string());
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let err = match builder.generate_language() {
            Ok(_) => panic!("interior NUL field name should be rejected"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("field name contains interior NUL"), "{err}");
    }

    /// Build a grammar whose production 0 aliases its single terminal as
    /// `operator`, with that terminal at `alias_token`.
    fn create_alias_grammar(name: &str, start: SymbolId, alias_token: SymbolId) -> Grammar {
        let mut grammar = Grammar::new(name.to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            alias_token,
            Token {
                name: "operator".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(alias_token)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.alias_sequences.insert(
            ProductionId(0),
            AliasSequence {
                aliases: vec![Some("operator".to_string())],
            },
        );
        grammar.max_alias_sequence_length = 1;
        grammar
    }

    /// An alias naming a declared symbol still compiles to that symbol's
    /// parse-table column (regression guard for the fail-closed change below).
    #[test]
    fn test_alias_symbol_uses_table_column_not_symbol_id() {
        let alias_token = SymbolId(2);
        let mut parse_table = crate::empty_table!(states: 1, terms: 3, nonterms: 1);
        let grammar = create_alias_grammar("alias_column", parse_table.start_symbol, alias_token);

        // Swap two terminals in both indexes to keep a valid non-identity map.
        parse_table.symbol_to_index.insert(alias_token, 3);
        parse_table.symbol_to_index.insert(SymbolId(3), 2);
        parse_table.index_to_symbol.swap(2, 3);

        let language = LanguageBuilder::new(grammar, parse_table)
            .generate_language()
            .expect("resolvable alias compiles");

        assert_eq!(language.production_id_count, 1);
        assert_eq!(language.max_alias_sequence_length, 1);
        assert_eq!(language.alias_count, 1);
        // SAFETY: `generate_language` leaks `production_id_count *
        // max_alias_sequence_length` alias entries for the returned language.
        let alias_sequence = unsafe {
            std::slice::from_raw_parts(
                language.alias_sequences,
                language.production_id_count as usize * language.max_alias_sequence_length as usize,
            )
        };
        assert_eq!(
            alias_sequence,
            &[3],
            "alias must emit the table column 3, not the raw SymbolId {}",
            alias_token.0
        );
    }

    /// A declared alias target with no parse-table column is a grammar/table
    /// skew: alias sequences store columns, so the raw `SymbolId` would alias
    /// an unrelated symbol. It must fail closed with a structured refusal.
    #[test]
    fn test_alias_symbol_missing_table_column_returns_structured_error() {
        let alias_token = SymbolId(9);
        let grammar = create_alias_grammar("skewed_alias", SymbolId(1), alias_token);

        let parse_table = create_test_parse_table(); // columns 0 and 1 only
        let err = LanguageBuilder::new(grammar, parse_table)
            .generate_language()
            .err()
            .expect("a declared alias target without a table column must be refused");

        match err {
            crate::TableGenError::InvalidTable(message) => {
                assert!(
                    message.contains("alias 'operator'"),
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

    /// A table column outside the generated ABI symbol domain is refused
    /// rather than truncated into the `u16` alias sequence.
    #[test]
    fn test_alias_symbol_column_outside_symbol_domain_is_refused() {
        let alias_token = SymbolId(2);
        let grammar = create_alias_grammar("wide_alias", SymbolId(1), alias_token);

        let mut parse_table = create_test_parse_table();
        parse_table
            .symbol_to_index
            .insert(alias_token, usize::from(u16::MAX) + 1);

        let err = LanguageBuilder::new(grammar, parse_table)
            .generate_language()
            .err()
            .expect("a column outside the u16 ABI symbol domain must be refused");
        match err {
            crate::TableGenError::InvalidTable(message) => {
                assert!(
                    message.contains("exceeds the generated ABI symbol domain"),
                    "{message}"
                );
                assert!(message.contains("65536"), "{message}");
            }
            other => panic!("expected structured InvalidTable error, got {other:?}"),
        }
    }

    #[test]
    fn test_build_symbol_metadata() {
        let grammar = create_test_grammar();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let metadata = builder.build_symbol_metadata();
        assert_eq!(metadata.len(), builder.parse_table.symbol_count);
        assert!(!metadata[0].visible);
        assert!(!metadata[0].named);
    }

    #[test]
    fn test_language_generator_code() {
        let grammar = create_test_grammar();
        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        // This table does not match the grammar. The reason must reach the
        // user's build instead of a null language.
        let code = builder.generate_language_code().to_string();
        assert!(code.starts_with("compile_error !"), "{code}");
        assert!(code.contains("cannot generate `test`"), "{code}");
    }

    #[test]
    fn generated_language_code_is_the_admitted_module() {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("numbers")
            .token("number", "0")
            .rule("value", vec!["number"])
            .start("value")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets)
            .unwrap()
            .normalize_eof_to_zero()
            .with_detected_goto_indexing();

        let expected = crate::AbiLanguageBuilder::new(&grammar, &table)
            .try_generate_for_module()
            .unwrap()
            .to_string();
        let code = LanguageBuilder::new(grammar, table)
            .generate_language_code()
            .to_string();
        assert!(code.contains(&expected), "{code}");
        assert!(code.contains("pub fn language () -> * const TSLanguage"));
    }

    #[test]
    fn test_language_with_externals() {
        let mut grammar = create_test_grammar();

        // Add external token
        grammar.externals.push(ExternalToken {
            name: "comment".to_string(),
            symbol_id: SymbolId(100),
        });

        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let result = builder.generate_language();
        assert!(result.is_ok());

        let language = result.unwrap();
        assert_eq!(language.external_token_count, 1);
    }

    #[test]
    fn test_language_with_multiple_fields() {
        let mut grammar = create_test_grammar();

        // Add more fields
        grammar.fields.insert(FieldId(1), "left".to_string());
        grammar.fields.insert(FieldId(2), "operator".to_string());
        grammar.fields.insert(FieldId(3), "right".to_string());

        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);

        let result = builder.generate_language();
        assert!(result.is_ok());

        let language = result.unwrap();
        assert_eq!(language.field_count, 4);
    }

    #[test]
    fn test_build_field_names_are_lexicographically_sorted() {
        let mut grammar = create_test_grammar();
        grammar.fields.clear();
        grammar.fields.insert(FieldId(2), "right".to_string());
        grammar.fields.insert(FieldId(1), "left".to_string());
        grammar.fields.insert(FieldId(3), "operator".to_string());

        let parse_table = create_test_parse_table();
        let builder = LanguageBuilder::new(grammar, parse_table);
        let names = builder.build_field_names().expect("field names");

        let fields: Vec<&str> = names
            .iter()
            .map(|&ptr| {
                // SAFETY: `ptr` values are leaked `CString` pointers produced by
                // `build_field_names`, so they are valid and nul-terminated.
                unsafe { std::ffi::CStr::from_ptr(ptr).to_str().unwrap() }
            })
            .collect();

        assert_eq!(fields, vec!["left", "operator", "right"]);
    }
}
