//! Parse tables in the shape that Tree-sitter itself generates.
//!
//! [`generate`] turns a `grammar.json` document into the complete content of a
//! `TSLanguage`: states, actions, lexers and names. The tables equal the ones
//! that `tree-sitter generate` writes for the same document, number by number,
//! so a parser that follows Tree-sitter's algorithm builds the same trees from
//! them, also for text with mistakes. [`LanguageTables::to_rust`] writes them as
//! Rust source for the `adze-engine` crate.
//!
//! The modules below, except `layout`, `lexer`, `lookup` and `emit`, are a port
//! of `tree-sitter-generate` 0.27.3 by Max Brunsfeld, Amaan Qureshi and
//! contributors, which has the MIT license. See `LICENSE-TREE-SITTER`.
//!
//! A class such as `\p{L}` has the characters that the Unicode version of the
//! `regex-syntax` crate gives it, as in Tree-sitter's generator. A parser that
//! was generated long ago can differ for characters that are newer than it.
//!
//! # Why not convert Adze's own tables
//!
//! What recovery does with a mistake depends on details that Adze's tables do
//! not hold: which states were merged, the number of each state and symbol, the
//! tokens that one lexer state can read and the actions of the error state. They
//! all follow from the item sets, so only building these the same way gives them.

mod bitvec;
mod build_tables;
mod dedup;
mod emit;
mod grammars;
mod layout;
mod lexer;
mod lookup;
mod nfa;
mod node_types;
mod parse_grammar;
mod prepare_grammar;
mod rules;
mod strpool;
mod tables;

pub use emit::RustOptions;
pub use layout::{
    FieldEntry, LanguageTables, MapSlice, ParseActionEntry, RenamedSymbol, SymbolMetadata,
};
pub use lexer::{LexRange, LexState, LexStep, LexerTables};

use thiserror::Error;

/// A language that [`generate`] built.
#[derive(Debug, Clone)]
pub struct GeneratedTables {
    /// The content of the `TSLanguage`.
    pub tables: LanguageTables,
    /// Remarks about parts of the grammar that have no effect.
    pub warnings: Vec<Diagnostic>,
}

/// Build the tables of the grammar in a `grammar.json` document.
///
/// `version` is the version of the grammar, which programs can ask for.
///
/// # Errors
///
/// Returns an error if the document is not a grammar, if Tree-sitter's rules for
/// grammars forbid something in it, if a conflict is not declared or if the
/// tables are too large for Tree-sitter's number formats.
pub fn generate(
    grammar_json: &str,
    version: Option<(u8, u8, u8)>,
) -> Result<GeneratedTables, GenerateError> {
    let mut warnings = Vec::new();
    let input = parse_grammar::parse_grammar(grammar_json, &mut warnings)
        .map_err(GenerateErrorKind::from)?;
    let name = input.pool.resolve(input.name).to_string();
    let grammar =
        prepare_grammar::prepare_grammar(input, &mut warnings).map_err(GenerateErrorKind::from)?;
    let variable_info = node_types::get_variable_info(
        &grammar.syntax_grammar,
        &grammar.lexical_grammar,
        &grammar.default_aliases,
        &grammar.str_pool,
    )
    .map_err(GenerateErrorKind::from)?;
    let supertypes = node_types::get_supertype_symbol_map(
        &grammar.syntax_grammar,
        &grammar.default_aliases,
        &variable_info,
    )
    .map_err(GenerateErrorKind::from)?;
    let tables = build_tables::build_tables(
        &grammar.syntax_grammar,
        &grammar.lexical_grammar,
        &grammar.default_aliases,
        &variable_info,
        &grammar.inlines,
        &grammar.str_pool,
        &mut warnings,
    )
    .map_err(GenerateErrorKind::from)?;
    let tables = layout::Layout::new(tables, grammar, supertypes)
        .tables(name, version.unwrap_or_default())
        .map_err(GenerateErrorKind::from)?;
    Ok(GeneratedTables { tables, warnings })
}

/// The reason why [`generate`] could not build a grammar.
#[derive(Debug, Error)]
#[error(transparent)]
pub struct GenerateError(#[from] GenerateErrorKind);

#[derive(Debug, Error)]
#[error(transparent)]
enum GenerateErrorKind {
    Parse(#[from] parse_grammar::ParseGrammarError),
    Prepare(#[from] prepare_grammar::PrepareGrammarError),
    Supertype(#[from] node_types::VariableInfoError),
    Tables(#[from] build_tables::ParseTableBuilderError),
    Layout(#[from] layout::LayoutError),
    Internal(#[from] lookup::InternalError),
}

/// A remark about a part of a grammar that has no effect.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Diagnostic {
    /// Conflicts that are declared but never occur.
    UnnecessaryConflicts(Vec<Vec<String>>),
    /// A `choice` with one member.
    UnaryChoice { name: Option<String> },
    /// A `seq` with one member.
    UnarySeq { name: Option<String> },
    /// An extra that can match nothing.
    EmptyStringMatch(String),
    /// A flag of a pattern that is ignored.
    UnsupportedRegexFlag { flag: char, pattern: String },
    /// A supertype that is also inlined, so it is no supertype.
    SupertypeInlined { name: String },
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnnecessaryConflicts(conflicts) => {
                writeln!(f, "unnecessary conflicts:")?;
                for (i, conflict) in conflicts.iter().enumerate() {
                    write!(f, "  ")?;
                    for (j, symbol) in conflict.iter().enumerate() {
                        write!(f, "`{symbol}`")?;
                        if j < conflict.len() - 1 {
                            write!(f, ", ")?;
                        }
                    }
                    if i < conflicts.len() - 1 {
                        writeln!(f)?;
                    }
                }
            }
            Self::UnaryChoice { name } => {
                write!(
                    f,
                    "rule {} contains a `choice` rule with a single element. this is unnecessary.",
                    name.as_deref().unwrap_or("<ANONYMOUS>")
                )?;
            }
            Self::UnarySeq { name } => {
                write!(
                    f,
                    "rule {} contains a `seq` rule with a single element. this is unnecessary.",
                    name.as_deref().unwrap_or("<ANONYMOUS>")
                )?;
            }
            Self::EmptyStringMatch(rule) => {
                write!(
                    f,
                    "named extra rule `{rule}` matches the empty string. \
                     inline this to avoid infinite loops while parsing.",
                )?;
            }
            Self::UnsupportedRegexFlag { flag, pattern } => {
                write!(f, "unsupported regex flag `{flag}` in pattern `{pattern}`")?;
            }
            Self::SupertypeInlined { name } => {
                write!(
                    f,
                    "rule `{name}` is both a supertype and inlined. the supertype is ignored."
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grammar_without_rules_is_an_error() {
        let error = generate(r#"{"name": "a", "rules": {}}"#, None).unwrap_err();
        assert_eq!(error.to_string(), "A grammar must have at least one rule.");
    }

    #[test]
    fn an_extra_rule_that_can_be_empty_is_an_error() {
        let grammar = r##"{
            "name": "a",
            "rules": {
                "start": {"type": "STRING", "value": "x"},
                "comment": {"type": "CHOICE", "members": [
                    {"type": "SEQ", "members": []},
                    {"type": "SEQ", "members": [
                        {"type": "STRING", "value": "#"},
                        {"type": "STRING", "value": "!"}
                    ]}
                ]}
            },
            "extras": [{"type": "SYMBOL", "name": "comment"}]
        }"##;
        let error = generate(grammar, None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The extra rule `comment` matches the empty string, which is not allowed."
        );
    }
}
