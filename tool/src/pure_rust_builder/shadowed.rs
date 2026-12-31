//! Name each literal that a pattern always beats, such as a keyword declared
//! below the identifier, and each pattern that an equal one always beats.

use super::conflicts::token_text;
use super::empty_parts::HiddenLeaf;
use adze_glr_core::ParseTable;
use adze_ir::{Grammar, Symbol, SymbolId};
use adze_tablegen::lexer_gen::shadowed_literals;
use anyhow::Result;
use std::fmt;

/// A literal that the parser never sees, because a pattern reads its text.
///
/// It can also be a pattern that loses to an equal one, everywhere or only
/// behind an optional part. Then each text also names a rule that uses the
/// pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShadowedLiteral {
    /// The literal, as written in the grammar
    pub literal: String,
    /// Patterns that win over it, one or more
    pub patterns: Vec<String>,
    /// Whether they win only because they come first in the grammar
    pub order_decides: bool,
    /// Whether this is a pattern that loses to an equal one
    equal_patterns: bool,
    /// Where an optional part hides it, and what to write instead
    hidden: Option<String>,
}

impl fmt::Display for ShadowedLiteral {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            literal, patterns, ..
        } = self;
        let patterns = patterns.join(" or ");
        if let Some(advice) = &self.hidden {
            return write!(
                out,
                "{literal} can be out of reach, because {patterns} reads the same text and {advice}"
            );
        }
        write!(
            out,
            "{literal} can never match, because {patterns} reads the same text and "
        )?;
        out.write_str(if self.order_decides && self.equal_patterns {
            "comes first. Declare the type that uses it above the other one, or use one type in both places"
        } else if self.order_decides {
            "comes first. Give the literal a struct of its own, above every type that uses the pattern"
        } else {
            "has a higher lexical precedence"
        })
    }
}

pub(super) fn find(grammar: &Grammar, table: &ParseTable) -> Result<Vec<ShadowedLiteral>> {
    let rank = |id| grammar.lexical_metadata_for(id).lexical_priority;
    let found = shadowed_literals(grammar, table)?;
    let pattern = |id| grammar.tokens.get(&id).map(|token| &token.pattern);
    Ok(found
        .into_iter()
        .map(|(token, winners)| {
            let equal_patterns = winners.iter().any(|&id| pattern(id) == pattern(token));
            let text = |id| {
                if equal_patterns {
                    format!("{}{}", token_text(grammar, id), user(grammar, id))
                } else {
                    token_text(grammar, id)
                }
            };
            ShadowedLiteral {
                literal: text(token),
                order_decides: winners.iter().all(|&id| rank(id) == rank(token)),
                patterns: winners.iter().map(|&id| text(id)).collect(),
                equal_patterns,
                hidden: None,
            }
        })
        .collect())
}

/// Add the leaves that an optional part hides. Its advice also fits a leaf
/// that is already listed, where another order alone may not help.
pub(super) fn add_hidden(
    grammar: &Grammar,
    found: &mut Vec<ShadowedLiteral>,
    hidden: Vec<HiddenLeaf>,
) {
    let text = |id| format!("{}{}", token_text(grammar, id), user(grammar, id));
    for leaf in hidden {
        let literal = text(leaf.token);
        found.retain(|known| !known.equal_patterns || known.literal != literal);
        found.push(ShadowedLiteral {
            literal,
            patterns: vec![text(leaf.winner)],
            order_decides: true,
            equal_patterns: true,
            hidden: Some(leaf.advice),
        });
    }
}

/// The rule that uses a token, by its shortest name from the grammar.
fn user(grammar: &Grammar, token: SymbolId) -> String {
    grammar
        .all_rules()
        .filter(|rule| rule.rhs.contains(&Symbol::Terminal(token)))
        .filter_map(|rule| grammar.rule_names.get(&rule.lhs))
        .filter(|name| !name.starts_with('_'))
        .min_by_key(|name| (name.len(), *name))
        .map_or_else(String::new, |name| format!(" in `{name}`"))
}

pub(super) fn warning(grammar: &Grammar, found: &[ShadowedLiteral]) -> Option<String> {
    let (first, more) = found.split_first()?;
    let what = if found.iter().any(|it| it.hidden.is_some()) {
        "can be out of reach"
    } else {
        "can never match"
    };
    let more = match more.len() {
        0 => String::new(),
        1 => format!(" 1 more literal {what}. Run `adze check` on this file to list both."),
        count => format!(
            " {count} more literals {what}. Run `adze check` on this file to list them all."
        ),
    };
    Some(format!("grammar '{}': {first}.{more}", grammar.name))
}

#[cfg(test)]
pub(super) mod tests {
    use crate::pure_rust_builder::{
        BuildOptions, BuildWarning, ScannerBuild, build_crate_grammars,
    };
    use std::path::Path;

    /// The shadowed literals of a grammar as text, and its warning.
    pub(in crate::pure_rust_builder) fn shadowed(items: &str) -> (Vec<String>, Option<String>) {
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
    fn test_a_leaf_behind_an_equal_optional_one_is_listed() {
        // `Mark` can be absent, so both leaves can start the pair.
        let pair = r#"
            #[adze::language]
            pub struct Pair { mark: Mark, #[adze::leaf(pattern = "[ef]")] last: Option<()> }"#;
        let mark = r#"pub struct Mark(#[adze::leaf(pattern = "[ef]")] Option<()>);"#;
        let (list, warning) = shadowed(&format!("{pair}{mark}"));
        assert_eq!(
            list,
            [
                "`/[ef]/` in `Mark` can never match, because `/[ef]/` in `Pair_last` reads the same text and comes first. Declare the type that uses it above the other one, or use one type in both places"
            ]
        );
        assert!(warning.unwrap().contains(&list[0]));
        assert_eq!(shadowed(&format!("{mark}{pair}")), (vec![], None));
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
