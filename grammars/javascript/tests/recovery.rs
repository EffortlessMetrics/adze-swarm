//! #875: a mistake in one statement leaves the statements after it alone.

use adze::document::AdzeNode;
use adze_javascript::grammar::parse_document;
use std::ops::Range;

fn errors(source: &str) -> Vec<Range<usize>> {
    parse_document(source)
        .expect("invalid input still has a document")
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.byte_span())
        .collect()
}

/// Whether an intact node covers exactly this range.
fn keeps(node: AdzeNode<'_>, range: Range<usize>) -> bool {
    (!node.has_error() && node.byte_range() == range)
        || (0..node.child_count())
            .filter_map(|index| node.child(index))
            .any(|child| keeps(child, range.clone()))
}

/// Template and JSX text match almost any input. They must not name a stray
/// token outside a template, or the error covers the rest of the file.
#[test]
fn test_a_stray_token_does_not_swallow_the_rest_of_the_file() {
    let rest = "\nlet c = 3;\nf(c);\nlet d = `a ${c} b`;\n";
    for (first, span) in [
        ("let a = 1 2;", 10..11),
        ("let a = 1;\n)", 11..12),
        ("let a = ;", 8..9),
        ("f(1); @ g(2);", 6..7),
        ("f(1); # g(2);", 6..7),
        // Pieces of templates, JSX and regular expressions start like these.
        ("f(1); } g(2);", 6..7),
        ("f(1]);", 3..4),
        ("a = b > > c;", 8..9),
    ] {
        let source = format!("{first}{rest}");
        assert_eq!(errors(&source), [span], "{source:?}");
    }
    // Text after an escape may be part of a regular expression, which ends
    // with its line.
    for escape in ["\\$", "\\`", "\\\\"] {
        let source = format!("f(1); {escape} g(2);{rest}");
        let found = errors(&source);
        assert!(
            found.iter().all(|span| span.end <= 14),
            "{source:?}: {found:?}"
        );
    }
    // Two stray brackets in a row are given up together.
    let source = "f(1);\n} }\ng(2)\n";
    let first_bracket = 6..7;
    assert_eq!(errors(source), [first_bracket]);
    let document = parse_document(source).expect("document");
    assert!(keeps(document.tree().root(), 10..14), "g(2) is kept");
}

/// A quote pairs up with the next one, which may be lines away.
#[test]
fn test_a_missing_quote_does_not_take_the_next_lines() {
    for line_break in ["\n", "\r\n", "\r"] {
        let source = "f(one');\nlet b = 'two';\nlet c = 3;\n".replace('\n', line_break);
        let found = errors(&source);
        assert!(
            found.iter().all(|span| span.end <= 8),
            "{source:?}: {found:?}"
        );
        let start = source.find("let c").expect("last statement");
        let document = parse_document(&source).expect("document");
        assert!(
            keeps(document.tree().root(), start..start + 9),
            "{source:?}"
        );
    }
}

/// The scanner can add a semicolon anywhere, and it has no text. Counting it
/// as text that was read let one mistake be repaired hundreds of times.
#[test]
fn test_an_automatic_semicolon_does_not_prove_a_repair() {
    for source in ["}}`a", "}}`a\nlet b = 1;\n", "} ]"] {
        let errors = errors(source);
        assert!(errors.len() <= 4, "{source:?}: {errors:?}");
    }
}
