//! #875: a grammar with conflicts reports the same mistakes as one without.

#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::document::{AdzeDocument, AdzeNode, ParseOutcome};
use adze_example::statements::{ambiguous, grammar};
use std::ops::Range;

type Fact = (Range<usize>, Option<String>, Vec<String>);

fn facts(document: &AdzeDocument) -> (ParseOutcome, Vec<Fact>) {
    let facts = document.diagnostics().iter().map(|diagnostic| {
        (
            diagnostic.byte_span(),
            diagnostic.found.clone(),
            diagnostic.expected.clone(),
        )
    });
    (document.outcome(), facts.collect())
}

/// The source text of every statement that contains no error.
fn intact<'a>(document: &AdzeDocument, source: &'a str) -> Vec<&'a str> {
    fn visit<'a>(node: AdzeNode<'_>, source: &'a str, found: &mut Vec<&'a str>) {
        if node.kind_name() == Some("Statement") && !node.has_error() {
            found.push(&source[node.byte_range()]);
            return;
        }
        for index in 0..node.child_count() {
            visit(node.child(index).expect("child"), source, found);
        }
    }
    let mut found = Vec::new();
    visit(document.tree().root(), source, &mut found);
    found
}

/// Parse with the streaming parser and require what the other one reports.
fn check(source: &str) -> AdzeDocument {
    let document = ambiguous::parse_document(source).expect("document");
    let reference = grammar::parse_document(source).expect("document");
    assert_eq!(facts(&document), facts(&reference), "{source:?}");
    assert_eq!(
        intact(&document, source),
        intact(&reference, source),
        "{source:?}"
    );
    assert_eq!(document.source_text(), source);
    match ambiguous::parse(source) {
        Ok(_) => assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}"),
        Err(errors) => {
            let typed: Vec<_> = errors
                .iter()
                .map(|error| (error.byte_span(), error.expected.clone()))
                .collect();
            let shown: Vec<_> = facts(&document)
                .1
                .into_iter()
                .map(|(span, _, expected)| (span, expected))
                .collect();
            assert_eq!(typed, shown, "{source:?}");
        }
    }
    document
}

#[test]
fn every_single_token_mistake_matches_the_deterministic_parser() {
    let tokens = [
        "let", "a", "=", "1", ";", "print", "2", "+", "3", ";", "let", "b", "=", "4", ";",
    ];
    let others = ["let", "print", "x", "5", "=", "+", ";", "@@", "\u{3bb}"];
    for at in 0..=tokens.len() {
        for other in others {
            let mut inserted = tokens.to_vec();
            inserted.insert(at, other);
            check(&inserted.join(" "));
            if at < tokens.len() {
                let mut replaced = tokens.to_vec();
                replaced[at] = other;
                check(&replaced.join(" "));
            }
        }
        if at < tokens.len() {
            let mut removed = tokens.to_vec();
            removed.remove(at);
            check(&removed.join(" "));
        }
        // Unfinished input.
        check(&tokens[..at].join(" "));
    }
}

#[test]
fn the_text_around_a_mistake_stays_in_the_tree() {
    for (source, kept) in [
        (
            "let a = 1; let b = ; print 3;",
            &["let a = 1;", "print 3;"][..],
        ),
        ("let a = 1; print 2 print 3;", &["let a = 1;", "print 3;"]),
        (
            "let a = 1; print 2 + + 4; print 3;",
            &["let a = 1;", "print 3;"],
        ),
        ("let a = 1; print 1 + 2 + 3 +", &["let a = 1;"]),
    ] {
        let document = check(source);
        assert_eq!(document.outcome(), ParseOutcome::Recovered, "{source:?}");
        assert_eq!(document.diagnostics().len(), 1, "{source:?}");
        assert_eq!(intact(&document, source), kept, "{source:?}");
    }
}

#[test]
fn an_ambiguous_sum_survives_next_to_a_mistake() {
    let source = "print 1 + 2 + 3; let = 4;";
    let document = check(source);
    assert_eq!(intact(&document, source), ["print 1 + 2 + 3;"]);
    assert!(!document.ambiguities().is_empty());
}

#[test]
fn the_end_of_input_lists_every_valid_token() {
    let document = check("print 1");
    assert_eq!(document.diagnostics()[0].expected, ["+", ";"]);
}

#[test]
fn long_broken_input_stays_within_the_repair_allowance() {
    // Past the allowance, a run of tokens that do not fit is one mistake.
    let source = "print 1 2 ".repeat(2_000) + "; print 3; print 4 5;";
    let document = ambiguous::parse_document(&source).expect("document");
    let diagnostics = document.diagnostics();
    assert!((100..2_000).contains(&diagnostics.len()));
    for pair in diagnostics.windows(2) {
        assert!(pair[0].end_byte <= pair[1].start_byte, "{pair:?}");
    }
    // Text that fits again ends the run.
    let last = diagnostics.last().expect("a mistake after the run");
    assert_eq!(last.byte_span(), source.len() - 2..source.len() - 1);
}
