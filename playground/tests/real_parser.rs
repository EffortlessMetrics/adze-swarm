//! Exercise the shipped prototype binary, including its exit status and streams.
use adze_playground::{PlaygroundSession, TestCase};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_adze-playground"))
}

#[test]
fn custom_grammar_never_silently_selects_the_bundled_parser() {
    let output = binary()
        .args([
            "test",
            "--grammar",
            "missing.rs",
            "--tests",
            "missing.json",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("adze parse"), "{error}");
}

#[test]
fn interactive_session_parses_a_valid_expression_and_a_failure() {
    let mut process = binary()
        .arg("cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(b"parse 1 + 2 * 3\nparse 1 + @\nparse 1 +  \r\nparse 2147483648\r\n")
        .unwrap();
    let output = process.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains("Add(Number(1), (), Mul(Number(2), (), Number(3)))"),
        "{text}"
    );
    assert!(text.contains("bytes 4..5"), "{text}");
    assert!(text.contains("bytes 5..5"), "{text}");
    assert!(
        text.contains("Syntax complete, but value extraction failed"),
        "{text}"
    );
    assert!(text.contains("Goodbye!"), "{text}");
}

fn check_cases(body: &str) -> std::process::Output {
    let dir = tempfile::tempdir().unwrap();
    let suite = dir.path().join("cases with spaces.json");
    std::fs::write(&suite, body).unwrap();
    binary()
        .args(["test", "--format", "json", "--tests"])
        .arg(suite)
        .output()
        .unwrap()
}

#[test]
fn generated_document_and_typed_value_agree_on_order_and_precedence() {
    let result = PlaygroundSession::arithmetic().parse("1 + 2 * 3").unwrap();
    assert!(result.success && !result.unavailable);
    assert!(result.errors.is_empty());
    assert_eq!(
        result.tree.as_deref(),
        Some(
            r#"(source_file (Expr (Expr_Add (Expr (/\d+/)) (Expr (Expr_Mul (Expr (/\d+/)) (Expr (/\d+/)))))))"#
        )
    );
    let inspection = result.inspection.unwrap();
    assert_eq!(inspection.grammar, "downstream_arithmetic");
    assert_eq!(inspection.outcome, "complete");
    assert_eq!(
        inspection.typed.as_deref(),
        Some("Add(Number(1), (), Mul(Number(2), (), Number(3)))")
    );
    let operations: Vec<_> = inspection
        .nodes
        .iter()
        .filter_map(|node| {
            node.kind
                .as_deref()
                .filter(|k| matches!(*k, "Expr_Add" | "Expr_Mul"))
                .map(|kind| (kind, node.start..node.end))
        })
        .collect();
    assert_eq!(operations, [("Expr_Add", 0..9), ("Expr_Mul", 4..9)]);
    assert!(result.timing.total_ms.unwrap().is_finite());
    assert!(result.timing.lexing_ms.is_none() && result.timing.parsing_ms.is_none());
}

#[test]
fn diagnostics_distinguish_utf8_eof_and_value_errors() {
    let parser = PlaygroundSession::arithmetic();
    for (input, outcome, offset, length, line, column) in [
        ("1 +\n🍋", "recovered", 4, 4, 2, 1),
        ("1+\r🍋", "recovered", 3, 4, 1, 4),
        ("1+\r2147483648", "complete", 3, 10, 1, 4),
        ("1+\r\n🍋", "recovered", 4, 4, 2, 1),
        ("1+\r\n2147483648", "complete", 4, 10, 2, 1),
        ("1 +", "recovered", 3, 0, 1, 4),
        ("", "failed", 0, 0, 1, 1),
        ("2 + 2147483648", "complete", 4, 10, 1, 5),
    ] {
        let result = parser.parse(input).unwrap();
        assert!(!result.success && !result.unavailable, "{input}");
        let inspection = result.inspection.unwrap();
        assert_eq!(inspection.outcome, outcome, "{input:?}");
        assert!(inspection.typed.is_none());
        assert!(!inspection.nodes.is_empty());
        let error = &result.errors[0];
        assert_eq!(
            (error.offset, error.length, error.line, error.column),
            (offset, length, line, column)
        );
        if outcome == "complete" {
            assert!(error.message.contains("conversion"), "{error:?}");
        }
    }
}

#[test]
fn test_command_compares_expectations_and_keeps_stdout_machine_readable() {
    let mut cases = json!([
        {"name":"sum", "input":"1+2", "should_pass":true},
        {"name":"unfinished", "input":"1+", "should_pass":false}
    ]);
    let output = check_cases(&cases.to_string());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reports: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().all(|row| row["passed"] == true));
    assert_eq!(reports[1]["result"]["success"], false);

    cases[0]["expected_tree"] = json!("(wrong)");
    cases[1]["should_pass"] = json!(true);
    let output = check_cases(&cases.to_string());
    assert!(!output.status.success());
    let reports: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().all(|row| row["passed"] == false));
    assert!(String::from_utf8_lossy(&output.stderr).contains("2 playground test(s) failed"));
}

#[test]
fn test_command_refuses_missing_empty_or_malformed_suites() {
    let missing = binary()
        .args(["test", "--tests", "missing-suite.json"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    for suite in [
        "[]",
        "oops",
        "[{}]",
        r#"[{"name":"","input":"1","should_pass":true}]"#,
        r#"[{"name":"one","input":"1","should_pass":true,"expected_tre":"(typo)"}]"#,
        r#"[{"name":"one\ntwo","input":"1","should_pass":true}]"#,
    ] {
        let output = check_cases(suite);
        assert!(!output.status.success(), "{suite}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn importing_sessions_is_atomic_and_checks_the_grammar() {
    let mut session = PlaygroundSession::arithmetic();
    session
        .import(r#"[{"name":"one","input":"1","should_pass":true}]"#)
        .unwrap();
    let saved = session.export().unwrap();
    let mut copy = PlaygroundSession::arithmetic();
    copy.import(&saved).unwrap();
    assert_eq!(copy.export().unwrap(), saved);
    assert!(
        session
            .import(&saved.replace("downstream_arithmetic", "unrelated"))
            .is_err()
    );
    assert!(session.import(r#"[{"name":"dup","input":"1","should_pass":true},{"name":"dup","input":"2","should_pass":true}]"#).is_err());
    assert_eq!(session.export().unwrap(), saved);
}

#[test]
fn a_resource_refusal_never_counts_as_a_negative_test_pass() {
    let mut session = PlaygroundSession::arithmetic();
    let allowed = format!(
        "{}1",
        "1+".repeat(adze_playground::arithmetic::MAX_OPERATORS)
    );
    assert!(session.parse(&allowed).unwrap().success);
    for input in [
        format!("{allowed}+1"),
        " ".repeat(adze_playground::arithmetic::MAX_INPUT_BYTES + 1),
    ] {
        let case = TestCase {
            name: "too long".to_string(),
            input,
            should_pass: false,
            expected_tree: None,
            tags: vec![],
        };
        assert!(session.try_add_test_case(case.clone()).is_err());
        session.add_test_case(case);
    }
    for (case, result) in session.run_tests() {
        assert!(result.unavailable);
        assert!(!result.satisfies(&case));
        assert!(result.timing.total_ms.is_none());
    }
}

#[test]
fn documented_json_suite_replays_three_distinct_outcomes() {
    let suite = include_str!("../README.md")
        .split_once("```json")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let output = check_cases(suite);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reports: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reports.len(), 3);
    assert!(reports.iter().all(|report| report["passed"] == true));
    assert_eq!(
        reports[0]["result"]["inspection"]["typed"],
        "Add(Number(1), (), Mul(Number(2), (), Number(3)))"
    );
    assert_eq!(reports[1]["result"]["inspection"]["outcome"], "recovered");
    assert_eq!(reports[1]["result"]["success"], false);
    assert_eq!(reports[2]["result"]["inspection"]["outcome"], "complete");
    assert_eq!(reports[2]["result"]["success"], false);
}

#[test]
fn an_ir_session_cannot_claim_to_have_initialized_a_generated_parser() {
    let mut session = PlaygroundSession::new(adze_ir::Grammar::default());
    assert!(
        session
            .initialize()
            .unwrap_err()
            .to_string()
            .contains("backend unavailable")
    );
    PlaygroundSession::arithmetic().initialize().unwrap();

    let output = binary()
        .args(["analyze", "--grammar", "custom.rs"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("adze check"));
}

#[test]
fn a_valid_prefix_followed_by_unexpected_input_is_recovered_but_fails() {
    let input = "1 + 2 3";
    let result = PlaygroundSession::arithmetic().parse(input).unwrap();
    let inspection = result.inspection.unwrap();
    assert_eq!(inspection.outcome, "recovered");
    assert!(inspection.typed.is_none());
    assert!(!result.success && !result.unavailable);
    assert_eq!((result.errors[0].offset, result.errors[0].length), (6, 1));
    assert!(inspection.nodes.iter().any(|n| n.error));
}

#[test]
fn limits_apply_to_both_loaded_and_interactive_suites() {
    let cases: Vec<_> = (0..=adze_playground::MAX_TESTS)
        .map(|n| TestCase {
            name: n.to_string(),
            input: n.to_string(),
            should_pass: true,
            expected_tree: None,
            tags: vec![],
        })
        .collect();
    let mut session = PlaygroundSession::arithmetic();
    session
        .import(&serde_json::to_string(&cases[1..]).unwrap())
        .unwrap();
    let saved = session.export().unwrap();
    assert!(session.try_add_test_case(cases[0].clone()).is_err());
    assert!(
        session
            .import(&serde_json::to_string(&cases).unwrap())
            .is_err()
    );
    assert_eq!(session.export().unwrap(), saved);
}
