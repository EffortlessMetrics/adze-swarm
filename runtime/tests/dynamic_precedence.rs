//! `#[adze::prec_dynamic]` selects among complete readings in generated parsers.

#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::decoder;
use adze_example::dynamic_precedence::{grammar, leaves, penalized};

#[test]
fn score_survives_the_generated_table_and_keeps_the_conflict() {
    for (language, score) in [(grammar::language(), 1), (penalized::language(), -1)] {
        let table = decoder::decode_parse_table(language);
        let scored: Vec<i16> = table
            .dynamic_prec_by_rule
            .iter()
            .copied()
            .filter(|&score| score != 0)
            .collect();
        assert_eq!(scored, [score]);
        let conflicts = adze_glr_core::conflict_inspection::count_conflicts(&table);
        assert_eq!(conflicts.shift_reduce, 1, "{conflicts:?}");
    }
}

#[test]
fn highest_total_score_selects_the_reading() {
    for text in ["a * b;", "left*right;"] {
        let scored = grammar::parse(text).expect("scored statement");
        assert!(
            matches!(scored, grammar::Statement::Declare(..)),
            "{scored:?}"
        );
        let doc = grammar::parse_document(text).expect("scored document");
        assert_eq!(doc.ast::<grammar::Statement>().expect("scored AST"), scored);
        assert!(!doc.ambiguities().is_empty(), "{text}");

        let penalized = penalized::parse(text).expect("penalized statement");
        assert!(
            matches!(penalized, penalized::Statement::Multiply(..)),
            "{penalized:?}"
        );
    }
}

#[test]
fn score_does_not_rescue_invalid_input() {
    for text in ["a * ;", "a b;", "a * b"] {
        assert!(grammar::parse(text).is_err(), "{text}");
    }
}

#[test]
fn single_token_rules_keep_their_scores() {
    let mut scores = decoder::decode_parse_table(leaves::language()).dynamic_prec_by_rule;
    scores.retain(|&score| score != 0);
    scores.sort_unstable();
    // The number, the preferred subject and the sentence.
    assert_eq!(scores, [-1, 1, 1]);

    let parsed = leaves::parse("x:12").expect("scored leaves");
    assert_eq!(parsed.subject, leaves::Subject::Preferred(()));
}
