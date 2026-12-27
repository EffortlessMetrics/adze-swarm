//! A separator declared as a grammar type is not an element of its list (#876).

use adze_example::named_separators::grammar::{Lists, parse, parse_document};

#[test]
fn named_separators_are_not_list_elements() {
    for (source, words, numbers, hidden) in [
        ("a||", &["a"][..], &[][..], &[][..]),
        (
            "a; b / c | 1, 65535, 3 | x; y",
            &["a", "b", "c"],
            &[1, 65535, 3],
            &["x", "y"],
        ),
    ] {
        let document = parse_document(source).expect("document");
        assert!(document.diagnostics().is_empty(), "{source}");
        for lists in [
            parse(source).expect("typed value"),
            document.ast::<Lists>().expect("document value"),
        ] {
            assert_eq!(lists.words, words, "{source}");
            let values: Vec<u16> = lists.numbers.iter().map(|n| n.value).collect();
            assert_eq!(values, numbers, "{source}");
            assert_eq!(lists.hidden, hidden, "{source}");
        }
    }
    // Before the fix the converter also ran on each comma.
    let errors = parse("a | 1, 65536 |").expect_err("overflow");
    assert_eq!(errors[0].byte_span(), 7..12);
    for invalid in ["a;||", "a|1,|", "a|,1|", "a b||", "a||x;"] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}

/// With `glr` this grammar uses the ambiguous parser, which keeps an extra
/// node around a list that can be empty.
#[test]
fn a_list_beside_ambiguous_syntax_keeps_its_elements_apart() {
    use adze_example::named_separators::ambiguous::{Program, parse, parse_document};
    for (source, words) in [
        ("1 |", &[][..]),
        ("1 | a", &["a"]),
        ("1 | a, b", &["a", "b"]),
        ("1 + 2 * 3 | a, b, c", &["a", "b", "c"]),
    ] {
        assert_eq!(parse(source).expect(source).words, words, "{source}");
        let document = parse_document(source).expect(source);
        let program = document.ast::<Program>().expect(source);
        assert_eq!(program.words, words, "{source}");
    }
}
