#![cfg_attr(feature = "strict_docs", allow(missing_docs))]
//! Generate static language structures for Adze's native parser ABI.

use crate::compress::CompressedTables;
use crate::packed;
use adze_glr_core::ParseTable;
use adze_ir::Grammar;
use proc_macro2::TokenStream;
use quote::quote;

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

// Submodules host the SRP-decomposed helpers used by `generate`.
// They are declared after `debug_trace!` so the macro is in scope.
mod code_pieces;
mod counts;
mod dense;
#[cfg(debug_assertions)]
mod diagnostics;
mod fields;
mod metadata;
mod parse_tables;
mod productions;
#[doc(hidden)]
pub use productions::drop_skipped_scores;
mod symbols;

/// Maximum RHS length representable in the generated ABI.
///
/// `TSRule.rhs_len` and `TSParseAction.child_count` are `u8` in the
/// Tree-sitter-compatible ABI, so productions longer than this cannot be
/// emitted faithfully and must be rejected at generation time (#1077).
pub const MAX_ABI_RHS_LENGTH: usize = u8::MAX as usize;

/// Builder for generating ABI-compatible language structures
pub struct AbiLanguageBuilder<'a> {
    grammar: &'a Grammar,
    parse_table: &'a ParseTable,
    compressed_tables: Option<&'a CompressedTables>,
    pair_stream: bool,
    scanner: ScannerSource,
    primary_states: Option<&'a [u16]>,
    reserved: Option<&'a crate::lexer_gen::ReservedWords>,
    /// The hidden rules behind `repeat`, for an imported grammar.
    repetitions: Option<&'a std::collections::BTreeSet<adze_ir::SymbolId>>,
    follows_steps: bool,
    engine: Option<TokenStream>,
}

/// The scanner behind a grammar's external tokens.
#[doc(hidden)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ScannerSource {
    /// The Rust scanner registered under the grammar's name when a parse
    /// starts. Without one, no external token is recognized.
    #[default]
    Registered,
    /// A Rust scanner type in scope where the generated module is included.
    Rust(String),
    /// A Tree-sitter C scanner. The build must link its
    /// `tree_sitter_<name>_external_scanner_*` functions.
    C,
}

/// Name of the `TSLexer::log` function that a build links with a C scanner.
#[doc(hidden)]
pub fn c_scanner_log_symbol(grammar: &str) -> String {
    format!("tree_sitter_{grammar}_adze_scanner_log")
}

impl<'a> AbiLanguageBuilder<'a> {
    pub fn new(grammar: &'a Grammar, parse_table: &'a ParseTable) -> Self {
        Self {
            grammar,
            parse_table,
            compressed_tables: None,
            pair_stream: false,
            scanner: ScannerSource::default(),
            primary_states: None,
            reserved: None,
            repetitions: None,
            follows_steps: false,
            engine: None,
        }
    }

    /// Select the scanner to call. The default is a registered Rust scanner.
    #[doc(hidden)]
    pub fn with_scanner(mut self, scanner: ScannerSource) -> Self {
        self.scanner = scanner;
        self
    }

    /// For a grammar imported from Tree-sitter, name for each state the first
    /// one that Tree-sitter would not tell apart. The parser then chooses
    /// between unranked readings as Tree-sitter does. For each state again, the
    /// number of trees whose symbols count follows.
    #[doc(hidden)]
    pub fn with_primary_states(mut self, states: &'a [u16]) -> Self {
        let whole = states.len() == 2 * self.parse_table.state_count;
        self.primary_states = Some(states).filter(|_| whole);
        self
    }

    /// Let the parser of such a grammar take Tree-sitter's own steps instead of
    /// following every reading. It then finds the one tree of Tree-sitter, and
    /// no ambiguities.
    #[doc(hidden)]
    pub fn with_followed_steps(mut self, follows: bool) -> Self {
        self.follows_steps = follows;
        self
    }

    /// By lexer mode, the tokens that it reads although no state of the mode
    /// has an action for them.
    #[doc(hidden)]
    pub fn with_reserved(
        mut self,
        words: &'a std::collections::BTreeMap<u16, std::collections::BTreeSet<adze_ir::SymbolId>>,
    ) -> Self {
        self.reserved = Some(words);
        self
    }

    /// Name the hidden rules behind `repeat` in such a grammar.
    #[doc(hidden)]
    pub fn with_repetitions(
        mut self,
        rules: &'a std::collections::BTreeSet<adze_ir::SymbolId>,
    ) -> Self {
        self.repetitions = Some(rules);
        self
    }

    /// Parse with `adze-engine`. The expression is a pointer to the engine's own
    /// language for such a grammar. The tables here then only serve searches for
    /// other readings of a text.
    #[doc(hidden)]
    pub fn with_engine(mut self, language: TokenStream) -> Self {
        self.engine = Some(language);
        self
    }

    pub fn with_compressed_tables(mut self, tables: &'a CompressedTables) -> Self {
        self.compressed_tables = Some(tables);
        self
    }

    /// Emit every state in the packed form that compressed tables use, without
    /// an intermediate [`CompressedTables`]. Its u16 row offsets cannot index
    /// the tables of a large grammar, but the generated module can.
    #[doc(hidden)]
    pub fn with_packed_states(mut self) -> Self {
        self.pair_stream = true;
        self
    }

    /// Get the name of a symbol for debugging
    #[cfg(debug_assertions)]
    fn get_symbol_name(&self, symbol_id: adze_ir::SymbolId) -> String {
        if symbol_id == self.parse_table.eof_symbol {
            "end".to_string()
        } else if let Some(name) = self.grammar.rule_names.get(&symbol_id) {
            name.clone()
        } else if let Some(token) = self.grammar.tokens.get(&symbol_id) {
            token.name.clone()
        } else {
            format!("???{}", symbol_id.0)
        }
    }

    /// The single checked RHS-length fact shared by all ABI child-count
    /// consumers (`TS_RULES.rhs_len`, `PARSE_ACTIONS.child_count`).
    pub(super) fn checked_rhs_len(&self, rule: &adze_ir::Rule) -> crate::Result<u8> {
        // Normalization represents an empty alternative with a singleton
        // Epsilon marker. It consumes no syntax child (as LR items already
        // enforce), so both ABI syntax tables must advertise width zero.
        let observed = if matches!(rule.rhs.as_slice(), [adze_ir::Symbol::Epsilon]) {
            0
        } else {
            rule.rhs.len()
        };
        u8::try_from(observed).map_err(|_| crate::TableGenError::RhsLengthExceedsAbiLimit {
            grammar: self.grammar.name.clone(),
            rule: self
                .grammar
                .rule_names
                .get(&rule.lhs)
                .cloned()
                .unwrap_or_else(|| format!("symbol_{}", rule.lhs.0)),
            production_id: rule.production_id.0,
            observed,
            limit: MAX_ABI_RHS_LENGTH,
        })
    }

    /// Generate the complete language module, rejecting unsupported lexer
    /// patterns and productions whose RHS length exceeds [`MAX_ABI_RHS_LENGTH`] before any code is emitted.
    /// A declared alias must map to a unique nonzero `u16` column in the
    /// parse table and agree with its reverse mapping.
    ///
    /// Returns [`crate::TableGenError::InvalidTable`] if the alias row width
    /// or a row start exceeds 65,535 cells, or if a production ID needs
    /// more than 65,535 metadata slots (including gaps). Native table
    /// counts, columns, field offsets, field counts and child positions are
    /// checked before emission. Each field must refer to a declared field
    /// ID and an existing syntax child.
    ///
    /// The generated library exports `tree_sitter_<name>` with C calling
    /// convention. It returns Adze's native `TSLanguage`. Each export must
    /// be unique in the linked library and use an ASCII identifier. For
    /// embedded parsers, use [`Self::try_generate_for_module`].
    pub fn try_generate(&self) -> crate::Result<TokenStream> {
        self.generate_language(true)
    }

    /// Generate a Rust module with a module-scoped language entry point.
    /// Identically named grammars in separate modules can then coexist.
    ///
    /// Without a compressed stream, fully materialized deterministic
    /// leading states use indexed native actions. The first branching
    /// state and every state after it keep the ordered pair representation.
    pub fn try_generate_for_module(&self) -> crate::Result<TokenStream> {
        self.generate_language(false)
    }

    fn generate_language(&self, export_symbol: bool) -> crate::Result<TokenStream> {
        if self.grammar.all_rules().count() > u16::MAX as usize {
            return Err(crate::TableGenError::InvalidInput(
                "rule count exceeds native ABI capacity",
            ));
        }
        let language_name = &self.grammar.name;
        // IR and JSON inputs need not be Rust identifiers. Validate the
        // entire name before emitting code. Rust requires ASCII for
        // unmangled symbols, but accepts Unicode in embedded modules.
        let name = format!("tree_sitter_{language_name}");
        let language_fn_ident = match name
            .parse::<TokenStream>()
            .ok()
            .and_then(|ts| ts.into_iter().next())
        {
            Some(proc_macro2::TokenTree::Ident(id))
                if id == name && (!export_symbol || name.is_ascii()) =>
            {
                id
            }
            _ => {
                return Err(crate::TableGenError::InvalidInput(
                    "invalid language function name",
                ));
            }
        };
        // SAFETY: Standalone consumers reserve this grammar's export name.
        // Embedded modules keep Rust symbol mangling to avoid collisions.
        let export = export_symbol.then(|| quote! { #[unsafe(no_mangle)] });

        // Retain the more specific alias diagnostics before general bounds
        // checks. Validate dimensions before allocating the generated tables.
        let aliases = self.generate_alias_tables()?;
        crate::abi_limits::check_native_indices(self.grammar, self.parse_table)?;
        self.check_rule_binding()?;

        // Generate lexer function with symbol mapping
        let lexer_code = crate::lexer_gen::try_generate_lexer_with_table(
            self.grammar,
            &self.parse_table.symbol_to_index,
            Some(self.parse_table),
            self.reserved,
        )?;

        #[cfg(debug_assertions)]
        {
            self.log_generation_start(language_name);
            self.log_state0_actions();
        }

        let counts = self.calculate_counts();
        // Sparse IDs can require more slots than there are syntax rules.
        // The native ABI advertises the same dense allocation in both
        // production_id_count (u32) and production_count (u16).
        let production_count = u16::try_from(counts.production_id_count).map_err(|_| {
            crate::TableGenError::InvalidTable(format!(
                "grammar '{}' production {} requires {} metadata slots, which exceeds the generated ABI production count domain (maximum {})",
                self.grammar.name,
                counts.production_id_count - 1,
                counts.production_id_count,
                u16::MAX,
            ))
        })?;

        // Generate all static data with deterministic ordering.
        let (symbol_names, mut symbol_name_ptrs) = self.generate_symbol_names();
        // Behind the last name. `ENGINE` in the first rule says so.
        symbol_name_ptrs.extend(
            (self.engine.iter()).map(|engine| quote! { SyncPtr::new(#engine.cast::<u8>()) }),
        );
        let engine_ptr_count = self.engine.as_ref().map(|_| quote! { + 1 });
        let (field_names, field_name_ptrs) = self.generate_field_names();
        let symbol_metadata = self.generate_symbol_metadata()?;
        let native = self.generate_parse_actions(!export_symbol)?;
        let (parse_table_data, small_parse_table_map) =
            self.generate_small_tables(native.states)?;
        let parse_table_data = packed::u16_array(&parse_table_data);
        let small_parse_table_map = packed::u32_array(&small_parse_table_map);
        let parse_actions = native.records;
        let dense_cells = packed::u16_array(&native.cells);
        let lex_modes = packed::lex_mode_array(&self.generate_lex_modes());
        let (field_map_slices, field_map_entries) = self.generate_field_maps()?;
        let public_symbol_map = self.generate_public_symbol_map();
        let primary_state_ids = packed::u16_array(&self.generate_primary_state_ids());
        let production_id_map = self.generate_production_id_map();
        let production_lhs_index = self.generate_production_lhs_index()?;
        let ts_rules = self.generate_ts_rules()?;
        let variant_symbol_map = self.generate_variant_symbol_map()?;

        // Build conditional fragments via the SRP-decomposed helpers.
        let (external_scanner_code, external_scanner_struct) = self.build_external_scanner_pieces();
        let alias_pieces = self.build_alias_table_pieces(&aliases);
        let field_names_array = self.build_field_names_array(&counts, &field_name_ptrs);

        #[cfg(debug_assertions)]
        self.log_lexer_token_mapping(&counts);

        // Bind LanguageCounts fields and alias fragments into named locals so
        // the `quote!` template below can interpolate them directly.
        let symbol_count = counts.symbol_count;
        let alias_count = aliases.alias_count;
        let token_count = counts.token_count;
        let external_token_count = counts.external_token_count;
        let state_count = counts.state_count;
        let large_state_count = u32::try_from(native.states)
            .map_err(|_| crate::TableGenError::InvalidInput("large state count overflow"))?;
        let production_id_count = counts.production_id_count;
        let field_count = counts.field_count;
        let max_alias_sequence_length = aliases.stride;
        let alias_tables = &alias_pieces.tables;
        let alias_map_ptr = &alias_pieces.map_ptr;
        let alias_sequences_ptr = &alias_pieces.sequences_ptr;
        let keyword_capture_token = crate::lexical_abi::keyword_capture_index(
            self.grammar,
            &self.parse_table.symbol_to_index,
        );

        Ok(quote! {
            use adze::pure_parser::{TSLanguage, TSParseAction, TSRule, SyncPtr, TREE_SITTER_LANGUAGE_VERSION, ExternalScanner, TSLexState};

            // Lexer implementation
            #lexer_code

            // Symbol names (null-terminated strings)
            #(#symbol_names)*

            // Symbol name pointers array
            const SYMBOL_NAME_PTRS_LEN: usize = #symbol_count as usize #engine_ptr_count;
            static SYMBOL_NAME_PTRS: [SyncPtr; SYMBOL_NAME_PTRS_LEN] = [
                #(#symbol_name_ptrs),*
            ];

            // Field names (null-terminated strings)
            #(#field_names)*

            // Field name pointers array - handle empty case specially
            #field_names_array

            // Symbol metadata (visibility, named, etc.)
            static SYMBOL_METADATA: &[u8] = &[#(#symbol_metadata),*];

            // Parse table (for large states - empty if all states are compressed)
            static PARSE_TABLE: &[u16] = &#dense_cells;

            // Small parse table (compressed states data)
            pub static SMALL_PARSE_TABLE: &[u16] = &#parse_table_data;

            // Small parse table map
            pub static SMALL_PARSE_TABLE_MAP: &[u32] = &#small_parse_table_map;

            // Parse actions
            static PARSE_ACTIONS: &[TSParseAction] = &[#(#parse_actions),*];

            // Lex modes
            static LEX_MODES: &[TSLexState] = &#lex_modes;

            // Field map slices
            static FIELD_MAP_SLICES: &[u16] = &[#(#field_map_slices),*];

            // Field map entries
            static FIELD_MAP_ENTRIES: &[u16] = &[#(#field_map_entries),*];

            // Public symbol map
            static PUBLIC_SYMBOL_MAP: &[u16] = &[#(#public_symbol_map),*];

            // Primary state IDs
            static PRIMARY_STATE_IDS: &[u16] = &#primary_state_ids;

            // Production ID map (maps encoded rule IDs to production IDs)
            static PRODUCTION_ID_MAP: &[u16] = &[#(#production_id_map),*];

            // Production LHS index (maps production IDs to LHS symbols in table index space)
            static PRODUCTION_LHS_INDEX: &[u16] = &[#(#production_lhs_index),*];

            // Alias metadata
            #alias_tables

            // Rule metadata for GLR parsing
            static TS_RULES: &[TSRule] = &[#(#ts_rules),*];

            // Variant symbol map (for Extract trait to use)
            #variant_symbol_map

            // External scanner support (if needed)
            #external_scanner_code

            // The language structure
            pub static LANGUAGE: TSLanguage = TSLanguage {
                version: TREE_SITTER_LANGUAGE_VERSION,
                symbol_count: #symbol_count,
                alias_count: #alias_count,
                token_count: #token_count,
                external_token_count: #external_token_count,
                state_count: #state_count,
                large_state_count: #large_state_count,
                production_id_count: #production_id_count,
                field_count: #field_count,
                max_alias_sequence_length: #max_alias_sequence_length,
                production_id_map: PRODUCTION_ID_MAP.as_ptr(),
                parse_table: PARSE_TABLE.as_ptr(),
                small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
                small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
                parse_actions: PARSE_ACTIONS.as_ptr(),
                symbol_names: SYMBOL_NAME_PTRS.as_ptr() as *const *const u8,
                field_names: FIELD_NAME_PTRS.as_ptr() as *const *const u8,
                field_map_slices: FIELD_MAP_SLICES.as_ptr(),
                field_map_entries: FIELD_MAP_ENTRIES.as_ptr(),
                symbol_metadata: SYMBOL_METADATA.as_ptr(),
                public_symbol_map: PUBLIC_SYMBOL_MAP.as_ptr(),
                alias_map: #alias_map_ptr,
                alias_sequences: #alias_sequences_ptr,
                lex_modes: LEX_MODES.as_ptr(),
                lex_fn: Some(lexer_fn),
                keyword_lex_fn: None,
                keyword_capture_token: #keyword_capture_token,
                external_scanner: #external_scanner_struct,
                primary_state_ids: PRIMARY_STATE_IDS.as_ptr(),
                production_lhs_index: PRODUCTION_LHS_INDEX.as_ptr(),
                production_count: #production_count,
                eof_symbol: 0, // EOF is always column 0 in Tree-sitter convention
                rules: TS_RULES.as_ptr(),
                rule_count: TS_RULES.len() as u16,
            };

            /// Return a pointer to this module's static Adze language.
            #export
            pub extern "C" fn #language_fn_ident() -> *const TSLanguage {
                &LANGUAGE as *const TSLanguage
            }
        })
    }

    /// Infallible compatibility wrapper around [`Self::try_generate`].
    ///
    /// # Panics
    /// Panics with the checked generation error (for example an RHS length
    /// above [`MAX_ABI_RHS_LENGTH`]) instead of silently emitting truncated
    /// ABI child counts. Fallible callers should use `try_generate`.
    pub fn generate(&self) -> TokenStream {
        self.try_generate().expect("ABI language generation failed")
    }
}

pub(super) struct LanguageCounts {
    pub(super) symbol_count: u32,
    pub(super) token_count: u32,
    pub(super) external_token_count: u32,
    pub(super) state_count: u32,
    pub(super) production_id_count: u32,
    pub(super) field_count: u32,
}

#[cfg(test)]
#[allow(deprecated)] // `LanguageBuilder::generate_language`
mod tests {
    use super::*;
    use adze_glr_core::{Action, LexMode};
    use adze_ir::*;

    fn token_stream_u16(token: &TokenStream) -> u16 {
        token.to_string().trim_end_matches("u16").parse().unwrap()
    }

    fn assert_invalid<T>(result: crate::Result<T>, expected: &str) -> String {
        match result {
            Err(crate::TableGenError::InvalidTable(message)) => {
                assert!(message.contains(expected), "{message}");
                message
            }
            Err(error) => panic!("expected InvalidTable containing {expected}, got {error}"),
            Ok(_) => panic!("expected InvalidTable containing {expected}, got success"),
        }
    }

    fn alternative_rows() -> (Grammar, ParseTable) {
        let grammar = adze_ir::builder::GrammarBuilder::new("ordered_alternatives")
            .token("a", "a")
            .token("b", "b")
            .rule("root", vec!["a"])
            .rule("root", vec!["b"])
            .start("root")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        assert_eq!(table.rules.len(), 2);
        AbiLanguageBuilder::new(&grammar, &table)
            .try_generate_for_module()
            .unwrap();
        (grammar, table)
    }

    #[test]
    fn small_binding_refuses_swapped_compressed_alternatives() {
        let (grammar, table) = alternative_rows();
        let mut compressed = crate::compress::TableCompressor::new()
            .compress(
                &table,
                &crate::collect_token_indices(&grammar, &table),
                crate::eof_accepts_or_reduces(&table),
            )
            .unwrap();
        let actions = &mut compressed.action_table.data;
        let target = actions
            .iter_mut()
            .find(|entry| matches!(entry.action, Action::Reduce(RuleId(0))))
            .unwrap();
        // The two reductions have the same LHS and width, and both
        // rule IDs are in range. They select different alternatives.
        target.action = Action::Reduce(RuleId(1));
        let builder = AbiLanguageBuilder::new(&grammar, &table).with_compressed_tables(&compressed);
        assert_invalid(builder.try_generate_for_module(), "compressed actions");
        assert_invalid(builder.try_generate(), "compressed actions");
    }

    #[test]
    fn executable_rows_cannot_lose_terminal_cells() {
        let (grammar, table) = alternative_rows();
        let empty = table.symbol_to_index[&table.eof_symbol];
        let mut missing = table.clone();
        missing.action_table[0].clear();
        let mut extended = table.clone();
        extended.action_table[0].push(vec![Action::Accept]);
        let mut zero = table;
        zero.action_table[0][empty] = vec![Action::Shift(StateId(0))];
        for (case, broken) in [
            ("short", missing),
            ("wide", extended),
            ("unbound zero", zero),
        ] {
            let builder = AbiLanguageBuilder::new(&grammar, &broken);
            for result in [builder.try_generate_for_module(), builder.try_generate()] {
                let Err(crate::TableGenError::InvalidTable(message)) = result else {
                    panic!("accepted {case} state 0");
                };
                assert!(message.contains("state 0"), "{case}: {message}");
            }
        }
    }

    #[test]
    fn binding_refuses_stale_external_order_and_short_mask_storage() {
        let (mut grammar, _) = native_external_table();
        grammar.externals.push(ExternalToken {
            name: "DEDENT".into(),
            symbol_id: SymbolId(100),
        });
        let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        assert_eq!(table.external_scanner_states[0], [false, false]);
        let mut surplus = table.clone();
        surplus.external_scanner_states[0] = vec![true, false];
        AbiLanguageBuilder::new(&grammar, &table)
            .try_generate_for_module()
            .unwrap();
        let mut reordered = grammar.clone();
        reordered.externals.reverse();
        let mut missing = table.clone();
        missing.external_scanner_states.pop();
        let mut short = table.clone();
        short.external_scanner_states[0].pop();
        let mut long = table.clone();
        long.external_scanner_states[0].push(true);
        for (g, t) in [
            (&grammar, &missing),
            (&grammar, &short),
            (&grammar, &long),
            (&grammar, &surplus),
            (&reordered, &table),
        ] {
            let builder = AbiLanguageBuilder::new(g, t);
            assert_invalid(builder.try_generate_for_module(), "external");
            assert_invalid(builder.try_generate(), "external");
        }
    }

    #[test]
    fn binding_refuses_a_permuted_eof_even_with_matching_column_maps() {
        let (grammar, mut table) = alternative_rows();
        let eof = table.eof_symbol;
        let token = *grammar.tokens.keys().next().unwrap();
        let column = table.symbol_to_index[&token];
        assert_ne!(eof.0, 0);
        assert_eq!(table.symbol_to_index[&eof], 0);
        table.symbol_to_index.insert(eof, column);
        table.symbol_to_index.insert(token, 0);
        table.index_to_symbol.swap(0, column);
        for row in &mut table.action_table {
            row.swap(0, column);
        }
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        assert_invalid(builder.try_generate_for_module(), "EOF column");
        assert_invalid(builder.try_generate(), "EOF column");
    }

    #[test]
    fn binding_refuses_to_treat_each_part_of_a_comment_as_a_complete_extra() {
        let grammar = adze_ir::builder::GrammarBuilder::new("compound_extra")
            .token("a", "a")
            .token("slash", "/")
            .token("star", "*")
            .rule("root", vec!["a"])
            .rule("comment", vec!["slash", "star"])
            .extra("comment")
            .start("root")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        assert_invalid(builder.try_generate_for_module(), "single-token extra");
        assert_invalid(builder.try_generate(), "single-token extra");
    }

    #[test]
    fn binding_refuses_to_clear_an_external_extras_metadata() {
        for reserved in [false, true] {
            let mut grammar = adze_ir::builder::GrammarBuilder::new("external_extra")
                .token("a", "a")
                .external("trivia")
                .extra("trivia")
                .rule("root", vec!["a"])
                .start("root")
                .build();
            if reserved {
                grammar
                    .rules
                    .entry(grammar.externals[0].symbol_id)
                    .or_default();
            }
            let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
            let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
            let external = grammar.externals[0].symbol_id;
            assert_eq!(grammar.extras, [external]);
            let col = table.symbol_to_index[&external];
            assert_eq!(table.action_table[0][col], [Action::Shift(StateId(0))]);
            let metadata = AbiLanguageBuilder::new(&grammar, &table)
                .generate_symbol_metadata()
                .unwrap();
            assert_ne!(
                metadata[col] & 4,
                0,
                "dropped external extra at column {col}"
            );
        }
    }

    #[test]
    fn external_extra_retains_its_metadata_in_static_and_serialized_languages() {
        for wrapped in [false, true] {
            let builder = adze_ir::builder::GrammarBuilder::new("static_extra")
                .token("a", "a")
                .external("trivia")
                .rule("root", vec!["a"])
                .start("root");
            let grammar = if wrapped {
                builder.rule("comment", vec!["trivia"]).extra("comment")
            } else {
                builder.extra("trivia")
            }
            .try_build()
            .unwrap();
            let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
            let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
            let external = grammar.externals[0].symbol_id;
            let col = table.symbol_to_index[&external];
            let static_flags = crate::language_gen::LanguageGenerator::new(&grammar, &table)
                .generate_symbol_metadata_public();
            let json = crate::serializer::serialize_language(&grammar, &table, None).unwrap();
            let language: crate::serializer::SerializableLanguage =
                serde_json::from_str(&json).unwrap();
            let pos = language
                .symbol_names
                .iter()
                .position(|n| n == "trivia")
                .unwrap();
            assert_eq!(
                (static_flags[col] & 7, language.symbol_metadata[pos] & 7),
                (7, 7)
            );
        }
    }

    #[test]
    fn binding_refuses_shadow_goto_entries_even_when_no_leaf_is_emitted() {
        let (grammar, table) = alternative_rows();
        let start = table.start_symbol;
        let col = table.symbol_to_index[&start] as u16;
        assert_ne!(table.goto(StateId(0), start).unwrap().0, 0);
        let mut compressed = crate::compress::TableCompressor::new()
            .compress(
                &table,
                &crate::collect_token_indices(&grammar, &table),
                crate::eof_accepts_or_reduces(&table),
            )
            .unwrap();
        let rows = &mut compressed.action_table;
        let at = usize::from(rows.row_offsets[1]);
        rows.data.insert(
            at,
            crate::compress::CompressedActionEntry::new(col, Action::Error),
        );
        for offset in rows.row_offsets.iter_mut().skip(1) {
            *offset += 1;
        }
        let builder = AbiLanguageBuilder::new(&grammar, &table).with_compressed_tables(&compressed);
        assert_invalid(builder.try_generate_for_module(), "GOTO column");
        assert_invalid(builder.try_generate(), "GOTO column");
    }

    #[test]
    fn binding_refuses_orphaned_or_duplicated_columns_and_incomplete_gotos() {
        let (grammar, table) = alternative_rows();
        let mut tokens = grammar.tokens.keys().copied();
        let first = tokens.next().unwrap();
        let second = tokens.next().unwrap();
        let mut missing = table.clone();
        missing.symbol_to_index.remove(&first);
        let mut duplicate = table.clone();
        duplicate
            .symbol_to_index
            .insert(first, table.symbol_to_index[&second]);
        let mut reversed = table.clone();
        reversed.index_to_symbol.swap(
            table.symbol_to_index[&first],
            table.symbol_to_index[&second],
        );
        let mut short = table.clone();
        short.goto_table[0].clear();
        let mut direct = table.clone().remap_goto_to_direct_symbol_id();
        direct.goto_table[0].clear();
        let mut absent = table;
        absent.goto_table.pop();
        for (case, broken) in [
            ("missing", missing),
            ("duplicate", duplicate),
            ("reverse", reversed),
            ("GOTO", short),
            ("direct", direct),
            ("absent", absent),
        ] {
            let builder = AbiLanguageBuilder::new(&grammar, &broken);
            for result in [builder.try_generate_for_module(), builder.try_generate()] {
                assert!(
                    matches!(result, Err(crate::TableGenError::InvalidTable(_))),
                    "accepted {case}"
                );
            }
        }
    }

    #[test]
    fn small_binding_refuses_a_missing_action_row() {
        let (grammar, mut table) = alternative_rows();
        table.action_table.pop();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        assert_invalid(builder.try_generate_for_module(), "action row");
        assert_invalid(builder.try_generate(), "action row");
    }

    #[test]
    fn small_binding_refuses_shadowed_or_unavailable_actions() {
        let (grammar, table) = alternative_rows();
        let column = table.symbol_to_index[&table.eof_symbol];
        for action in [
            Action::Shift(StateId(0)),
            Action::Shift(StateId(table.state_count as u16)),
            Action::Shift(StateId(0x8000)),
            Action::Reduce(RuleId(table.rules.len() as u16)),
            Action::Reduce(RuleId(0x7ffc)),
            Action::Reduce(RuleId(u16::MAX)),
        ] {
            let mut bad = table.clone();
            bad.action_table[0][column] = vec![Action::Accept, action.clone()];
            let builder = AbiLanguageBuilder::new(&grammar, &bad);
            for generated in [builder.try_generate_for_module(), builder.try_generate()] {
                let detail = assert_invalid(generated, "state 0");
                assert!(detail.contains(&format!("column {column}")), "{detail}");
            }
        }
    }

    #[test]
    fn small_binding_refuses_compressed_out_of_domain_entries() {
        let (grammar, table) = alternative_rows();
        let mut compressed = crate::compress::TableCompressor::new()
            .compress(
                &table,
                &crate::collect_token_indices(&grammar, &table),
                crate::eof_accepts_or_reduces(&table),
            )
            .unwrap();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        builder
            .with_compressed_tables(&compressed)
            .try_generate_for_module()
            .unwrap();
        for action in [
            Action::Shift(StateId(0x8000)),
            Action::Shift(StateId(0)),
            Action::Shift(StateId(table.state_count as u16)),
            Action::Reduce(RuleId(table.rules.len() as u16)),
            Action::Reduce(RuleId(0x7ffe)),
            Action::Reduce(RuleId(u16::MAX)),
        ] {
            compressed.action_table.data[0].action = action;
            let bad = AbiLanguageBuilder::new(&grammar, &table).with_compressed_tables(&compressed);
            assert_invalid(bad.try_generate_for_module(), "column");
        }
    }

    #[test]
    fn metadata_only_grammar_may_omit_reductions_until_an_action_is_supplied() {
        let (grammar, mut table) = alternative_rows();
        table.rules.clear();
        for cell in table.action_table.iter_mut().flatten() {
            cell.clear();
        }
        AbiLanguageBuilder::new(&grammar, &table)
            .try_generate()
            .unwrap();
        table.action_table[0][1].push(Action::Shift(StateId(1)));
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        assert_invalid(builder.try_generate_for_module(), "rule count");
        assert_invalid(builder.try_generate(), "rule count");
    }

    #[test]
    fn small_binding_refuses_a_missing_reduction_array_in_an_automaton() {
        let (grammar, mut table) = alternative_rows();
        table.rules.clear();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        assert_invalid(builder.try_generate_for_module(), "rule count");
        assert_invalid(builder.try_generate(), "rule count");
    }

    #[test]
    fn rule_binding_rejects_reordered_same_shape_alternatives() {
        let (mut grammar, table) = alternative_rows();
        let start = grammar.start_symbol().unwrap();
        grammar.rules.get_mut(&start).unwrap().swap(0, 1);
        grammar.refresh_production_ids().unwrap();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        assert_invalid(builder.try_generate_for_module(), "rule 0");
        assert_invalid(builder.try_generate(), "rule 0");
    }

    #[test]
    fn rule_binding_rejects_stale_or_incomplete_reduction_rows() {
        let (grammar, mut table) = alternative_rows();
        table.rules[1].rhs_len = 0;
        assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "rule 1",
        );
        table.rules.pop();
        assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "rule count",
        );
    }

    #[test]
    fn rule_binding_rejects_stale_metadata_maps_on_either_side() {
        let (grammar, mut table) = alternative_rows();
        let mut stale = grammar.clone();
        stale.production_ids.insert(RuleId(0), ProductionId(51));
        assert_invalid(
            AbiLanguageBuilder::new(&stale, &table).try_generate_for_module(),
            "production",
        );
        table
            .grammar
            .production_ids
            .insert(RuleId(1), ProductionId(51));
        assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "production",
        );
    }

    #[test]
    fn abi_bounds_non_alias_columns_are_checked_in_both_builders() {
        for nonterminal in [false, true] {
            let grammar = Grammar::new("column_bounds".into());
            let mut table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
            let columns = if nonterminal {
                &mut table.nonterminal_to_index
            } else {
                &mut table.symbol_to_index
            };
            columns.insert(SymbolId(9), 65_536);
            let generated = assert_invalid(
                AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
                "65536",
            );
            let direct = assert_invalid(
                crate::LanguageBuilder::new(grammar, table).generate_language(),
                "65536",
            );
            assert_eq!(generated, direct);
            assert!(generated.contains("column_bounds") && generated.contains("symbol 9"));
        }
    }

    fn native_external_table() -> (Grammar, ParseTable) {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("external_columns")
            .token("t", "t")
            .rule("root", vec!["t"])
            .start("root")
            .build();
        grammar.externals.push(ExternalToken {
            name: "INDENT".into(),
            symbol_id: SymbolId(200),
        });
        grammar.validate().unwrap();
        let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        assert_eq!(
            (
                table.symbol_count,
                table.token_count,
                table.external_token_count
            ),
            (4, 2, 1)
        );
        (grammar, table)
    }

    #[test]
    fn abi_bounds_refuse_representable_columns_past_actual_table() {
        let (grammar, mut table) = native_external_table();
        let token = *grammar.tokens.keys().next().unwrap();
        for column in [table.symbol_count, usize::from(u16::MAX)] {
            table.symbol_to_index.insert(token, column);
            let expected = format!("column {column}");
            let generated = assert_invalid(
                AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
                &expected,
            );
            let direct = assert_invalid(
                crate::LanguageBuilder::new(grammar.clone(), table.clone()).generate_language(),
                &expected,
            );
            assert_eq!(generated, direct);
            assert!(generated.contains("4 columns"), "{generated}");
        }
    }

    #[test]
    fn abi_bounds_refuse_nonempty_goto_without_a_mapped_column() {
        let (grammar, mut table) = native_external_table();
        let root = table.start_symbol;
        let column = table.symbol_to_index[&root];
        let initial = table.initial_state;
        let target = table.goto(initial, root).unwrap();
        assert_ne!(target.0, 0);
        let compressed = crate::compress::TableCompressor::new()
            .compress(
                &table,
                &crate::collect_token_indices(&grammar, &table),
                crate::eof_accepts_or_reduces(&table),
            )
            .unwrap();
        let mut direct = table.clone().remap_goto_to_direct_symbol_id();
        direct.nonterminal_to_index.remove(&root);
        assert_eq!(direct.goto(initial, root), Some(target));
        AbiLanguageBuilder::new(&grammar, &direct)
            .try_generate_for_module()
            .unwrap();

        assert_eq!(table.nonterminal_to_index.remove(&root), Some(column));
        assert_eq!(table.goto(initial, root), None);
        let expected = format!("symbol {} has no GOTO mapping", root.0);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let error = assert_invalid(builder.try_generate_for_module(), &expected);
        assert_eq!(
            error,
            assert_invalid(
                builder
                    .with_compressed_tables(&compressed)
                    .try_generate_for_module(),
                &expected,
            )
        );
        assert_eq!(
            error,
            assert_invalid(
                crate::LanguageBuilder::new(grammar.clone(), table.clone()).generate_language(),
                &expected,
            )
        );
        for empty in [0, u16::MAX] {
            for row in &mut table.goto_table {
                row[column] = StateId(empty);
            }
            crate::abi_limits::check_native_indices(&grammar, &table).unwrap();
        }
    }

    #[test]
    fn abi_bounds_refuse_external_token_as_rule_lhs() {
        let (grammar, mut table) = native_external_table();
        let root = table.start_symbol;
        let external = table.symbol_to_index[&SymbolId(200)];
        assert_eq!(external, 2);
        let original = table.symbol_to_index[&root];
        assert_eq!(original, 3);
        AbiLanguageBuilder::new(&grammar, &table)
            .try_generate_for_module()
            .unwrap();
        crate::LanguageBuilder::new(grammar.clone(), table.clone())
            .generate_language()
            .unwrap();
        table.nonterminal_to_index.insert(root, external);
        for primary in [original, external] {
            table.symbol_to_index.insert(root, primary);
            let generated = assert_invalid(
                AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
                "column 2",
            );
            assert!(
                generated.contains(&format!("symbol {}", root.0)),
                "{generated}"
            );
        }
    }

    #[test]
    fn abi_bounds_refuse_incomplete_or_invalid_compressed_rows() {
        let (grammar, table) = native_external_table();
        let compressed = || {
            crate::compress::TableCompressor::new()
                .compress(
                    &table,
                    &crate::collect_token_indices(&grammar, &table),
                    crate::eof_accepts_or_reduces(&table),
                )
                .unwrap()
        };
        let generate = |tables: &crate::compress::CompressedTables| {
            AbiLanguageBuilder::new(&grammar, &table)
                .with_compressed_tables(tables)
                .try_generate_for_module()
        };
        generate(&compressed()).unwrap();
        for bounds in [vec![], vec![1, 0], vec![0, u16::MAX]] {
            let mut invalid = compressed();
            invalid.action_table.row_offsets = bounds;
            assert_invalid(generate(&invalid), "compressed action offsets");
        }
        let mut invalid = compressed();
        invalid.action_table.row_offsets[1] = u16::MAX;
        assert_invalid(
            generate(&invalid),
            "state 0 has invalid compressed action offsets",
        );
        // A monotone set of in-range offsets must still cover every entry.
        for first in [true, false] {
            let mut invalid = compressed();
            let bounds = &mut invalid.action_table.row_offsets;
            if first {
                bounds[0] = bounds[1];
            } else {
                *bounds.last_mut().unwrap() -= 1;
            }
            assert_invalid(generate(&invalid), "compressed action offsets");
        }
        let mut invalid = compressed();
        invalid.action_table.data[0].symbol = table.symbol_count.try_into().unwrap();
        assert_invalid(generate(&invalid), "action column 4 outside");
    }

    #[test]
    fn abi_bounds_native_columns_are_independent_of_direct_goto_layout() {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("goto_layout")
            .token("t", "t")
            .rule("root", vec!["item"])
            .rule("item", vec!["t"])
            .start("root")
            .build();
        grammar.externals.push(ExternalToken {
            name: "INDENT".into(),
            symbol_id: SymbolId(200),
        });
        grammar.validate().unwrap();
        let sets = adze_glr_core::FirstFollowSets::compute(&grammar).unwrap();
        let normal = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        let direct = normal.clone().remap_goto_to_direct_symbol_id();
        assert_ne!(
            normal.symbol_to_index[&normal.start_symbol],
            usize::from(normal.start_symbol.0)
        );
        let tables = |table: &ParseTable, compress: bool| {
            let compressed = crate::compress::TableCompressor::new()
                .compress(
                    table,
                    &crate::collect_token_indices(&grammar, table),
                    crate::eof_accepts_or_reduces(table),
                )
                .unwrap();
            let builder = AbiLanguageBuilder::new(&grammar, table);
            let builder = if compress {
                builder.with_compressed_tables(&compressed)
            } else {
                builder
            };
            let (data, index) = builder.generate_parse_tables().unwrap();
            let rows = builder.generate_ts_rules().unwrap();
            let lhs = builder.generate_production_lhs_index().unwrap();
            let variant = builder.generate_variant_symbol_map().unwrap();
            (
                data,
                quote! { #(#index)* #(#rows)* #(#lhs)* #variant }.to_string(),
            )
        };
        for compress in [false, true] {
            let mapped = tables(&normal, compress);
            let remapped = tables(&direct, compress);
            assert_eq!(remapped, mapped, "compressed = {compress}");
            for (&symbol, &column) in &normal.nonterminal_to_index {
                let target = normal.goto(normal.initial_state, symbol).unwrap();
                assert!(
                    mapped
                        .0
                        .chunks_exact(2)
                        .any(|pair| pair == [column as u16, target.0])
                );
            }
            assert!(
                !mapped.0.chunks_exact(2).any(|pair| pair[0] == 2),
                "external token has no transitions"
            );
        }
    }

    fn field_layout(start: SymbolId, widths: impl IntoIterator<Item = usize>) -> Grammar {
        let mut grammar = Grammar::new("field_bounds".into());
        grammar.fields.insert(FieldId(0), "value".into());
        for (id, width) in (0..=u16::MAX).zip(widths) {
            grammar.add_rule(Rule {
                lhs: start,
                rhs: vec![Symbol::Terminal(SymbolId(1)); width],
                precedence: None,
                associativity: None,
                fields: (0..width).map(|pos| (FieldId(0), pos)).collect(),
                production_id: ProductionId(id),
            });
        }
        grammar
    }

    #[test]
    fn abi_bounds_accept_last_field_row_at_65535_with_a_trailing_empty_slot() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let grammar = field_layout(table.start_symbol, [255; 258].into_iter().chain([0]));
        let (slices, entries) = AbiLanguageBuilder::new(&grammar, &table)
            .generate_field_maps()
            .unwrap();
        let end = &slices[257 * 2..];
        assert_eq!(
            end.iter().map(token_stream_u16).collect::<Vec<_>>(),
            [65535, 255, 0, 0]
        );
        assert_eq!(entries.len(), (65535 + 255) * 2);
        assert_eq!(token_stream_u16(entries.last().unwrap()), 254);
    }

    #[test]
    fn abi_bounds_match_at_the_reader_count_boundary() {
        for domain in ["symbol", "state", "token", "external token"] {
            let grammar = Grammar::new("reader_bounds".into());
            let mut table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
            let set_count = |table: &mut adze_glr_core::ParseTable, count| match domain {
                "symbol" => table.symbol_count = count,
                "state" => table.state_count = count,
                "token" => table.token_count = count,
                _ => table.external_token_count = count,
            };
            set_count(&mut table, 65_535);
            crate::abi_limits::check_native_indices(&grammar, &table).unwrap();
            set_count(&mut table, 65_536);
            let expected = format!("{domain} count 65536");
            let generated = assert_invalid(
                AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
                &expected,
            );
            let direct = assert_invalid(
                crate::LanguageBuilder::new(grammar, table).generate_language(),
                &expected,
            );
            assert_eq!(generated, direct);
        }
    }

    #[test]
    fn abi_bounds_reject_unknown_fields_instead_of_naming_an_unrelated_field() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let mut grammar = field_layout(table.start_symbol, [1]);
        grammar.fields.clear();
        grammar.fields.insert(FieldId(9), "unrelated".into());
        let error = assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "undeclared field 0",
        );
        assert!(error.contains("production 0"));
    }

    #[test]
    fn abi_bounds_reject_a_field_past_the_end_of_the_production() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let mut grammar = field_layout(table.start_symbol, [1]);
        grammar.rules[&table.start_symbol][0].fields[0].1 = 1;
        let error = assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "field 0 at child position 1",
        );
        assert!(error.contains("production 0"));
    }

    #[test]
    fn abi_bounds_reject_a_wrapped_field_map_row_start() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        // 257 full rows of 255 entries end at 65,535. One more entry makes
        // the next nonempty row point back at production zero if narrowed.
        let grammar = field_layout(table.start_symbol, [255; 257].into_iter().chain([1, 1]));
        let error = assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "field-map offset 65536",
        );
        assert!(error.contains("field_bounds") && error.contains("production 258"));
    }

    #[test]
    fn abi_bounds_reject_a_wrapped_field_map_entry_count() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let mut grammar = field_layout(table.start_symbol, [1]);
        grammar.rules[&table.start_symbol][0].fields = vec![(FieldId(0), 0); 65_536];
        let error = assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "field-map length 65536",
        );
        assert!(error.contains("production 0"));
    }

    #[test]
    fn abi_bounds_reject_a_wrapped_field_child_position() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let mut grammar = field_layout(table.start_symbol, [1]);
        grammar.rules[&table.start_symbol][0].fields[0].1 = 256;
        let error = assert_invalid(
            AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module(),
            "field 0 at child position 256",
        );
        assert!(error.contains("production 0"));
    }

    /// One grammar, both authorities: an out-of-range alias-map offset must
    /// produce the same refusal text no matter which builder encodes it.
    #[test]
    fn test_alias_map_offset_refusal_matches_between_authorities() {
        let abi_error = {
            let grammar = crate::test_helpers::test::wide_alias_grammar();
            let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
            AbiLanguageBuilder::new(&grammar, &table)
                .generate_alias_tables()
                .expect_err("oversized alias row must be refused")
                .to_string()
        };
        let legacy_error = {
            let grammar = crate::test_helpers::test::wide_alias_grammar();
            let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
            match crate::LanguageBuilder::new(grammar, table).generate_language() {
                Ok(_) => panic!("oversized alias row must be refused"),
                Err(err) => err.to_string(),
            }
        };

        assert_eq!(abi_error, legacy_error);
        assert_eq!(abi_error, crate::test_helpers::test::WIDE_ALIAS_MAP_REFUSAL);
    }

    #[test]
    fn test_deterministic_symbol_ordering() {
        let mut grammar = Grammar::new("test".to_string());

        // Add tokens in non-sorted order
        grammar.tokens.insert(
            SymbolId(5),
            Token {
                name: "token5".to_string(),
                pattern: TokenPattern::String("5".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "token1".to_string(),
                pattern: TokenPattern::String("1".to_string()),
                fragile: false,
            },
        );

        let mut symbol_to_index = std::collections::BTreeMap::new();
        symbol_to_index.insert(SymbolId(0), 0); // EOF
        symbol_to_index.insert(SymbolId(1), 1); // token1
        symbol_to_index.insert(SymbolId(5), 2); // token5

        // Create a minimal parse table for testing
        let mut parse_table = crate::empty_table!(states: 1, terms: 2, nonterms: 0);

        // Override the symbol mapping for the test
        parse_table.symbol_to_index = symbol_to_index;
        parse_table.symbol_count = 3;

        let builder = AbiLanguageBuilder::new(&grammar, &parse_table);
        let (names, _) = builder.generate_symbol_names();

        // Should have EOF + 2 tokens
        assert_eq!(names.len(), 3);

        // Check that tokens are sorted by ID
        let code = quote! { #(#names)* }.to_string();

        // The token names are encoded as u8 byte arrays
        // "token1" = [116u8, 111u8, 107u8, 101u8, 110u8, 49u8, 0u8]
        // "token5" = [116u8, 111u8, 107u8, 101u8, 110u8, 53u8, 0u8]
        // We check for the distinguishing bytes: 49u8 for '1' and 53u8 for '5'
        assert!(code.contains("49u8")); // '1' in token1
        assert!(code.contains("53u8")); // '5' in token5
        let token1_pos = code.find("49u8").unwrap();
        let token5_pos = code.find("53u8").unwrap();
        assert!(token1_pos < token5_pos);
    }

    #[test]
    fn test_generate_production_id_map_includes_first_slot() {
        let mut grammar = Grammar::new("test".to_string());

        let start = SymbolId(1);
        let t = SymbolId(2);
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );

        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(1),
        });
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(2),
        });

        let parse_table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &parse_table);
        let production_map = builder.generate_production_id_map();

        assert_eq!(production_map.len(), 3);
        assert_eq!(production_map[0].to_string(), "0u16");
        assert_eq!(production_map[1].to_string(), "1u16");
        assert_eq!(production_map[2].to_string(), "2u16");
    }

    /// Shared production metadata must not change the rule→production map shape (#1060).
    ///
    /// The map is indexed by dense RuleId, so three rules whose production
    /// slots are shared/sparse still produce exactly one entry per rule.
    #[test]
    fn test_rule_count_over_native_abi_capacity_rejects_before_emission() {
        let mut grammar = Grammar::new("rule_count_boundary".to_string());
        let lhs = SymbolId(1);
        let rule = Rule {
            lhs,
            rhs: vec![],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        };
        grammar.rules.insert(lhs, vec![rule; u16::MAX as usize + 1]);
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        assert!(matches!(
            AbiLanguageBuilder::new(&grammar, &table).try_generate(),
            Err(crate::TableGenError::InvalidInput(
                "rule count exceeds native ABI capacity"
            ))
        ));
    }

    #[test]
    fn test_production_id_map_is_rule_id_keyed_with_shared_production() {
        let mut grammar = Grammar::new("shared_prod".to_string());
        let s = SymbolId(10);
        let a = SymbolId(11);
        let t_a = SymbolId(1);
        let t_b = SymbolId(2);
        grammar.rule_names.insert(s, "s".to_string());
        grammar.rule_names.insert(a, "a".to_string());
        for (id, name) in [(t_a, "a"), (t_b, "b")] {
            grammar.tokens.insert(
                id,
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::String(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.add_rule(Rule {
            lhs: s,
            rhs: vec![Symbol::NonTerminal(a)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(5),
        });
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(t_a)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(t_b)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let mut table = crate::empty_table!(states: 1, terms: 2, nonterms: 2);
        // Codegen pairs a grammar with the table built from it, so every rule
        // LHS owns a symbol column (`glr-core::build_symbol_index`). Model
        // that pair instead of relying on the removed raw-SymbolId fallback.
        table.symbol_to_index.insert(s, 4);
        table.symbol_to_index.insert(a, 5);
        table.nonterminal_to_index.insert(s, 4);
        table.nonterminal_to_index.insert(a, 5);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let map = builder.generate_production_id_map();
        let values: Vec<u16> = map.iter().map(token_stream_u16).collect();
        assert_eq!(
            builder.generate_ts_rules().unwrap().len(),
            3,
            "syntax metadata and rule map must advertise the same RuleId count"
        );

        assert_eq!(
            values,
            vec![5, 0, 0],
            "one entry per RuleId in rule order, not one per production slot"
        );
    }

    /// Sparse production slots must not pad the rule→production map (#1060).
    #[test]
    fn test_production_id_map_is_rule_id_keyed_with_sparse_production() {
        let mut grammar = Grammar::new("sparse_prod".to_string());
        let s = SymbolId(10);
        let t = SymbolId(1);
        grammar.rule_names.insert(s, "s".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: s,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: s,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(2),
        });

        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let map = builder.generate_production_id_map();
        let values: Vec<u16> = map.iter().map(token_stream_u16).collect();

        assert_eq!(
            values,
            vec![0, 2],
            "map length follows rule count, not max production slot + 1"
        );
    }

    #[test]
    fn test_generate_lex_modes_uses_parse_table_modes() {
        let grammar = Grammar::new("lex_modes".to_string());
        let mut parse_table = crate::empty_table!(states: 3, terms: 1, nonterms: 1, externals: 1);
        parse_table.lex_modes = vec![
            LexMode {
                lex_state: 4,
                external_lex_state: 0,
            },
            LexMode {
                lex_state: 7,
                external_lex_state: 2,
            },
            LexMode {
                lex_state: 4,
                external_lex_state: 9,
            },
        ];

        let builder = AbiLanguageBuilder::new(&grammar, &parse_table);
        let modes = builder.generate_lex_modes();

        assert_eq!(modes, parse_table.lex_modes);
    }

    // --- ABI compatibility tests (correctness-tablegen-compat) ---

    /// Single-production grammar yields a map of length 1.
    #[test]
    fn test_production_id_map_single_production() {
        let mut grammar = Grammar::new("single".to_string());
        let start = SymbolId(1);
        let t = SymbolId(2);
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let map = builder.generate_production_id_map();

        assert_eq!(map.len(), 1, "single production → map length 1");
        assert_eq!(map[0].to_string(), "0u16");
    }

    /// EOF symbol metadata must be visible=true, named=false (Tree-sitter convention).
    #[test]
    fn test_eof_metadata_visible_unnamed() {
        let mut grammar = Grammar::new("eof_meta".to_string());
        let start = SymbolId(1);
        let t = SymbolId(2);
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "tok".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let metadata = builder.generate_symbol_metadata().unwrap();

        assert_eq!(
            metadata.len(),
            table.symbol_count,
            "metadata length must equal symbol_count"
        );

        // EOF metadata: visible=true(0x01), named=false → 0x01
        let eof_idx = table.symbol_to_index[&table.eof_symbol];
        assert_eq!(
            metadata[eof_idx], 1,
            "EOF metadata must be 0x01 (visible, not named)"
        );
    }

    /// Metadata length matches parse table symbol_count exactly.
    #[test]
    fn test_symbol_metadata_length_matches_symbol_count() {
        let mut grammar = Grammar::new("meta_len".to_string());
        let start = SymbolId(1);
        let t1 = SymbolId(2);
        let t2 = SymbolId(3);
        grammar.rule_names.insert(start, "start".to_string());
        for (id, name) in [(t1, "a"), (t2, "b")] {
            grammar.tokens.insert(
                id,
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::String(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t1), Symbol::Terminal(t2)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let table = crate::empty_table!(states: 2, terms: 2, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let metadata = builder.generate_symbol_metadata().unwrap();

        assert_eq!(metadata.len(), table.symbol_count);
    }

    /// calculate_counts must reflect parse table dimensions.
    #[test]
    fn test_calculate_counts_matches_table_dimensions() {
        let mut grammar = Grammar::new("counts".to_string());
        let start = SymbolId(1);
        let t = SymbolId(2);
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.fields.insert(FieldId(0), "val".to_string());

        let table = crate::empty_table!(states: 5, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let counts = builder.calculate_counts();

        assert_eq!(counts.symbol_count as usize, table.symbol_count);
        assert_eq!(counts.state_count as usize, table.state_count);
        assert_eq!(counts.token_count as usize, table.token_count);
        assert_eq!(counts.field_count, 1);
        assert_eq!(
            counts.external_token_count as usize,
            table.external_token_count
        );
    }

    /// generate() produces code with the correct ABI version.
    #[test]
    fn test_generate_contains_abi_version_15() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        // Use the table's start_symbol as the rule LHS to match non-terminal region.
        let start = table.start_symbol;
        let t = SymbolId(1); // terminal column

        let mut grammar = Grammar::new("ver".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let code = builder.generate().to_string();

        assert!(
            code.contains("TREE_SITTER_LANGUAGE_VERSION"),
            "generated code must reference TREE_SITTER_LANGUAGE_VERSION"
        );
    }

    /// Encode/decode roundtrip for Shift, Reduce, Accept, Error through
    /// the AbiLanguageBuilder's encode_action method.
    #[test]
    fn test_encode_action_roundtrip() {
        let grammar = Grammar::new("enc".to_string());
        let table = crate::empty_table!(states: 1, terms: 0, nonterms: 0);
        let builder = AbiLanguageBuilder::new(&grammar, &table);

        // Shift
        let enc = builder
            .encode_action(&Action::Shift(adze_ir::StateId(42)))
            .unwrap();
        assert_eq!(enc, 42, "Shift(42) → 42");

        // Reduce (1-based in Tree-sitter)
        let enc = builder.encode_action(&Action::Reduce(RuleId(3))).unwrap();
        assert_eq!(enc, 0x8000 | 0x0004, "Reduce(3) -> 0x8004");

        // Accept
        let enc = builder.encode_action(&Action::Accept).unwrap();
        assert_eq!(enc, 0xFFFF, "Accept → 0xFFFF");

        // Error
        let enc = builder.encode_action(&Action::Error).unwrap();
        assert_eq!(enc, 0, "Error → 0");
    }

    #[test]
    fn test_fallback_parse_table_preserves_multi_action_cell() {
        let mut table = crate::empty_table!(states: 2, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1);

        for row in &mut table.goto_table {
            row.fill(StateId(0));
        }
        table.action_table[0][1] = vec![
            Action::Error,
            Action::Shift(StateId(1)),
            Action::Reduce(RuleId(0)),
        ];

        let mut grammar = Grammar::new("fallback_conflict".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (values, offsets) = builder.generate_parse_tables().unwrap();

        assert_eq!(offsets[0], 0, "state 0 starts at the first pair");
        assert_eq!(offsets[1], 4, "state 1 starts after both state 0 pairs");
        assert_eq!(values.len(), 4, "state 0 must emit two direct pairs");
        assert_eq!(values[0], 1, "first entry symbol");
        assert_eq!(
            values[1],
            builder.encode_action(&Action::Shift(StateId(1))).unwrap()
        );
        assert_eq!(values[2], 1, "second entry symbol");
        assert_eq!(
            values[3],
            builder.encode_action(&Action::Reduce(RuleId(0))).unwrap()
        );
    }

    #[test]
    fn test_fallback_parse_table_preserves_fork_action_cell() {
        let mut table = crate::empty_table!(states: 2, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1);

        for row in &mut table.goto_table {
            row.fill(StateId(0));
        }
        table.action_table[0][1] = vec![Action::Fork(vec![
            Action::Shift(StateId(1)),
            Action::Reduce(RuleId(0)),
        ])];

        let mut grammar = Grammar::new("fallback_fork_conflict".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (values, offsets) = builder.generate_parse_tables().unwrap();

        assert_eq!(offsets[0], 0, "state 0 starts at the first pair");
        assert_eq!(offsets[1], 4, "state 1 starts after both state 0 pairs");
        assert_eq!(values.len(), 4, "fork cell must emit two direct pairs");
        assert_eq!(values[0], 1, "first entry symbol");
        assert_eq!(
            values[1],
            builder.encode_action(&Action::Shift(StateId(1))).unwrap()
        );
        assert_eq!(values[2], 1, "second entry symbol");
        assert_eq!(
            values[3],
            builder.encode_action(&Action::Reduce(RuleId(0))).unwrap()
        );
    }

    #[test]
    fn test_fallback_parse_table_emits_goto_once() {
        let mut table = crate::empty_table!(states: 2, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1);

        for row in &mut table.goto_table {
            row.fill(StateId(0));
        }
        table.goto_table[0][start.0 as usize] = StateId(1);

        let mut grammar = Grammar::new("fallback_goto".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (values, offsets) = builder.generate_parse_tables().unwrap();

        assert_eq!(offsets, vec![0, 2, 2]);
        assert_eq!(
            values,
            vec![start.0, 1],
            "state 0 should contain exactly one direct goto pair"
        );
    }

    /// Production LHS index entries must all reference non-terminal columns.
    #[test]
    fn test_production_lhs_index_nonterminal_columns() {
        let table = crate::empty_table!(states: 2, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1); // terminal column

        let mut grammar = Grammar::new("lhs".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let table = crate::empty_table!(states: 2, terms: 1, nonterms: 1);
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let lhs_index = builder
            .generate_production_lhs_index()
            .expect("matched grammar/table pair must index every LHS");

        // Every LHS must be ≥ token_count (non-terminal region)
        for (i, token) in lhs_index.iter().enumerate() {
            let val: u16 = token.to_string().trim_end_matches("u16").parse().unwrap();
            assert!(
                val as usize >= table.token_count,
                "production_lhs_index[{}] = {} must be >= token_count {}",
                i,
                val,
                table.token_count
            );
        }
    }

    #[test]
    fn test_field_map_slices_are_dense_and_include_production_zero() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1);

        let mut grammar = Grammar::new("field_maps".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.fields.insert(FieldId(0), "first".to_string());
        grammar.fields.insert(FieldId(1), "third".to_string());
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(1), 0)],
            production_id: ProductionId(2),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (slices, entries) = builder.generate_field_maps().unwrap();
        let slices: Vec<String> = slices.iter().map(ToString::to_string).collect();

        assert_eq!(
            slices.len(),
            6,
            "field_map_slices must have two words per production ID"
        );
        assert_eq!(slices[0], "0u16", "production 0 start");
        assert_eq!(slices[1], "1u16", "production 0 length");
        assert_eq!(slices[2], "0u16", "production 1 gap start");
        assert_eq!(slices[3], "0u16", "production 1 gap length");
        assert_eq!(
            slices[4], "1u16",
            "production 2 start is entry index, not word offset"
        );
        assert_eq!(slices[5], "1u16", "production 2 length");
        assert_eq!(
            entries.len(),
            4,
            "two field-map entries should emit two u16 words each"
        );
    }

    #[test]
    fn test_field_map_entries_use_abi_field_name_indices() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1);

        let mut grammar = Grammar::new("field_map_name_indices".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar
            .fields
            .insert(FieldId(0), "TestModule_statements_vec_element".to_string());
        grammar.fields.insert(FieldId(1), "value".to_string());
        grammar.fields.insert(FieldId(2), "statements".to_string());
        grammar.fields.insert(FieldId(3), "_whitespace".to_string());
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(1), 0)],
            production_id: ProductionId(0),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (_, entries) = builder.generate_field_maps().unwrap();

        assert_eq!(
            entries.iter().map(token_stream_u16).collect::<Vec<_>>(),
            [3, 0],
            "the ABI field name index for value is 3 and its child index is 0"
        );
    }

    #[test]
    fn test_empty_field_maps_keep_dense_slices_and_non_null_entry_placeholder() {
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        let start = table.start_symbol;
        let t = SymbolId(1);

        let mut grammar = Grammar::new("empty_field_maps".to_string());
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (slices, entries) = builder.generate_field_maps().unwrap();
        let slices: Vec<String> = slices.iter().map(ToString::to_string).collect();
        let entries: Vec<String> = entries.iter().map(ToString::to_string).collect();

        assert_eq!(slices, vec!["0u16", "0u16"]);
        assert_eq!(entries, vec!["0u16"]);
    }

    // --- SRP helper tests: pin the contracts of the code_pieces helpers ---

    fn minimal_builder_fixture() -> (Grammar, ParseTable) {
        let mut grammar = Grammar::new("helper_fixture".to_string());
        let start = SymbolId(1);
        let t = SymbolId(2);
        grammar.rule_names.insert(start, "start".to_string());
        grammar.tokens.insert(
            t,
            Token {
                name: "t".to_string(),
                pattern: TokenPattern::String("t".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: start,
            rhs: vec![Symbol::Terminal(t)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        let table = crate::empty_table!(states: 1, terms: 1, nonterms: 1);
        (grammar, table)
    }

    #[test]
    fn build_external_scanner_pieces_is_null_when_no_externals() {
        let (grammar, table) = minimal_builder_fixture();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (code, struct_lit) = builder.build_external_scanner_pieces();

        assert!(
            code.is_empty(),
            "no externals → scanner code block must be empty"
        );
        let struct_str = struct_lit.to_string();
        assert!(
            struct_str.contains("std :: ptr :: null ()"),
            "expected null pointer literals in struct, got: {struct_str}"
        );
        assert!(!struct_str.contains("EXTERNAL_SCANNER_STATES"));
    }

    #[test]
    fn build_external_scanner_pieces_emits_interface_when_externals_present() {
        let (mut grammar, table) = minimal_builder_fixture();
        // Inject a minimal external token via the public Grammar API.
        let ext_id = SymbolId(100);
        grammar.externals.push(ExternalToken {
            symbol_id: ext_id,
            name: "ext_token".to_string(),
        });

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let (code, struct_lit) = builder.build_external_scanner_pieces();

        assert!(
            !code.is_empty(),
            "externals present → scanner code block must be non-empty"
        );
        assert!(
            struct_lit.to_string().contains("EXTERNAL_SCANNER_STATES"),
            "scanner struct must reference EXTERNAL_SCANNER_STATES when externals exist"
        );
    }

    #[test]
    fn build_alias_table_pieces_falls_back_to_null_when_empty() {
        let (grammar, table) = minimal_builder_fixture();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let pieces = builder.build_alias_table_pieces(&crate::alias_abi::AliasTables::default());

        assert!(pieces.tables.is_empty(), "empty alias case → no tables");
        assert!(
            pieces.map_ptr.to_string().contains("null"),
            "expected null map_ptr, got: {}",
            pieces.map_ptr
        );
        assert!(
            pieces.sequences_ptr.to_string().contains("null"),
            "expected null sequences_ptr, got: {}",
            pieces.sequences_ptr
        );
    }

    #[test]
    fn build_alias_table_pieces_emits_statics_when_aliases_present() {
        let (grammar, table) = minimal_builder_fixture();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let aliases = crate::alias_abi::AliasTables {
            alias_count: 1,
            stride: 1,
            map: vec![0],
            cells: vec![9],
        };
        let pieces = builder.build_alias_table_pieces(&aliases);

        let tables_str = pieces.tables.to_string();
        assert!(
            tables_str.contains("ALIAS_MAP") && tables_str.contains("ALIAS_SEQUENCES"),
            "tables must declare both alias statics, got: {tables_str}"
        );
        assert_eq!(pieces.map_ptr.to_string(), "ALIAS_MAP . as_ptr ()");
        assert_eq!(
            pieces.sequences_ptr.to_string(),
            "ALIAS_SEQUENCES . as_ptr ()"
        );
    }

    #[test]
    fn build_field_names_array_uses_zero_sized_when_no_fields() {
        let (grammar, table) = minimal_builder_fixture();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let counts = builder.calculate_counts();
        let decl = builder.build_field_names_array(&counts, &[]);
        let decl_str = decl.to_string();

        assert!(decl_str.contains("FIELD_NAME_PTRS"));
        assert!(
            decl_str.contains("[SyncPtr ; 0]"),
            "no fields → zero-sized array literal, got: {decl_str}"
        );
        assert!(!decl_str.contains("FIELD_NAME_PTRS_LEN"));
    }

    #[test]
    fn build_field_names_array_uses_const_len_when_fields_present() {
        let (mut grammar, table) = minimal_builder_fixture();
        grammar.fields.insert(FieldId(0), "a".to_string());
        grammar.fields.insert(FieldId(1), "b".to_string());

        let builder = AbiLanguageBuilder::new(&grammar, &table);
        let counts = builder.calculate_counts();
        let ptrs = vec![
            quote! { SyncPtr::new(FIELD_NAME_0.as_ptr()) },
            quote! { SyncPtr::new(FIELD_NAME_1.as_ptr()) },
        ];
        let decl = builder.build_field_names_array(&counts, &ptrs);
        let decl_str = decl.to_string();

        assert!(decl_str.contains("FIELD_NAME_PTRS_LEN"));
        assert!(decl_str.contains("2u32 as usize"));
        assert!(decl_str.contains("FIELD_NAME_0"));
        assert!(decl_str.contains("FIELD_NAME_1"));
    }
}
