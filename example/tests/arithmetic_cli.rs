//! Keep the first run and shell pipelines usable with the actual binary.
#![cfg(feature = "pure-rust")]

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str], input: impl AsRef<[u8]>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_adze-example"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_ref())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn test_pipe_emits_one_tree_per_expression_without_a_prompt() {
    let output = run(&[], "  42  \r\n\n10 - 2 * 3\n5");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "Number(42)",
            "Sub(Number(10), (), Mul(Number(2), (), Number(3)))",
            "Number(5)"
        ]
    );
}

#[test]
fn test_pipe_reports_errors_and_continues_with_a_fresh_parser() {
    for input in ["1 -", "1 + 2", "2147483648", "2 * λ", "🙂"] {
        let output = run(&[], format!("{input}\n17\n"));
        assert_eq!(output.status.code(), Some(1), "{input:?}: {output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            "Number(17)"
        );
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("error") && error.contains(input), "{error}");
        assert!(!error.contains(['\x1b']), "{error}");
        assert!(!error.contains("panicked"), "{error}");
    }
}

#[test]
fn test_precedence_and_whitespace_examples_are_opt_in() {
    let output = run(&["--demo"], "");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("Sub(Number(1), (), Mul(Number(2), (), Number(3)))"),
        "{text}"
    );
    assert!(text.contains("Sub(Sub(Number(1), (), Number(2)), (), Number(3))"));
    assert!(text.contains("  42"));
    assert!(!text.contains("Err") && !text.contains("C parser"));
    let empty = run(&[], "");
    assert_eq!(empty.status.code(), Some(0));
    assert!(empty.stdout.is_empty() && empty.stderr.is_empty());
}

#[test]
fn test_error_offsets_keep_leading_spaces_and_exclude_line_endings() {
    let output = run(&[], "  2147483648\r\n");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("conversion") && error.contains("bytes 2..12"),
        "{error}"
    );
}

#[test]
fn test_usage_and_invalid_options() {
    for args in [vec!["--help"], vec!["-h"]] {
        let output = run(&args, "");
        assert!(output.status.success() && output.stderr.is_empty());
        assert!(String::from_utf8(output.stdout).unwrap().contains("--demo"));
    }
    for args in [vec!["--unknown"], vec!["--demo", "extra"]] {
        let output = run(&args, "");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr).unwrap().contains("Usage"));
    }
}

#[test]
fn test_invalid_utf8_reports_the_bad_bytes_and_keeps_later_lines() {
    let output = run(&[], b"1\n  \xff\n2\r\n42 \xe2\x82\r\n3\n\xf0\x9f");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["Number(1)", "Number(2)", "Number(3)"]
    );
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        errors.lines().collect::<Vec<_>>(),
        [
            "error: invalid UTF-8 at bytes 2..3",
            "error: invalid UTF-8 at bytes 3..5",
            "error: invalid UTF-8 at bytes 0..2",
        ]
    );
}

#[test]
fn test_only_one_line_ending_is_removed() {
    let output = run(&[], b"1 -\r\r\n");
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("bytes 4..4"), "{error}");
}
