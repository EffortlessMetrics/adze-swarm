//! A caller with enough stack can raise the depth limit of typed values.
#![cfg(feature = "pure-rust")]

use adze::errors::{ParseError, ParseErrorReason};
use adze::extract_budget::{TYPED_EXTRACTION_DEPTH_LIMIT, with_depth_limit};
use adze_example::typed_ast_contract::grammar::{self as arithmetic, Expr};

/// A sum of `terms` ones. Its value nests `terms - 1` levels.
fn sum(terms: usize) -> String {
    vec!["1"; terms].join(" + ")
}

/// AddressSanitizer makes stack frames larger, so its CI job sets a scale.
fn stack_scale() -> usize {
    std::env::var("ADZE_TEST_STACK_SCALE").map_or(1, |scale| scale.parse().unwrap())
}

fn assert_refused<T: std::fmt::Debug>(result: Result<T, Vec<ParseError>>, limit: usize) {
    let errors = result.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(
        matches!(
            errors[0].reason,
            ParseErrorReason::RecursionLimit { depth, limit: reported }
                if reported == limit && depth == limit + 1
        ),
        "{errors:?}"
    );
}

#[test]
fn a_raised_limit_accepts_a_long_sum_on_a_large_stack() {
    const TERMS: usize = 20_000;
    std::thread::Builder::new()
        .stack_size(TERMS * 2048 * stack_scale())
        .spawn(|| {
            let source = sum(TERMS);
            let document = arithmetic::parse_document(&source).unwrap();
            let (value, projected) = with_depth_limit(TERMS - 1, || {
                (
                    arithmetic::parse(&source).unwrap(),
                    document.ast::<Expr>().unwrap(),
                )
            });
            let mut inner = &value;
            for _ in 1..TERMS {
                let Expr::Add(left, (), right) = inner else {
                    panic!("expected a sum");
                };
                assert!(matches!(right.as_ref(), Expr::Number(1)));
                inner = left;
            }
            assert!(matches!(inner, Expr::Number(1)));
            // The documented stack size also covers the derived traits.
            assert!(value == projected);
            assert_eq!(format!("{value:?}").matches("Add(").count(), TERMS - 1);

            with_depth_limit(TERMS - 2, || {
                assert_refused(arithmetic::parse(&source), TERMS - 2);
                assert_refused(document.ast::<Expr>(), TERMS - 2);
            });
            assert_refused(arithmetic::parse(&source), TYPED_EXTRACTION_DEPTH_LIMIT);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn the_limit_can_be_lowered_and_nested() {
    let source = sum(10);
    with_depth_limit(5, || {
        assert_refused(arithmetic::parse(&source), 5);
        with_depth_limit(9, || assert!(arithmetic::parse(&source).is_ok()));
        assert_refused(arithmetic::parse(&source), 5);
    });
    assert!(arithmetic::parse(&source).is_ok());
    with_depth_limit(0, || {
        assert!(arithmetic::parse("1").is_ok());
        assert_refused(arithmetic::parse("1 + 1"), 0);
    });
}

#[test]
fn a_panic_restores_the_limit_and_other_threads_keep_theirs() {
    let source = sum(10);
    let outcome = std::panic::catch_unwind(|| {
        with_depth_limit(5, || {
            std::thread::scope(|scope| {
                let other = scope.spawn(|| arithmetic::parse(&source).is_ok());
                assert!(other.join().unwrap());
            });
            assert_refused(arithmetic::parse(&source), 5);
            panic!("leave the closure early");
        })
    });
    assert!(outcome.is_err());
    assert!(arithmetic::parse(&source).is_ok());
}
