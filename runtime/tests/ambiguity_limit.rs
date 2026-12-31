//! A caller can lower the limit on ambiguity for text that it does not trust.
#![cfg(all(feature = "glr", feature = "pure-rust"))]

use adze::ambiguity_budget::with_ambiguity_limit;
use adze::document::ParseOutcome;
use adze::errors::ParseErrorReason;
use adze_example::native_failure_facts_1030::grammar as ambiguous;
use adze_example::typed_ast_contract::grammar as arithmetic;

/// A sum with one tree for each way to group its operands.
fn sum(operands: usize) -> String {
    vec!["1"; operands].join("+")
}

fn refused_at(source: &str) -> Option<usize> {
    let errors = ambiguous::parse(source).err()?;
    match errors.as_slice() {
        [error] => match error.reason {
            ParseErrorReason::GlrStackLimit { limit } => Some(limit),
            _ => panic!("{errors:?}"),
        },
        _ => panic!("{errors:?}"),
    }
}

#[test]
fn a_lower_limit_refuses_only_input_that_needs_more() {
    let source = sum(30);
    let value = ambiguous::parse(&source).unwrap();
    with_ambiguity_limit(100, || {
        assert_eq!(refused_at(&source), Some(100));
        let document = ambiguous::parse_document(&source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Failed);
        assert_eq!(document.diagnostics().len(), 1);
        // Input within the limit is unaffected.
        assert_eq!(refused_at("1+1"), None);
    });
    // A sufficient limit changes neither the value nor the summary.
    let document = ambiguous::parse_document(&source).unwrap();
    with_ambiguity_limit(100_000, || {
        assert_eq!(ambiguous::parse(&source).unwrap(), value);
        let limited = ambiguous::parse_document(&source).unwrap();
        assert_eq!(limited.ambiguities(), document.ambiguities());
        assert_eq!(limited.outcome(), ParseOutcome::Complete);
    });
}

#[test]
fn a_limit_of_zero_accepts_input_with_one_reading() {
    with_ambiguity_limit(0, || {
        assert_eq!(refused_at("1"), None);
        assert_eq!(refused_at(&sum(3)), Some(0));
        // A grammar without conflicts never uses the allowance.
        assert!(arithmetic::parse(&vec!["1"; 200].join(" + ")).is_ok());
    });
}

#[test]
fn the_limit_holds_for_long_input_and_ends_with_the_closure() {
    // Input over 1,024 tokens raises the built-in limit, not this one.
    let long = format!("{}+{}", vec!["1"; 40].join("+"), sum(600));
    let source = sum(30);
    with_ambiguity_limit(5_000, || {
        assert_eq!(refused_at(&long), Some(5_000));
        with_ambiguity_limit(100, || assert_eq!(refused_at(&source), Some(100)));
        let panicked = std::panic::catch_unwind(|| with_ambiguity_limit(1, || panic!("stop")));
        assert!(panicked.is_err());
        assert_eq!(refused_at(&source), None);
        // Another thread keeps the built-in limit.
        let other = std::thread::scope(|scope| scope.spawn(|| refused_at(&long)).join());
        assert!(other.unwrap().is_some_and(|limit| limit >= 1 << 20));
    });
    assert_eq!(refused_at(&source), None);
}

#[test]
fn an_inner_limit_cannot_lift_the_one_around_it() {
    let source = sum(30);
    with_ambiguity_limit(100, || {
        // A library may set a limit of its own.
        with_ambiguity_limit(100_000, || assert_eq!(refused_at(&source), Some(100)));
        assert_eq!(refused_at(&source), Some(100));
    });
}
