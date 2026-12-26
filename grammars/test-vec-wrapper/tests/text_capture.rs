//! A pattern with the legacy text-capture flag must still compile and
//! extract the actual spelling. These assertions do not skip failed parses.
use test_vec_wrapper::grammar::{self, TestModule};

fn values(module: &TestModule) -> Vec<&str> {
    module
        .statements
        .iter()
        .map(|item| item.value.as_str())
        .collect()
}

#[test]
fn pattern_text_capture_preserves_the_matched_source() {
    for (input, expected) in [
        ("", vec![]),
        ("007", vec!["007"]),
        ("1 002 300", vec!["1", "002", "300"]),
    ] {
        let result = grammar::parse(input).unwrap();
        assert_eq!(values(&result), expected);
        let document = grammar::parse_document(input).unwrap();
        assert_eq!(document.outcome(), adze::document::ParseOutcome::Complete);
        assert_eq!(document.source_bytes(), input.as_bytes());
        let projected = document.ast::<TestModule>().unwrap();
        assert_eq!(values(&projected), expected);
    }
}

#[test]
fn legacy_capture_never_accepts_a_valid_prefix() {
    for tail in ["@", "\0", "λ", "🦀"] {
        let input = format!("007{tail}");
        let Err(errors) = grammar::parse(&input) else {
            panic!("accepted {input:?}")
        };
        assert_eq!(errors[0].byte_span(), 3..input.len());
        let document = grammar::parse_document(&input).unwrap();
        assert_ne!(document.outcome(), adze::document::ParseOutcome::Complete);
        assert_eq!(document.diagnostics()[0].byte_span(), 3..input.len());
        assert!(document.ast::<TestModule>().is_err());
        assert_eq!(values(&grammar::parse("042").unwrap()), ["042"]);
    }
}
