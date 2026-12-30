//! Generated parsers keep decoded tables between calls. Later calls, other
//! threads, other languages and changed identities must not affect a result.
#![cfg(feature = "pure-rust")]

use adze::__private::parse_document_with_identity;
use adze::errors::ParseErrorReason;
use adze::generated_identity::NativeIdentityError;
use adze_example::{
    csv_list::streaming as csv, dangling_else::grammar as conditional,
    repetitions::grammar as list, typed_ast_contract::grammar as arithmetic,
};

/// Everything four grammars, two of them ambiguous, report for good and bad
/// input.
fn results() -> Vec<String> {
    let mut results = Vec::new();
    for source in ["1+2+3", "1+", ""] {
        results.push(format!("{:?}", arithmetic::parse(source)));
        let document = arithmetic::parse_document(source).unwrap();
        results.push(format!("{document:?}"));
    }
    for source in ["4, 17, 2", "4,, 2"] {
        results.push(format!("{:?}", list::parse(source).map(|_| ())));
        results.push(format!("{:?}", list::parse_document(source).unwrap()));
    }
    for source in ["a, b", "a, b,", ", a", "@"] {
        results.push(format!("{:?}", csv::parse(source).map(|_| ())));
        results.push(format!("{:?}", csv::parse_document(source).unwrap()));
    }
    for source in [
        "if a then if b then other else other",
        "if a then",
        "then",
        "",
    ] {
        results.push(format!("{:?}", conditional::parse(source)));
        let document = conditional::parse_document(source).unwrap();
        results.push(format!("{document:?}"));
    }
    results
}

#[test]
fn test_first_and_later_calls_agree_on_every_thread() {
    let start = std::sync::Barrier::new(8);
    let all = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    [results(), results()]
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(all.len(), 16);
    for later in &all[1..] {
        assert_eq!(later, &all[0]);
    }
}

#[test]
fn test_an_accepted_identity_does_not_vouch_for_a_changed_one() {
    let language = arithmetic::language();
    let good = arithmetic::START_IDENTITY;
    let parse = |identity: &_| parse_document_with_identity("1+2", language, Some(identity), "sum");
    parse(&good).unwrap();

    let mut wrong_start = good;
    wrong_start.document_start = u16::MAX;
    let mut wrong_symbols = good;
    wrong_symbols.public_symbols = &good.public_symbols[1..];
    let mut wrong_language = good;
    wrong_language.language = list::language();
    for (identity, expected) in [
        (
            wrong_start,
            NativeIdentityError::InvalidStart {
                role: "document",
                symbol: u16::MAX,
            },
        ),
        (wrong_symbols, NativeIdentityError::InvalidPublicMap),
        (wrong_language, NativeIdentityError::LanguageMismatch),
    ] {
        for _ in 0..2 {
            let errors = parse(&identity).unwrap_err();
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::InvalidLanguageIdentity(error) if *error == expected),
                "{errors:?}"
            );
        }
    }
    parse(&good).unwrap();
}
