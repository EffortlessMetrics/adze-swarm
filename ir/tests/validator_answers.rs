//! `GrammarValidator` reports what the grammar holds, not a guess.

use adze_ir::builder::GrammarBuilder;
use adze_ir::{Grammar, GrammarValidator, SymbolId, ValidationError, ValidationWarning};

fn id(grammar: &Grammar, name: &str) -> SymbolId {
    grammar.find_symbol_by_name(name).unwrap()
}

fn cycles(grammar: &Grammar) -> Vec<Vec<SymbolId>> {
    let errors = GrammarValidator::new().validate(grammar).errors;
    errors
        .into_iter()
        .filter_map(|error| match error {
            ValidationError::CyclicRule { symbols } => Some(symbols),
            _ => None,
        })
        .collect()
}

fn one_token(pattern: &str) -> Grammar {
    GrammarBuilder::new("g")
        .token("t", pattern)
        .rule("s", vec!["t"])
        .start("s")
        .build()
}

#[test]
fn malformed_and_unsupported_regexes_are_errors() {
    for pattern in [
        "[a-z", "a(b", "a{3,1}", r"(?=x)y", r"(a)\1", "a*", "x?", "^a", r"a\b",
    ] {
        let errors = GrammarValidator::new().validate(&one_token(pattern)).errors;
        assert!(
            matches!(&errors[..], [ValidationError::InvalidRegex { pattern: p, .. }] if p == pattern),
            "{pattern}: {errors:?}"
        );
    }
    for pattern in [r"[a-z]+", r"\d+(\.\d+)?", "(?x)a # word"] {
        let errors = GrammarValidator::new().validate(&one_token(pattern)).errors;
        assert!(errors.is_empty(), "{pattern}: {errors:?}");
    }
}

#[test]
fn unreachable_rules_and_unused_tokens_are_told_apart() {
    let grammar = GrammarBuilder::new("g")
        .token("a", "a")
        .token("spare", "spare")
        .token("ws", r"\s+")
        .extra("ws")
        .rule("s", vec!["a"])
        .rule("orphan", vec!["a"])
        .start("s")
        .build();
    let mut warnings = GrammarValidator::new().validate(&grammar).warnings;
    warnings.sort_by_key(|warning| matches!(warning, ValidationWarning::UnusedToken { .. }));
    assert_eq!(
        warnings,
        [
            ValidationWarning::UnreachableRule {
                symbol: id(&grammar, "orphan"),
                name: "orphan".into(),
            },
            ValidationWarning::UnusedToken {
                token: id(&grammar, "spare"),
                name: "spare".into(),
            },
        ]
    );
    assert_eq!(
        warnings[0].to_string(),
        format!(
            "Rule 'orphan' ({:?}) cannot be reached from the start symbol",
            id(&grammar, "orphan")
        )
    );
}

#[test]
fn recursion_that_consumes_input_is_not_a_cycle() {
    let grammar = GrammarBuilder::new("g")
        .token("n", "n")
        .token("+", "+")
        .token("(", "(")
        .token(")", ")")
        .rule("e", vec!["e", "+", "t"])
        .rule("e", vec!["t"])
        .rule("t", vec!["(", "e", ")"])
        .rule("t", vec!["n"])
        .start("e")
        .build();
    let errors = GrammarValidator::new().validate(&grammar).errors;
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn rules_that_derive_only_themselves_are_a_cycle() {
    // `s: a`, `a: empty b empty`, `b: a | n`
    let grammar = GrammarBuilder::new("g")
        .token("n", "n")
        .rule("s", vec!["a"])
        .rule("empty", vec![])
        .rule("a", vec!["empty", "b", "empty"])
        .rule("b", vec!["a"])
        .rule("b", vec!["n"])
        .start("s")
        .build();
    assert_eq!(
        cycles(&grammar),
        [vec![id(&grammar, "a"), id(&grammar, "b")]]
    );
}
