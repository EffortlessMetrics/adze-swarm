//! #875: one mistake produces one error, and the text around it stays usable.

#![cfg(feature = "pure-rust")]

use adze::document::{AdzeDocument, AdzeNode, ParseOutcome};
use adze_example::statements::{
    calls, far_reading,
    grammar::{self, Statement, Value},
    matches, quoted_text,
};
use std::ops::Range;

/// What one mistake must report: where, the source text there and the choices.
type Expected<'a> = (Range<usize>, &'a str, &'a [&'a str]);

const END: &str = "end of input";
const VALUE: &[&str] = &["number"];

/// Check the typed errors and the document against the same facts.
fn check(source: &str, expected: &[Expected<'_>]) -> AdzeDocument {
    let errors = grammar::parse(source).expect_err("invalid input has no typed value");
    let document = grammar::parse_document(source).expect("invalid input still has a document");
    let typed: Vec<Expected<'_>> = errors
        .iter()
        .zip(document.diagnostics())
        .map(|(error, diagnostic)| {
            assert_eq!(error.byte_span(), diagnostic.byte_span(), "{source:?}");
            assert_eq!(error.expected, diagnostic.expected, "{source:?}");
            let found = diagnostic.found.as_deref().expect("found text");
            assert_eq!(
                found,
                if error.byte_span().is_empty() {
                    END
                } else {
                    &source[error.byte_span()]
                },
                "{source:?}"
            );
            (error.byte_span(), found, &[][..])
        })
        .collect();
    let places: Vec<Expected<'_>> = expected
        .iter()
        .map(|(span, found, _)| (span.clone(), *found, &[][..]))
        .collect();
    assert_eq!(typed, places, "{source:?}");
    assert_eq!(errors.len(), document.diagnostics().len(), "{source:?}");
    assert_eq!(errors.len(), document.metadata().error_count, "{source:?}");
    for (error, (_, _, choices)) in errors.iter().zip(expected) {
        assert_eq!(error.expected, *choices, "{source:?}");
    }
    document
}

/// The source text of every statement that contains no error.
fn intact<'a>(document: &AdzeDocument, source: &'a str) -> Vec<&'a str> {
    fn visit<'a>(node: AdzeNode<'_>, source: &'a str, found: &mut Vec<&'a str>) {
        let statement = matches!(node.kind_name(), Some("Statement"));
        if statement && !node.has_error() {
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

/// Where the parser added text that was missing.
fn missing_at(document: &AdzeDocument) -> Vec<usize> {
    fn visit(node: AdzeNode<'_>, found: &mut Vec<usize>) {
        if node.is_missing() {
            found.push(node.start_byte());
        }
        for index in 0..node.child_count() {
            visit(node.child(index).expect("child"), found);
        }
    }
    let mut found = Vec::new();
    visit(document.tree().root(), &mut found);
    found
}

#[test]
fn valid_statements_have_no_errors() {
    let program = grammar::parse("let a = 1; print 2 + 3;").expect("valid input");
    assert_eq!(program.statements.len(), 2);
    assert!(matches!(&program.statements[0], Statement::Let(_, name, ..) if name == "a"));
    assert!(matches!(
        &program.statements[1],
        Statement::Print(_, Value::Add(..), _)
    ));
}

#[test]
fn one_mistake_gives_one_error_and_keeps_the_other_statements() {
    let first = "let a = 1; ";
    let last = " print 3;";
    let after_value: &[&str] = &["+", ";"];
    let cases: &[(&str, Range<usize>, &str, &[&str])] = &[
        // Left out: a value, a separator, a name, an operand.
        ("let b = ;", 8..9, ";", VALUE),
        ("let b = 2", 10..15, "print", after_value),
        ("let = 2;", 4..5, "=", &["identifier"]),
        ("print 2 + ;", 10..11, ";", VALUE),
        // Written twice or in the wrong place.
        ("print 2 + + 4;", 10..11, "+", VALUE),
        ("let b == 2;", 7..8, "=", VALUE),
        ("print 2 4;", 8..9, "4", after_value),
        // Text that is no token at all is reported whole.
        ("print @@@@;", 6..10, "@@@@", VALUE),
        ("print \u{3bb};", 6..8, "\u{3bb}", VALUE),
    ];
    for (middle, span, found, choices) in cases {
        let source = format!("{first}{middle}{last}");
        let span = span.start + first.len()..span.end + first.len();
        let document = check(&source, &[(span, found, choices)]);
        assert_eq!(document.outcome(), ParseOutcome::Recovered, "{source:?}");
        assert_eq!(
            intact(&document, &source),
            ["let a = 1;", "print 3;"],
            "{source:?}"
        );
    }
}

#[test]
fn a_word_that_starts_no_statement_is_reported_whole() {
    let source = "let a = 1; prnt 2; print 3;";
    let document = check(
        source,
        &[(11..15, "prnt", &["end of input", "let", "print"])],
    );
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    let kept = intact(&document, source);
    assert_eq!(
        (kept.first(), kept.last()),
        (Some(&"let a = 1;"), Some(&"print 3;"))
    );
}

#[test]
fn separate_mistakes_are_reported_separately_and_in_order() {
    let source = "let a = ; print 2 +; print 3;";
    let document = check(source, &[(8..9, ";", VALUE), (19..20, ";", VALUE)]);
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    assert_eq!(intact(&document, source), ["print 3;"]);
}

#[test]
fn missing_separators_in_a_row_are_reported_separately() {
    let source = "print 1 print 2 print 3;";
    let after_value: &[&str] = &["+", ";"];
    let document = check(
        source,
        &[
            (8..13, "print", after_value),
            (16..21, "print", after_value),
        ],
    );
    assert_eq!(intact(&document, source).last(), Some(&"print 3;"));
}

#[test]
fn unfinished_input_keeps_what_came_before() {
    for (source, choices) in [
        ("let a = 1; print 2", &["+", ";"][..]),
        ("let a = 1; print 2 +", VALUE),
        ("let a = 1; let b =", VALUE),
        ("let a = 1; let", &["identifier"]),
    ] {
        let end = source.len();
        let document = check(source, &[(end..end, END, choices)]);
        assert_eq!(document.outcome(), ParseOutcome::Recovered, "{source:?}");
        assert_eq!(intact(&document, source), ["let a = 1;"], "{source:?}");
    }
}

#[test]
fn input_without_any_usable_text_fails() {
    let choices = &["let", "print"][..];
    let document = check("", &[(0..0, END, choices)]);
    assert_eq!(document.outcome(), ParseOutcome::Failed);
    for source in ["@", "@@@ ??? "] {
        let document = grammar::parse_document(source).expect("document");
        assert_eq!(document.outcome(), ParseOutcome::Failed, "{source:?}");
        assert_eq!(document.diagnostics()[0].start_byte, 0, "{source:?}");
    }
}

/// The search for repairs has a fixed allowance for one parse. Past it, the
/// parser only leaves out what does not fit. A run of such tokens is still one
/// mistake, and text that fits again ends it.
#[test]
fn long_broken_input_stays_within_the_repair_allowance() {
    let source = "print 1 2 ".repeat(4_000) + "; print 3; print 4 5;";
    let document = grammar::parse_document(&source).expect("document");
    let diagnostics = document.diagnostics();
    assert!((100..4_000).contains(&diagnostics.len()));
    for (index, diagnostic) in diagnostics.iter().enumerate().skip(1) {
        let previous = &diagnostics[index - 1];
        assert!(previous.end_byte <= diagnostic.start_byte, "{index}");
        // Errors name whole words, also after the allowance is spent.
        let found = diagnostic.found.as_deref();
        assert!(
            matches!(found, Some("print" | "1" | "2" | "5")),
            "{index}: {found:?}"
        );
    }
    let last = diagnostics.last().expect("a mistake after the run");
    assert_eq!(last.byte_span(), source.len() - 2..source.len() - 1);
    let mut mixed = "print 1; ".repeat(2_000);
    mixed.push_str(&"@ ) ".repeat(20_000));
    let document = grammar::parse_document(&mixed).expect("document");
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
}

/// A failed read of `a+b` covers the rest of the input. Starting one at every
/// byte took minutes in total.
#[test]
fn unreadable_text_is_not_read_again_from_every_byte() {
    assert_eq!(far_reading::parse("x aab").expect("valid").tail, "aab");
    let started = std::time::Instant::now();
    let word = "a".repeat(100_000);
    let document = far_reading::parse_document(&word).expect("document");
    assert_eq!(document.outcome(), ParseOutcome::Failed);
    assert_eq!(document.diagnostics()[0].byte_span(), 0..word.len());
    let words = "a ".repeat(30_000);
    let document = far_reading::parse_document(&words).expect("document");
    assert_eq!(document.diagnostics()[0].byte_span(), 0..1);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// A token for free text matches almost any input. It once named a stray `1`
/// and took every later statement with it.
#[test]
fn free_text_does_not_swallow_the_statements_after_a_mistake() {
    let valid = "let a = 'x 1; y';\nlet b = 2;\n";
    assert_eq!(
        quoted_text::parse(valid).expect("valid").statements.len(),
        2
    );
    let after = "\nlet b = 2;\nlet c = 'it is';\n";
    for (first, span) in [
        ("let a 1;", 6..7),
        ("let a = 1 2;", 10..11),
        ("let a = ;", 8..9),
        ("let a = 1; @", 11..12),
        ("let a = 1; @@ ", 11..13),
        ("let a = 1; )", 11..12),
        ("let a = 1;;", 10..11),
    ] {
        let source = format!("{first}{after}");
        let document = quoted_text::parse_document(&source).expect("document");
        let spans: Vec<_> = document
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.byte_span())
            .collect();
        assert_eq!(spans, [span], "{source:?}");
        let kept = intact(&document, &source);
        assert!(
            kept.ends_with(&["let b = 2;", "let c = 'it is';"]),
            "{source:?}: {kept:?}"
        );
    }
}

fn spans(document: &AdzeDocument) -> Vec<Range<usize>> {
    document
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.byte_span())
        .collect()
}

/// Nothing is read between these tokens, so they are one mistake.
#[test]
fn unusable_tokens_in_a_row_give_one_error() {
    for (first, span) in [
        ("print @ @ @;", 6..7),
        ("print ) ) = =;", 6..7),
        ("print 1; ; ; ;", 9..10),
    ] {
        let source = format!("{first} print 3;");
        let document = grammar::parse_document(&source).expect("document");
        assert_eq!(spans(&document)[..1], [span], "{source:?}");
        assert!(
            spans(&document).len() <= 2,
            "{source:?}: {:?}",
            spans(&document)
        );
        assert_eq!(
            intact(&document, &source).last(),
            Some(&"print 3;"),
            "{source:?} {:?}",
            spans(&document)
        );
    }
    let source = "print 1; prin";
    let document = grammar::parse_document(source).expect("document");
    let last_word = 9..13;
    assert_eq!(spans(&document), [last_word]);
}

#[test]
fn a_number_outside_its_type_is_a_conversion_error() {
    let errors = grammar::parse("print 4294967296;").expect_err("too large");
    assert!(matches!(
        errors[0].reason,
        adze::errors::ParseErrorReason::ConversionFailed(_)
    ));
}

/// Leaving out a token or adding a `,` reads a few more tokens here, and then
/// every later line gives an error too. Closing the call explains them all.
#[test]
fn a_missing_part_of_a_call_is_reported_once() {
    let after = "\ng(2)\nh('it is', k(3))\n".repeat(12);
    let complete = calls::parse(&format!("f(1, 'a')\n{after}")).expect("valid");
    assert_eq!(complete.statements.len(), 25);
    for (first, span) in [
        // The missing `)` is noticed at the `g` or `(` of the next line.
        ("f(1", 4..5),
        ("f(1, k(2)", 10..11),
        ("f(1, 'a'", 9..10),
        ("f(1, k(2, 3)", 13..14),
        // A stray separator.
        ("f(1,, 2)", 4..5),
        ("f(1, )", 5..6),
        ("f(1),", 4..5),
        ("f(1))", 4..5),
        // A missing separator.
        ("f(1 2)", 4..5),
    ] {
        let source = format!("{first}{after}");
        let document = calls::parse_document(&source).expect("document");
        assert_eq!(spans(&document), [span], "{source:?}");
        let kept = intact(&document, &source);
        assert_eq!(kept.last(), Some(&"h('it is', k(3))"), "{source:?}");
        assert!(kept.len() >= 23, "{source:?}: {kept:?}");
    }
}

/// A guessed quote before the stray one fits as well. It would swap what is quoted
/// and what is not in the rest of the file.
#[test]
fn a_missing_quote_does_not_turn_the_rest_around() {
    let after = "\ng(2)\nh('it is', k(3))".repeat(12);
    let source = format!("f(1', 2){after}");
    let document = calls::parse_document(&source).expect("document");
    assert!(spans(&document).len() <= 2, "{:?}", spans(&document));
    let kept = intact(&document, &source);
    assert!(kept.len() >= 23, "{kept:?}");
}

/// The word that is missing stands several tokens before the first one that does
/// not fit. Each arm would give its own error if it were put anywhere else.
#[test]
fn a_keyword_missing_further_back_is_reported_once() {
    let before = "let a = match b { 1 => 2, 3 => 4 };\nlet c = d { e: 5, f: 6 };\n";
    let arms = (1..40).map(|arm| format!("\n  {arm} => {arm} + 1,"));
    let arms = format!("{} 0 => 0", arms.collect::<String>());
    let valid = format!("{before}let x = match y {{{arms}\n}};\n{before}");
    assert_eq!(matches::parse(&valid).expect("valid").statements.len(), 5);

    let source = valid.replacen("match y", "y", 1);
    let document = matches::parse_document(&source).expect("document");
    let arm = source.find("\n  1 =>").expect("first arm") + 3;
    let span = arm..arm + 1;
    assert_eq!(spans(&document), [span], "{source:?}");
    let missing = source.find("y {").expect("name");
    assert_eq!(missing_at(&document), [missing], "{source:?}");
    assert_eq!(intact(&document, &source).len(), 4, "{source:?}");

    // The text before an earlier mistake is not read again.
    let twice = source.replacen("let c =", "let c = =", 1);
    let document = matches::parse_document(&twice).expect("document");
    let second = twice.find("= =").expect("mistake") + 2;
    assert_eq!(
        spans(&document),
        [second..second + 1, arm + 2..arm + 3],
        "{twice:?}"
    );

    // Two mistakes of this kind are found one after the other.
    let both = valid.replace("match ", "");
    let document = matches::parse_document(&both).expect("document");
    assert_eq!(missing_at(&document).len(), 3, "{both:?}");
    assert_eq!(spans(&document).len(), 3, "{both:?}");
}
