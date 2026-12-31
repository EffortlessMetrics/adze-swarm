//! Stacks of a generated parser read `>` or `>>` as each expects (#928).

#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::document::ParseOutcome;
use adze_example::nested_generics::grammar::{self, Expr, Statement, Type};

fn depth(ty: &Type) -> usize {
    match ty {
        Type::Plain(_) => 0,
        Type::Generic(_, (), inner, ()) => 1 + depth(inner),
    }
}

#[test]
fn closing_type_arguments_need_no_space() {
    for (text, expected) in [
        ("L<T> x;", 1),
        ("L<L<T>> x;", 2),
        ("L<L<L<T>>> x;", 3),
        ("L<L<L<L<T>>>> x;", 4),
        ("L<L<L<T> >> x;", 3),
    ] {
        let Statement::Declare(ty, name, ()) = grammar::parse(text).expect(text) else {
            panic!("{text} is not a declaration");
        };
        assert_eq!((depth(&ty), name.text.as_str()), (expected, "x"), "{text}");

        let document = grammar::parse_document(text).expect(text);
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{text}");
        assert!(document.diagnostics().is_empty(), "{text}");
        assert_eq!(document.tree().root().byte_range(), 0..text.len());
    }
}

#[test]
fn shifts_and_comparisons_stay_expressions() {
    for (text, shift) in [
        ("a >> b;", true),
        ("a>>b;", true),
        ("a < b >> c;", false),
        ("a > b;", false),
    ] {
        let Statement::Evaluate(value, ()) = grammar::parse(text).expect(text) else {
            panic!("{text} is not an expression");
        };
        assert_eq!(matches!(*value, Expr::Shift(..)), shift, "{text}");
    }
}

#[test]
fn split_tokens_do_not_rescue_invalid_input() {
    for text in ["L<L<T>>> x;", "L<L<T>;", "a >> ;", "a > > b;", ">> x;"] {
        assert!(grammar::parse(text).is_err(), "{text}");
    }
}

/// Each stack reads its own token during recovery too, so an earlier `>>`
/// is no second mistake.
#[test]
fn one_mistake_beside_split_tokens_is_one_error() {
    for (text, span) in [
        ("L<L<T>>> x;", 7..8),
        ("L<L<T>;", 6..7),
        ("a > > b;", 4..5),
        (">> x;", 0..2),
        ("L<L<T>> ! x;", 8..9),
        ("L<L<T>> x y;", 10..11),
        ("a >> b >> ;", 10..11),
        ("L<L<T>> x", 9..9),
    ] {
        let document = grammar::parse_document(text).expect(text);
        assert_eq!(document.outcome(), ParseOutcome::Recovered, "{text}");
        let spans: Vec<_> = document
            .diagnostics()
            .iter()
            .map(|error| error.byte_span())
            .collect();
        assert_eq!(spans, [span], "{text}");
    }
}
