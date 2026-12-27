//! A separator declared as a grammar type is not an element of its list (#876).

use adze_example::named_separators::grammar::{Lists, parse, parse_document};

#[test]
fn named_separators_are_not_list_elements() {
    for (source, words, numbers) in [
        ("a|", &["a"][..], &[][..]),
        ("a; b / c | 1, 65535, 3", &["a", "b", "c"], &[1, 65535, 3]),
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
        }
    }
    // Before the fix the converter also ran on each comma.
    let errors = parse("a | 1, 65536").expect_err("overflow");
    assert_eq!(errors[0].byte_span(), 7..12);
    for invalid in ["a;|", "a|1,", "a|,1", "a b|"] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}
