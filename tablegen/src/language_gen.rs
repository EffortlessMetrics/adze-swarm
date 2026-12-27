#![cfg_attr(feature = "strict_docs", allow(missing_docs))]
//! Language module generation, delegated to [`AbiLanguageBuilder`].

use crate::AbiLanguageBuilder;
use crate::compress::CompressedTables;
use adze_glr_core::ParseTable;
use adze_ir::Grammar;
use proc_macro2::TokenStream;
use quote::quote;

/// Emit the module that adze's build embeds, re-exported beside `language()`.
///
/// [`AbiLanguageBuilder`] owns every table, so this output cannot drift from
/// the parsers that adze builds. Inputs it refuses become a `compile_error!`
/// because the public callers return a bare `TokenStream`.
pub(crate) fn language_module(
    grammar: &Grammar,
    parse_table: &ParseTable,
    compressed_tables: Option<&CompressedTables>,
) -> TokenStream {
    let mut builder = AbiLanguageBuilder::new(grammar, parse_table);
    if let Some(tables) = compressed_tables {
        builder = builder.with_compressed_tables(tables);
    }
    match builder.try_generate_for_module() {
        Ok(module) => quote! {
            // Callers use only part of the module, so unused items are fine.
            #[allow(dead_code)]
            mod adze_generated_language {
                #module
            }
            #[allow(unused_imports)]
            pub use adze_generated_language::*;

            /// Return a pointer to the static Adze language.
            pub fn language() -> *const adze::pure_parser::TSLanguage {
                &adze_generated_language::LANGUAGE
            }
        },
        Err(error) => refusal(grammar, &error),
    }
}

/// Stop the consumer's build with the reason the language was refused.
pub(crate) fn refusal(grammar: &Grammar, error: &crate::TableGenError) -> TokenStream {
    let message = format!("cannot generate `{}`: {error}", grammar.name);
    quote! { compile_error!(#message); }
}

/// Generates the Rust module for a language.
///
/// This is a convenience wrapper over [`AbiLanguageBuilder`], the generator
/// that adze's own build uses. Use that type directly to handle errors.
pub struct LanguageGenerator<'a> {
    grammar: &'a Grammar,
    parse_table: &'a ParseTable,
}

impl<'a> LanguageGenerator<'a> {
    pub fn new(grammar: &'a Grammar, parse_table: &'a ParseTable) -> Self {
        Self {
            grammar,
            parse_table,
        }
    }

    /// Generate the complete language module.
    ///
    /// Include the output in a module of its own, in a crate that depends on
    /// `adze`. It defines `language()`, `LANGUAGE` and `tree_sitter_<name>()`.
    /// A grammar and table that [`AbiLanguageBuilder::try_generate_for_module`]
    /// refuses produce a `compile_error!` with the reason.
    pub fn generate(&self) -> TokenStream {
        language_module(self.grammar, self.parse_table, None)
    }

    /// The metadata bytes of the generated `SYMBOL_METADATA` (test use only).
    ///
    /// Empty if the grammar declares an extra that is not a single token,
    /// which [`Self::generate`] refuses too.
    pub fn generate_symbol_metadata_public(&self) -> Vec<u8> {
        AbiLanguageBuilder::new(self.grammar, self.parse_table)
            .generate_symbol_metadata()
            .unwrap_or_default()
    }

    /// The generated `production_id_count` (test use only).
    pub fn count_production_ids_public(&self) -> usize {
        AbiLanguageBuilder::new(self.grammar, self.parse_table).calculate_production_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::*;

    #[test]
    fn test_unrelated_table_stops_the_build() {
        let grammar = builder::GrammarBuilder::new("test")
            .token("number", r"\d+")
            .rule("value", vec!["number"])
            .start("value")
            .build();
        // This table does not describe the grammar.
        let parse_table = ParseTable::default();

        let output = LanguageGenerator::new(&grammar, &parse_table)
            .generate()
            .to_string();
        assert!(
            output.starts_with("compile_error ! (\"cannot generate `test`"),
            "{output}"
        );
    }

    #[test]
    fn generators_emit_the_module_that_the_build_embeds() {
        let mut grammar = builder::GrammarBuilder::new("sums")
            .token("number", r"[0-9]+")
            .token("plus", "+")
            .rule("sum", vec!["number"])
            .rule("sum", vec!["sum", "plus", "number"])
            .start("sum")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets)
            .unwrap()
            .normalize_eof_to_zero()
            .with_detected_goto_indexing();
        let plain = AbiLanguageBuilder::new(&grammar, &table)
            .try_generate_for_module()
            .unwrap()
            .to_string();
        let code = LanguageGenerator::new(&grammar, &table)
            .generate()
            .to_string();
        assert!(code.contains(&plain), "{code}");
        assert!(code.contains("pub fn language () -> * const adze :: pure_parser :: TSLanguage"));

        let mut generator = crate::StaticLanguageGenerator::new(grammar.clone(), table.clone());
        assert_eq!(generator.generate_language_code().to_string(), code);

        // The build passes compressed tables, which select the packed layout.
        generator.compress_tables().unwrap();
        let packed = AbiLanguageBuilder::new(&grammar, &table)
            .with_compressed_tables(generator.compressed_tables.as_ref().unwrap())
            .try_generate_for_module()
            .unwrap()
            .to_string();
        assert_ne!(packed, plain);
        assert!(
            generator
                .generate_language_code()
                .to_string()
                .contains(&packed)
        );
    }

    #[test]
    fn test_symbol_metadata_covers_parse_table_columns_with_externals() {
        let mut grammar = Grammar::new("externals".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "ident".to_string(),
                pattern: TokenPattern::Regex("[a-z]+".to_string()),
                fragile: false,
            },
        );
        grammar.externals.push(ExternalToken {
            name: "_external_nl".to_string(),
            symbol_id: SymbolId(3),
        });
        grammar
            .rule_names
            .insert(SymbolId(2), "source_file".to_string());

        let parse_table = adze_glr_core::ParseTable {
            state_count: 1,
            symbol_count: 4, // EOF + token + nonterminal + external
            index_to_symbol: vec![SymbolId(0), SymbolId(1), SymbolId(2), SymbolId(3)],
            token_count: 2,
            external_token_count: 1,
            ..Default::default()
        };

        let generator = LanguageGenerator::new(&grammar, &parse_table);
        assert_eq!(generator.generate_symbol_metadata_public().len(), 4);
    }
}
