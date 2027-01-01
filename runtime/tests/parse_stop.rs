//! A caller can limit the time of a parse, or stop it from another thread.
#![cfg(feature = "pure-rust")]

use adze::errors::{ParseError, ParseErrorReason};
use adze::parse_stop::{StopCause, with_stop_flag, with_time_limit};
use adze_example::statements::grammar as statements;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(3600);

fn stopped<T>(result: Result<T, Vec<ParseError>>) -> Option<StopCause> {
    match result.err()?.as_slice() {
        [
            ParseError {
                reason: ParseErrorReason::Stopped(cause),
                start: 0,
                end: 0,
                expected,
            },
        ] if expected.is_empty() => Some(*cause),
        errors => panic!("{errors:?}"),
    }
}

fn is_parsed(source: &str) -> bool {
    stopped(statements::parse(source)).is_none()
        && stopped(statements::parse_document(source)).is_none()
}

#[test]
fn a_limit_that_is_over_stops_every_entry_point() {
    let source = "print 1;";
    let document = statements::parse_document(source).unwrap();
    let time = Some(StopCause::TimeLimit);
    with_time_limit(Duration::ZERO, || {
        assert_eq!(stopped(statements::parse(source)), time);
        assert_eq!(stopped(statements::parse_document(source)), time);
        let again = document.reparse(source, &[], Default::default());
        assert_eq!(stopped(again), time);
    });
    assert!(is_parsed(source));
    with_time_limit(LONG, || assert!(is_parsed(source)));
    // The clock cannot reach this, so it is no limit.
    with_time_limit(Duration::MAX, || assert!(is_parsed(source)));
}

#[test]
fn a_flag_stops_parses_while_it_is_set() {
    let flag = Arc::new(AtomicBool::new(false));
    with_stop_flag(&flag, || {
        assert!(is_parsed("print 1;"));
        flag.store(true, Ordering::Relaxed);
        let result = statements::parse("print 1;");
        let errors = result.unwrap_err();
        assert_eq!(
            errors[0].reason.to_string(),
            "parsing stopped because its stop flag was set"
        );
        assert!(!is_parsed("print 1;"));
        flag.store(false, Ordering::Relaxed);
        assert!(is_parsed("print 1;"));
        flag.store(true, Ordering::Relaxed);
    });
    assert!(is_parsed("print 1;"));
}

#[test]
fn limits_inside_each_other_all_count_and_end_with_their_closure() {
    let (on, off) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    let source = "print 1;";
    with_time_limit(Duration::ZERO, || {
        with_time_limit(LONG, || assert!(!is_parsed(source)));
        with_time_limit(Duration::MAX, || assert!(!is_parsed(source)));
        with_stop_flag(&off, || assert!(!is_parsed(source)));
    });
    with_stop_flag(&on, || {
        with_stop_flag(&off, || assert!(!is_parsed(source)));
        with_time_limit(LONG, || assert!(!is_parsed(source)));
        // A limit holds on its own thread only.
        std::thread::scope(|scope| scope.spawn(|| assert!(is_parsed(source))).join()).unwrap();
    });
    with_time_limit(LONG, || {
        let panicked = std::panic::catch_unwind(|| {
            with_stop_flag(&on, || with_time_limit(Duration::ZERO, || panic!("stop")))
        });
        assert!(panicked.is_err());
        assert!(is_parsed(source));
    });
    assert!(is_parsed(source));
}

#[test]
fn another_thread_stops_a_long_parse() {
    let source = "print 1 + 2;\n".repeat(200_000);
    let flag = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let parsing = {
        let (flag, started) = (Arc::clone(&flag), Arc::clone(&started));
        std::thread::spawn(move || {
            with_stop_flag(&flag, || {
                started.store(true, Ordering::Release);
                stopped(statements::parse_document(&source))
            })
        })
    };
    while !started.load(Ordering::Acquire) {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(5));
    flag.store(true, Ordering::Relaxed);
    assert_eq!(parsing.join().unwrap(), Some(StopCause::StopFlag));
}

#[test]
fn a_time_limit_ends_a_long_parse_on_the_way() {
    let source = "print 1 + 2;\n".repeat(200_000);
    let start = Instant::now();
    let result = with_time_limit(Duration::from_millis(20), || {
        statements::parse_document(&source)
    });
    assert_eq!(stopped(result), Some(StopCause::TimeLimit));
    assert!(start.elapsed() >= Duration::from_millis(20));
}

/// Stop at each place where an engine asks, and look at what comes after it.
#[cfg(all(feature = "runtime-e2e", feature = "serialization"))]
mod everywhere {
    use super::*;
    use adze::document::AdzeDocument;
    use adze::parse_stop::stop_after;

    type Document = Result<AdzeDocument, Vec<ParseError>>;

    fn show(document: &Document) -> String {
        document.as_ref().unwrap().to_json_string()
    }

    fn check(source: &str, parse: fn(&str) -> Document) {
        let whole = show(&parse(source));
        let mut questions = 0;
        loop {
            let (document, reached) = stop_after(questions, || parse(source));
            if !reached {
                assert_eq!(show(&document), whole, "{source:?}");
                break;
            }
            let cause = stopped(document);
            assert_eq!(
                cause,
                Some(StopCause::StopFlag),
                "{questions} in {source:?}"
            );
            assert_eq!(
                show(&parse(source)),
                whole,
                "after {questions} in {source:?}"
            );
            // Long searches ask the same questions again and again.
            questions += 1 + questions / 40;
        }
        assert!(questions > 1, "{source:?} never asks");
    }

    #[test]
    fn the_lr_engine_and_its_repairs() {
        for source in [
            "print 1;",
            "print 1 + 2; let a = 3;",
            "print 1 + ; let a = 3;",
            "print 1 let b = 2 print ? 4;",
            "let a = 1 + 2 +",
            "print 1;\n let ]] ]] = = 2;\n print 3;",
            "",
            "?",
        ] {
            check(source, statements::parse_document);
        }
        check(
            "a\n b\n",
            adze_example::scanned_outline::grammar::parse_document,
        );
        check(
            "a\n b c\n d",
            adze_example::scanned_outline::grammar::parse_document,
        );
    }

    #[cfg(feature = "glr")]
    #[test]
    fn the_glr_engine_and_its_repairs() {
        use adze_example::dangling_else::grammar as nested;
        use adze_example::native_failure_facts_1030::grammar as sums;
        for source in ["1", "1+1+1+1", "1+1++1", "1+", "+", "1 1 1", "1+?+1"] {
            check(source, sums::parse_document);
        }
        for source in [
            "if a then if b then other else other",
            "if a then if then other else other",
            "if a then if b then other else",
            "if if a then other other ] else other",
        ] {
            check(source, nested::parse_document);
        }
    }

    #[test]
    fn typed_values() {
        let source = "print 1 + 2; let a = 3;";
        let whole = statements::parse(source).unwrap();
        for questions in 0.. {
            let (value, reached) = stop_after(questions, || statements::parse(source));
            if !reached {
                assert_eq!(value.unwrap(), whole);
                break;
            }
            assert_eq!(stopped(value), Some(StopCause::StopFlag));
            assert_eq!(statements::parse(source).unwrap(), whole);
        }
    }
}
