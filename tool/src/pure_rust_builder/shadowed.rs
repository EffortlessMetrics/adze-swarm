//! Name each literal that a pattern always beats, such as a keyword declared
//! below the identifier.

use super::conflicts::token_text;
use adze_glr_core::ParseTable;
use adze_ir::Grammar;
use adze_tablegen::lexer_gen::shadowed_literals;
use anyhow::Result;
use std::fmt;

/// A literal that the parser never sees, because a pattern reads its text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShadowedLiteral {
    /// The literal, as written in the grammar
    pub literal: String,
    /// Patterns that win over it, one or more
    pub patterns: Vec<String>,
    /// Whether they win only because they come first in the grammar
    pub order_decides: bool,
}

impl fmt::Display for ShadowedLiteral {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            literal, patterns, ..
        } = self;
        let patterns = patterns.join(" or ");
        write!(
            out,
            "{literal} can never match, because {patterns} reads the same text and "
        )?;
        out.write_str(if self.order_decides {
            "comes first. Give the literal a struct of its own, above every type that uses the pattern"
        } else {
            "has a higher lexical precedence"
        })
    }
}

pub(super) fn find(grammar: &Grammar, table: &ParseTable) -> Result<Vec<ShadowedLiteral>> {
    let rank = |id| grammar.lexical_metadata_for(id).lexical_priority;
    let found = shadowed_literals(grammar, table)?;
    Ok(found
        .into_iter()
        .map(|(literal, patterns)| ShadowedLiteral {
            literal: token_text(grammar, literal),
            order_decides: patterns.iter().all(|&id| rank(id) == rank(literal)),
            patterns: patterns
                .into_iter()
                .map(|id| token_text(grammar, id))
                .collect(),
        })
        .collect())
}

pub(super) fn warning(grammar: &Grammar, found: &[ShadowedLiteral]) -> Option<String> {
    let (first, more) = found.split_first()?;
    let more = match more.len() {
        0 => String::new(),
        1 => " 1 more literal can never match. Run `adze check` on this file to list both.".into(),
        count => format!(
            " {count} more literals can never match. Run `adze check` on this file to list them all."
        ),
    };
    Some(format!("grammar '{}': {first}.{more}", grammar.name))
}

#[cfg(test)]
mod tests {
    use crate::pure_rust_builder::{
        BuildOptions, BuildWarning, ScannerBuild, build_crate_grammars,
    };
    use std::path::Path;

    /// The shadowed literals of a grammar as text, and its warning.
    fn shadowed(items: &str) -> (Vec<String>, Option<String>) {
        let source = format!("#[adze::grammar(\"g\")] mod grammar {{ {items} }}");
        let file = syn::parse_file(&source).unwrap();
        let out = tempfile::tempdir().unwrap();
        let options = BuildOptions {
            out_dir: out.path().to_string_lossy().into_owned(),
            emit_artifacts: false,
            compress_tables: true,
        };
        let mut found = None;
        let results = build_crate_grammars(
            Path::new("lib.rs"),
            &file,
            None,
            options,
            ScannerBuild::Scanner,
            |warning| {
                if let BuildWarning::Shadowed(text) = warning {
                    assert!(found.replace(text.to_owned()).is_none());
                }
            },
        )
        .unwrap();
        let list = &results[0].build_stats.shadowed_literals;
        (list.iter().map(ToString::to_string).collect(), found)
    }

    const SETTING: &str = r#"
        #[adze::language]
        pub struct Setting {
            pub name: Ident,
            #[adze::leaf(text = "=")]
            _equals: (),
            pub value: Value,
        }"#;
    const IDENT: &str = r#"
        pub struct Ident {
            #[adze::word]
            #[adze::leaf(pattern = r"[a-z]+")]
            pub text: String,
        }"#;
    const VALUE: &str = r#"
        pub enum Value {
            True(#[adze::leaf(text = "true")] ()),
            False(#[adze::leaf(text = "false")] ()),
            Name(Ident),
        }"#;

    #[test]
    fn test_keywords_below_the_identifier_are_listed_and_warned_about_once() {
        let (list, warning) = shadowed(&format!("{SETTING}{IDENT}{VALUE}"));
        let why = "can never match, because `/[a-z]+/` reads the same text and comes first. Give the literal a struct of its own, above every type that uses the pattern";
        assert_eq!(list, [format!("`true` {why}"), format!("`false` {why}")]);
        assert_eq!(
            warning.unwrap(),
            format!(
                "grammar 'g': `true` {why}. 1 more literal can never match. Run `adze check` on this file to list both."
            )
        );
    }

    #[test]
    fn test_keywords_above_the_identifier_are_not_listed() {
        assert_eq!(
            shadowed(&format!("{SETTING}{VALUE}{IDENT}")),
            (vec![], None)
        );
    }

    #[test]
    fn test_the_advice_works_when_the_order_of_declarations_does_not() {
        // The variant `Name` uses the token of `Ident` before `true` is seen.
        let value = r#"
            #[adze::language]
            pub enum Value { True(#[adze::leaf(text = "true")] ()), Name(Ident) }"#;
        let ident = r#"pub struct Ident(#[adze::leaf(pattern = "[a-z]+")] String);"#;
        let (list, _) = shadowed(&format!("{value}{ident}"));
        assert_eq!(list.len(), 1);
        let keyword = r#"pub struct True(#[adze::leaf(text = "true")] ());"#;
        let value = "#[adze::language] pub enum Value { True(True), Name(Ident) }";
        assert_eq!(
            shadowed(&format!("{keyword}{value}{ident}")),
            (vec![], None)
        );
    }

    #[test]
    fn test_a_keyword_that_can_match_somewhere_is_not_listed() {
        // `if` loses to the name inside a value, but nothing else can start
        // the statement.
        let (list, warning) = shadowed(
            r#"
            #[adze::language]
            pub struct Statement {
                name_or_if: Box<Condition>,
                value: Value,
            }
            pub struct Ident(#[adze::leaf(pattern = "[a-z]+")] String);
            pub struct If(#[adze::leaf(text = "if")] ());
            pub struct Condition(If);
            pub enum Value { If(If), Name(Ident) }
            "#,
        );
        assert_eq!((list, warning), (vec![], None));
    }
}
