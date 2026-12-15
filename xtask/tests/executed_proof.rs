//! Focused falsifiers for #1058 executed proof selection.
//! Uses a tiny fixture crate built by Cargo itself; selection comes from
//! the compiled harness listing, never source scanning.

use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::OnceLock;
use xtask::executed_proof::{ProofError, ProofSpec, run_executed_proof};

fn fixture() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("adze executed proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"proof-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\nspecial = []\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/lib.rs"),
            r#"
pub fn test_helper_lookalike() {}

#[cfg(test)]
mod alpha {
    #[test]
    fn real_canary() { assert_eq!(2 + 2, 4); }

    #[test]
    #[ignore = "fixture ignored canary"]
    fn ignored_canary() {}

    #[test]
    fn failing_canary() { println!("test result: fixture diagnostic"); panic!("fixture failure"); }

    #[test]
    #[should_panic]
    fn panicking_canary() { panic!("expected panic"); }

    #[cfg(feature = "special")]
    #[test]
    fn cfg_gated_canary() {}
}
"#,
        )
        .unwrap();
        dir
    })
}

fn spec(command: String, out_name: &str) -> ProofSpec {
    ProofSpec {
        root: fixture().clone(),
        command,
        raw_output_path: fixture().join("target").join(out_name),
        include_ignored: false,
    }
}

fn manifest_command(tail: &str) -> String {
    format!(
        r#"cargo test --manifest-path "{}" {tail}"#,
        fixture().join("Cargo.toml").display()
    )
}

#[test]
fn positive_real_selection_executes_and_receipt_binds_identity() {
    let cmd = manifest_command("alpha::real_canary -- --exact");
    let receipt = run_executed_proof(&spec(cmd, "positive.txt")).expect("real canary must pass");
    assert_eq!(receipt.selected_test_ids, vec!["alpha::real_canary"]);
    assert_eq!(receipt.counts.selected, 1);
    assert_eq!(receipt.counts.executed, 1);
    assert_eq!(receipt.counts.passed, 1);
    assert_eq!(receipt.counts.failed, 0);
    assert_eq!(receipt.child_exit_code, Some(0));
    assert!(!receipt.executables.is_empty() && !receipt.executables[0].digest.is_empty());
    assert!(!receipt.toolchain.is_empty() && !receipt.source_tree.is_empty());
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    receipt.validate_against_output(&raw).unwrap();
    // Relabeling for a different feature tuple must not match.
    let mut other = receipt.clone();
    other.features.push("special".into());
    assert!(!receipt.matches_identity(&other));
}

#[test]
fn nocapture_is_forwarded_and_does_not_change_selection() {
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact --nocapture"),
        "nocapture.txt",
    ))
    .expect("--nocapture must be accepted as display-only");
    assert_eq!(receipt.selected_test_ids, vec!["alpha::real_canary"]);
    assert_eq!(receipt.counts.executed, 1);
    assert_eq!(receipt.counts.passed, 1);
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    assert!(raw.contains("--nocapture"), "{raw}");
    receipt.validate_against_output(&raw).unwrap();
}

#[test]
fn nocapture_before_separator_is_rejected_not_dropped() {
    // `--nocapture` is only a harness passthrough after `--`; in Cargo
    // position it must be rejected, never silently ignored.
    let err = run_executed_proof(&spec(
        manifest_command("alpha::real_canary --nocapture"),
        "nocapture-misplaced.txt",
    ))
    .expect_err("misplaced --nocapture must be rejected");
    assert!(matches!(err, ProofError::UnsupportedFlag(_)), "{err}");
}

#[test]
fn nocapture_does_not_smuggle_other_harness_flags() {
    let err = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --nocapture --show-output"),
        "nocapture-smuggle.txt",
    ))
    .expect_err("unknown harness flag after --nocapture must be rejected");
    assert!(
        matches!(&err, ProofError::UnsupportedFlag(flag) if flag == "--show-output"),
        "{err}"
    );
}

#[test]
fn test_retained_output_cannot_overwrite_existing_evidence() {
    let spec = spec(
        manifest_command("alpha::real_canary -- --exact"),
        "occupied-output.txt",
    );
    std::fs::create_dir_all(spec.raw_output_path.parent().unwrap()).unwrap();
    let prior = b"older attempt or externally supplied ledger";
    std::fs::write(&spec.raw_output_path, prior).unwrap();
    let err = run_executed_proof(&spec).expect_err("raw log destination is already in use");
    assert!(matches!(err, ProofError::Io(_)), "{err}");
    assert_eq!(std::fs::read(&spec.raw_output_path).unwrap(), prior);
}

#[test]
fn helper_function_resembling_test_is_not_selected() {
    let err = run_executed_proof(&spec(
        manifest_command("test_helper_lookalike -- --exact"),
        "helper.txt",
    ))
    .expect_err("helper fn is not a compiled test");
    assert!(matches!(err, ProofError::ZeroSelection(_)), "{err}");
}

#[test]
fn wrong_module_path_is_rejected_while_correct_id_runs() {
    let err = run_executed_proof(&spec(
        manifest_command("wrong_module::real_canary -- --exact"),
        "wrong.txt",
    ))
    .expect_err("wrong module must select zero");
    assert!(matches!(err, ProofError::ZeroSelection(_)), "{err}");
}

#[test]
fn nonexistent_package_wide_filter_is_rejected() {
    // No --test/--lib: package-wide filters are enumerated over every
    // compiled executable, not skipped.
    let err = run_executed_proof(&spec(
        manifest_command("audit_no_such_test_9ef921 -- --exact"),
        "package-wide.txt",
    ))
    .expect_err("nonexistent package-wide filter must be rejected");
    assert!(matches!(err, ProofError::ZeroSelection(_)), "{err}");
}

#[test]
fn cfg_disabled_target_is_zero_without_feature() {
    let err = run_executed_proof(&spec(
        manifest_command("alpha::cfg_gated_canary -- --exact"),
        "cfg.txt",
    ))
    .expect_err("cfg-disabled test must select zero");
    assert!(matches!(err, ProofError::ZeroSelection(_)), "{err}");
}

#[test]
fn manifest_selected_undeclared_feature_is_rejected() {
    let err = run_executed_proof(&spec(
        manifest_command("--features audit_missing_feature alpha::real_canary -- --exact"),
        "feature.txt",
    ))
    .expect_err("undeclared manifest feature must be rejected");
    assert!(matches!(err, ProofError::UndeclaredFeature(_)), "{err}");
}

#[test]
fn ignored_only_selection_is_rejected() {
    let err = run_executed_proof(&spec(
        manifest_command("alpha::ignored_canary -- --exact"),
        "ignored.txt",
    ))
    .expect_err("ignored-only must not count as executed proof");
    assert!(matches!(err, ProofError::IgnoredOnly(_)), "{err}");
}

#[test]
fn failing_child_is_not_hidden_by_successful_wrapper() {
    let err = run_executed_proof(&spec(
        manifest_command("alpha::failing_canary -- --exact"),
        "failing.txt",
    ))
    .expect_err("failing child must fail proof");
    assert!(
        matches!(err, ProofError::ChildFailed { code: Some(code), .. } if code != 0),
        "{err}"
    );
    let retained = std::fs::read_to_string(fixture().join("target/failing.txt")).unwrap();
    assert!(retained.contains("test result: fixture diagnostic"));

    // A receipt claiming exit 0 while raw output records a failure is
    // rejected on re-validation (the wrapper-success case).
    let ok = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact"),
        "wrapper.txt",
    ))
    .unwrap();
    let raw = std::fs::read_to_string(&ok.raw_output_ref).unwrap();
    let terminal = raw
        .lines()
        .find(|line| line.starts_with("test result: ok."))
        .expect("real canary must emit a passing terminal row");
    let failed = raw.replacen(
        terminal,
        "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
        1,
    );
    let truncated = raw.replacen(terminal, "", 1);

    // Rebind each edited fixture so a digest mismatch cannot hide a
    // regression in terminal validation. The real digest-negative case is
    // exercised separately with a different actual passing harness log.
    let mut rebound = ok.clone();
    rebound.raw_output_sha256 = format!("{:x}", Sha256::digest(failed.as_bytes()));
    let err = rebound
        .validate_against_output(&failed)
        .expect_err("the failing row must disagree with the original passing counters");
    assert!(
        matches!(&err, ProofError::InconsistentReceipt(reason)
            if reason == "receipt counts do not match raw output"),
        "{err}"
    );

    // Even with consistent receipt counters, exit 0 cannot hide a failed row.
    rebound.counts.passed = 0;
    rebound.counts.failed = 1;
    let err = rebound
        .validate_against_output(&failed)
        .expect_err("consistent counts must not turn wrapper success into test success");
    assert!(
        matches!(&err, ProofError::ChildFailed { code: Some(0), detail }
            if detail == "1 failed in raw output"),
        "{err}"
    );

    let mut rebound = ok;
    rebound.raw_output_sha256 = format!("{:x}", Sha256::digest(truncated.as_bytes()));
    let err = rebound
        .validate_against_output(&truncated)
        .expect_err("removing the only terminal row must fail validation");
    assert!(
        matches!(&err, ProofError::InconsistentReceipt(reason)
            if reason == "missing/truncated terminal test result"),
        "{err}"
    );
}

#[test]
fn terminal_result_requires_consistent_status_and_complete_numeric_counts() {
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact"),
        "strict-terminal.txt",
    ))
    .unwrap();
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    for (from, to, diagnostic) in [
        (
            "test result: ok.",
            "test result: FAILED.",
            "terminal status disagrees",
        ),
        ("0 failed; ", "", "malformed terminal test result"),
        ("0 ignored;", "x ignored;", "malformed terminal test result"),
    ] {
        let changed = raw.replacen(from, to, 1);
        assert_ne!(changed, raw);
        let mut control = receipt.clone();
        control.raw_output_sha256 = format!("{:x}", Sha256::digest(changed.as_bytes()));
        control.runs.as_mut().unwrap()[0].output_bytes = changed.len();
        let err = control.validate_against_output(&changed).unwrap_err();
        assert!(
            matches!(err, ProofError::InconsistentReceipt(ref s) if s.contains(diagnostic)),
            "{err}"
        );
    }
}

#[test]
fn bin_flag_is_rejected_even_when_lib_test_would_pass() {
    // Probe regression: `--bin` used to be silently dropped, so a command
    // Cargo would have scoped to a binary was "proven" as a lib test.
    let err = run_executed_proof(&spec(
        manifest_command("--bin proof-fixture --lib alpha::real_canary -- --exact"),
        "bin-flag.txt",
    ))
    .expect_err("--bin must be rejected, not dropped");
    assert!(matches!(err, ProofError::UnsupportedFlag(_)), "{err}");
    assert!(err.to_string().contains("--bin"), "{err}");
}

#[test]
fn unsupported_cargo_flags_are_rejected_not_dropped() {
    for flag in [
        "--bins",
        "--tests",
        "--examples",
        "--example demo",
        "--benches",
        "--bench demo",
        "--all-targets",
        "--release",
        "--all-features",
        "--no-default-features",
        "--workspace",
        "--offline",
        "--bin=proof-fixture",
        "--unknown-flag",
        "--unknown-flag=value",
        "-q",
    ] {
        let err = run_executed_proof(&spec(
            manifest_command(&format!("{flag} alpha::real_canary -- --exact")),
            "unsupported-flag.txt",
        ))
        .expect_err(&format!("{flag} must be rejected, not dropped"));
        assert!(
            matches!(err, ProofError::UnsupportedFlag(_)),
            "{flag}: {err}"
        );
    }
    // Unknown harness flags after `--` are likewise not dropped.
    let err = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --ignored"),
        "unsupported-harness-flag.txt",
    ))
    .expect_err("--ignored harness flag must be rejected, not dropped");
    assert!(matches!(err, ProofError::UnsupportedFlag(_)), "{err}");
}

#[test]
fn all_features_is_rejected_so_cfg_selection_is_explicit() {
    // `--all-features` used to be dropped: the cfg-gated test was then
    // silently absent (ZeroSelection) or the receipt understated features.
    // Now it must fail explicitly; callers use `--features special`.
    let err = run_executed_proof(&spec(
        manifest_command("--all-features alpha::cfg_gated_canary -- --exact"),
        "all-features.txt",
    ))
    .expect_err("--all-features must be rejected, not dropped");
    assert!(matches!(err, ProofError::UnsupportedFlag(_)), "{err}");
    assert!(err.to_string().contains("--all-features"), "{err}");
}

#[test]
fn cfg_gated_test_runs_with_explicit_feature() {
    let receipt = run_executed_proof(&spec(
        manifest_command("--features special alpha::cfg_gated_canary -- --exact"),
        "cfg-enabled.txt",
    ))
    .expect("cfg-gated canary must run with --features special");
    assert_eq!(receipt.selected_test_ids, vec!["alpha::cfg_gated_canary"]);
    assert_eq!(receipt.counts.selected, 1);
    assert_eq!(receipt.counts.executed, 1);
    assert_eq!(receipt.counts.passed, 1);
    assert_eq!(receipt.features, vec!["special"]);
}

#[test]
fn tampered_receipt_selection_does_not_validate() {
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact"),
        "tampered-receipt.txt",
    ))
    .unwrap();
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    receipt.validate_against_output(&raw).unwrap();

    // IDs cleared while counts still claim a selection.
    let mut cleared = receipt.clone();
    cleared.selected_test_ids.clear();
    let err = cleared
        .validate_against_output(&raw)
        .expect_err("cleared selected_test_ids must fail");
    assert!(matches!(err, ProofError::InconsistentReceipt(_)), "{err}");

    // Inflated selected count not backed by IDs.
    let mut inflated = receipt.clone();
    inflated.counts.selected = 999;
    let err = inflated
        .validate_against_output(&raw)
        .expect_err("selected=999 without IDs must fail");
    assert!(matches!(err, ProofError::InconsistentReceipt(_)), "{err}");

    // Executed + ignored accounting for more tests than were selected.
    let mut over_accounted = receipt.clone();
    over_accounted.counts.ignored = 1;
    let err = over_accounted
        .validate_against_output(&raw)
        .expect_err("executed+ignored > selected must fail");
    assert!(matches!(err, ProofError::InconsistentReceipt(_)), "{err}");
}

#[test]
fn stale_receipt_relabel_and_under_execution_are_rejected() {
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact"),
        "stale-relabel.txt",
    ))
    .unwrap();
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    receipt.validate_against_output(&raw).unwrap();

    // Same-length ID substitution: counts/rows/digest still match, but the
    // named test never appears in the retained per-test output.
    let mut relabeled = receipt.clone();
    relabeled.selected_test_ids = vec!["alpha::cfg_gated_canary".into()];
    let err = relabeled
        .validate_against_output(&raw)
        .expect_err("relabeled selected_test_ids must fail");
    assert!(matches!(err, ProofError::InconsistentReceipt(_)), "{err}");

    // Under-execution: two IDs claimed selected, only one executed.
    let mut under = receipt.clone();
    under.selected_test_ids = vec![
        "alpha::real_canary".into(),
        "alpha::cfg_gated_canary".into(),
    ];
    under.counts.selected = 2;
    let err = under
        .validate_against_output(&raw)
        .expect_err("executed+ignored < selected must fail");
    assert!(matches!(err, ProofError::InconsistentReceipt(_)), "{err}");

    // Executable substitution: same row count, different binary identity.
    let mut swapped = receipt;
    swapped.executables[0].path = "C:\\\\fake\\\\other-test-binary.exe".into();
    let err = swapped
        .validate_against_output(&raw)
        .expect_err("swapped executable path must fail");
    assert!(matches!(err, ProofError::InconsistentReceipt(_)), "{err}");
}

#[test]
fn missing_target_produces_explicit_non_success() {
    let result = run_executed_proof(&spec(
        manifest_command("--test no_such_target alpha::real_canary -- --exact"),
        "missing-target.txt",
    ));
    assert!(
        result.is_err(),
        "deleted/missing target must not succeed: {result:?}"
    );
}

#[test]
fn listed_ignore_intent_is_checked_in_each_run_mode() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='intent'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "#[test] fn active() {}\n#[test] #[ignore = \"waiting ... fixture has been running for over 60 seconds\"] fn deferred() {}\n",
    )
    .unwrap();

    for include_ignored in [false, true] {
        let uncaptured = run_executed_proof(&ProofSpec {
            root: root.into(),
            command: "cargo test -p intent --lib -- --nocapture".into(),
            raw_output_path: root.join(format!("uncaptured-{include_ignored}.log")),
            include_ignored,
        })
        .unwrap();
        assert_eq!(
            uncaptured.counts.passed,
            if include_ignored { 2 } else { 1 }
        );
        uncaptured
            .validate_ignore_intent(&std::fs::read_to_string(&uncaptured.raw_output_ref).unwrap())
            .unwrap();
        let receipt = run_executed_proof(&ProofSpec {
            root: root.into(),
            command: "cargo test -p intent --lib".into(),
            raw_output_path: root.join(format!("run-{include_ignored}.log")),
            include_ignored,
        })
        .unwrap();
        let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
        let run = &receipt.runs.as_ref().unwrap()[0];
        assert_eq!(run.listed_ignored_ids.as_ref().unwrap(), &["deferred"]);
        assert_eq!(receipt.counts.selected, 2);
        assert_eq!(receipt.counts.passed, if include_ignored { 2 } else { 1 });
        receipt.validate_ignore_intent(&raw).unwrap();

        let mut control = receipt.clone();
        control.runs.as_mut().unwrap()[0].listed_ignored_ids = Some(vec!["active".into()]);
        let err = control.validate_ignore_intent(&raw).unwrap_err();
        assert!(
            err.to_string()
                .contains("listed ignored IDs disagree with retained listing"),
            "{err}"
        );

        // Generate the historical run-only format using the exact same captured execution.
        let (_, legacy_raw) = raw.split_once("0 benchmarks\n").unwrap();
        let mut legacy = receipt.clone();
        legacy.raw_output_sha256 = format!("{:x}", Sha256::digest(legacy_raw.as_bytes()));
        legacy.runs.as_mut().unwrap()[0].output_bytes = legacy_raw.len();
        legacy.validate_against_output(legacy_raw).unwrap();
        let err = legacy.validate_ignore_intent(legacy_raw).unwrap_err();
        assert!(
            err.to_string()
                .contains("regenerate for ignore-intent proof"),
            "{err}"
        );
        legacy.runs.as_mut().unwrap()[0].listed_ignored_ids = None;
        legacy.validate_against_output(legacy_raw).unwrap();

        // The original single-target writer had neither inventory field nor
        // process metadata, and retained only the command and combined output.
        let historical_raw = legacy_raw
            .split_inclusive('\n')
            .filter(|line| !line.starts_with("@process "))
            .collect::<String>();
        let mut historical = serde_json::to_value(&legacy).unwrap();
        let fields = historical.as_object_mut().unwrap();
        fields.remove("runs");
        fields.remove("separate_process_streams");
        fields.insert(
            "raw_output_sha256".into(),
            format!("{:x}", Sha256::digest(historical_raw.as_bytes())).into(),
        );
        let historical: xtask::executed_proof::ProofReceipt =
            serde_json::from_value(historical).unwrap();
        historical.validate_against_output(&historical_raw).unwrap();
        assert!(
            historical
                .validate_ignore_intent(&historical_raw)
                .unwrap_err()
                .to_string()
                .contains("regenerate for ignore-intent proof")
        );

        if include_ignored {
            // Including ignored tests requires both selected IDs to execute.
            let changed = legacy_raw
                .replace("test deferred ... ok", "test deferred ... ignored")
                .replace(
                    "2 passed; 0 failed; 0 ignored",
                    "1 passed; 0 failed; 1 ignored",
                );
            legacy.raw_output_sha256 = format!("{:x}", Sha256::digest(changed.as_bytes()));
            legacy.runs.as_mut().unwrap()[0].output_bytes = changed.len();
            legacy.counts.passed = 1;
            legacy.counts.executed = 1;
            legacy.counts.ignored = 1;
            let err = legacy.validate_against_output(&changed).unwrap_err();
            assert!(
                err.to_string()
                    .contains("--include-ignored run reported ignored outcomes"),
                "{err}"
            );
        }

        let mut legacy = serde_json::to_value(&receipt).unwrap();
        legacy["runs"][0]
            .as_object_mut()
            .unwrap()
            .remove("listed_ignored_ids");
        let legacy: xtask::executed_proof::ProofReceipt = serde_json::from_value(legacy).unwrap();
        legacy.validate_against_output(&raw).unwrap();
        let err = legacy.validate_ignore_intent(&raw).unwrap_err();
        assert!(
            err.to_string()
                .contains("regenerate for ignore-intent proof"),
            "{err}"
        );
    }
}

#[test]
fn recorded_filter_and_terminal_order_are_checked() {
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact"),
        "filter-order.txt",
    ))
    .unwrap();
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    for exact in [false, true] {
        let mut other = receipt.clone();
        let id = other
            .command_argv
            .iter_mut()
            .find(|arg| arg.as_str() == "alpha::real_canary")
            .unwrap();
        *id = if exact { "real_canary" } else { "absent" }.into();
        if !exact {
            other
                .command_argv
                .retain(|arg| arg != "--exact" && arg != "--");
        }
        let err = other.validate_against_output(&raw).unwrap_err();
        assert!(
            err.to_string().contains("disagrees with recorded filter"),
            "{err}"
        );
    }
    let outcome = "test alpha::real_canary ... ok\n";
    let changed = raw.replacen(outcome, "", 1) + outcome;
    assert_eq!(changed.len(), raw.len());
    let mut reordered = receipt.clone();
    reordered.raw_output_sha256 = format!("{:x}", Sha256::digest(changed.as_bytes()));
    let err = reordered.validate_against_output(&changed).unwrap_err();
    assert!(
        err.to_string().contains("follows terminal summary"),
        "{err}"
    );

    let split_duplicate = raw.clone() + "test alpha::real_canary ... progress\nok\n";
    let mut duplicate = receipt.clone();
    duplicate.raw_output_sha256 = format!("{:x}", Sha256::digest(split_duplicate.as_bytes()));
    duplicate.runs.as_mut().unwrap()[0].output_bytes = split_duplicate.len();
    let err = duplicate
        .validate_against_output(&split_duplicate)
        .unwrap_err();
    assert!(
        err.to_string().contains("unsupported mixed libtest stdout"),
        "{err}"
    );

    let mut contradictory_exit = receipt.clone();
    contradictory_exit.terminal_status = "exit:Some(1)".into();
    let err = contradictory_exit
        .validate_against_output(&raw)
        .unwrap_err();
    assert!(
        err.to_string().contains("terminal_status disagrees"),
        "{err}"
    );

    // The old writer appended stderr after stdout. Keep historical readback.
    let trailing = raw
        .lines()
        .filter(|line| !line.starts_with("@process "))
        .collect::<Vec<_>>()
        .join("\n")
        + "\nordinary trailing stderr\ntest diagnostic ... progress\n";
    let mut valid = receipt;
    valid.separate_process_streams = false;
    valid.raw_output_sha256 = format!("{:x}", Sha256::digest(trailing.as_bytes()));
    valid.runs.as_mut().unwrap()[0].output_bytes = trailing.len();
    valid.validate_against_output(&trailing).unwrap();
    valid.validate_ignore_intent(&trailing).unwrap();
    let late = trailing.replacen(outcome, "", 1) + outcome;
    valid.raw_output_sha256 = format!("{:x}", Sha256::digest(late.as_bytes()));
    for result in [
        valid.validate_against_output(&late),
        valid.validate_ignore_intent(&late),
        reordered.validate_ignore_intent(&changed),
    ] {
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("follows terminal summary")
        );
    }
}

#[test]
fn progress_and_legacy_startup_diagnostics_are_not_outcomes() {
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::real_canary -- --exact"),
        "progress-control.txt",
    ))
    .unwrap();
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    let outcome = "test alpha::real_canary ... ok";
    let progress = "test alpha::real_canary has been running for over 60 seconds";
    let (_, record) = raw.split_once("@process ").unwrap();
    let header = format!("@process {}", record.lines().next().unwrap());
    let startup = raw.replace(&header, "@process ordinary startup diagnostic");
    let cases = [
        (
            true,
            raw.replace(outcome, &format!("{progress}\n{outcome}")),
            true,
        ),
        (true, raw.replace(outcome, progress), false),
        (
            true,
            raw.replace(outcome, &format!("{outcome}\n{progress}")),
            false,
        ),
        (true, format!("{raw}{progress}\n"), false),
        (
            true,
            raw.replace(
                outcome,
                &format!("{}\n{outcome}", progress.replace("real_canary", "absent")),
            ),
            false,
        ),
        (
            true,
            raw.replace(
                outcome,
                &format!(
                    "{}\n{outcome}",
                    progress.replace("60 seconds", "61 seconds")
                ),
            ),
            false,
        ),
        (false, startup.clone(), true),
        (true, startup, false),
        (
            true,
            raw.replace(&header, "ordinary startup diagnostic"),
            false,
        ),
    ];
    for (framed, text, valid) in cases {
        let mut saved = serde_json::to_value(&receipt).unwrap();
        if !framed {
            saved
                .as_object_mut()
                .unwrap()
                .remove("separate_process_streams");
        }
        let mut saved: xtask::executed_proof::ProofReceipt = serde_json::from_value(saved).unwrap();
        saved.raw_output_sha256 = format!("{:x}", Sha256::digest(text.as_bytes()));
        saved.runs.as_mut().unwrap()[0].output_bytes = text.len();
        for result in [
            saved.validate_against_output(&text),
            saved.validate_ignore_intent(&text),
        ] {
            assert_eq!(result.is_ok(), valid, "{result:?}\n{text}");
        }
    }
}

#[test]
fn should_panic_annotation_is_not_part_of_the_test_identity() {
    // libtest prints `test <id> - should panic ... ok` on stdout while the
    // listing and the logfile use the bare ID. The receipt must record the
    // compiled ID, not the presentation annotation (#1058: found by executing
    // the ledger rows, where `arena_with_zero_capacity` broke a package-wide
    // row).
    let receipt = run_executed_proof(&spec(
        manifest_command("alpha::panicking_canary -- --exact"),
        "should-panic.txt",
    ))
    .expect("a should_panic test is an ordinary selected test");
    assert_eq!(receipt.selected_test_ids, vec!["alpha::panicking_canary"]);
    assert_eq!(receipt.counts.selected, 1);
    assert_eq!(receipt.counts.executed, 1);
    assert_eq!(receipt.counts.passed, 1);
    let raw = std::fs::read_to_string(&receipt.raw_output_ref).unwrap();
    assert!(
        raw.contains("test alpha::panicking_canary - should panic ... ok"),
        "the retained stdout must keep libtest's annotation: {raw}"
    );
    receipt.validate_against_output(&raw).unwrap();
}

#[test]
fn library_test_harness_with_declared_crate_types_is_selected() {
    // A library that declares `crate-type = ["cdylib", "rlib"]` (like `adze`)
    // reports its unit-test harness with those kinds instead of `lib`. A
    // lib-only selector that matched `lib` exactly silently selected zero
    // tests for every `--lib` row (#1058).
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='declared-types'\nversion='0.1.0'\nedition='2021'\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "#[test]\nfn library_unit_canary() { assert_eq!(2 + 2, 4); }\n",
    )
    .unwrap();
    let command = format!(
        r#"cargo test --manifest-path "{}" --lib library_unit_canary -- --exact"#,
        root.join("Cargo.toml").display()
    );
    let receipt = run_executed_proof(&ProofSpec {
        root: root.into(),
        command,
        raw_output_path: dir.path().join("lib-crate-type.log"),
        include_ignored: false,
    })
    .expect("the library unit-test harness must be selected, not skipped");
    assert_eq!(receipt.selected_test_ids, vec!["library_unit_canary"]);
    assert_eq!(receipt.counts.executed, 1);
    assert_eq!(receipt.counts.passed, 1);
}

#[test]
fn proof_cli_refuses_lossy_selector_combinations() {
    use std::process::Command;
    use xtask::executed_proof::ProofReceipt;

    let dir = tempfile::Builder::new()
        .prefix("proof selectors ")
        .tempdir()
        .unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::create_dir(root.join("tests")).unwrap();
    let manifest = root.join("Cargo.toml");
    std::fs::write(
        &manifest,
        "[package]\nname='selector-probe'\nversion='0.1.0'\nedition='2021'\n[workspace]\n[features]\nleft=[]\nright=[]\n",
    )
    .unwrap();
    // Silently keeping only --test picked would suppress the failing library.
    std::fs::write(
        root.join("src/lib.rs"),
        "#[test] fn must_run() { panic!(\"library must run\"); }",
    )
    .unwrap();
    std::fs::write(
        root.join("tests/picked.rs"),
        r#"#[test] fn canary() {}
           #[cfg(all(feature = "left", feature = "right"))]
           #[test] fn requires_both() {}"#,
    )
    .unwrap();
    let run = |tail: &str, out: &std::path::Path| {
        let command = format!(
            r#"cargo test --manifest-path "{}" {tail}"#,
            manifest.display()
        );
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(["proof", "run", "--command", &command, "--out"])
            .arg(out)
            .output()
            .unwrap()
    };
    let out = root.join("valid");
    let result = run(
        "--package=selector-probe --features left --features=right --test=picked requires_both -- --exact",
        &out,
    );
    assert!(result.status.success(), "{result:?}");
    let receipt: ProofReceipt =
        serde_json::from_slice(&std::fs::read(out.join("proof-receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt.features, ["left", "right"]);
    assert_eq!(receipt.selected_test_ids, ["requires_both"]);
    assert_eq!(receipt.counts.passed, 1);

    let repeat_manifest = format!(r#"--manifest-path="{}" --test picked"#, manifest.display());
    for (index, (tail, selector)) in [
        ("--test missing --test picked", "--test"),
        ("--test=missing --test=picked", "--test"),
        ("--lib --test picked", "--lib"),
        ("--test=picked --lib", "--lib"),
        ("--lib --lib", "--lib"),
        (
            "-p missing --package=selector-probe --test picked",
            "--package",
        ),
        (
            "--package=missing -p selector-probe --test picked",
            "--package",
        ),
        (
            "--profile missing --profile=test --test picked",
            "--profile",
        ),
        (repeat_manifest.as_str(), "--manifest-path"),
        ("--test picked canary -- --exact --exact", "--exact"),
        ("--test picked -- --nocapture --nocapture", "--nocapture"),
    ]
    .into_iter()
    .enumerate()
    {
        let out = root.join(format!("rejected-{index}"));
        let result = run(tail, &out);
        assert!(
            !result.status.success(),
            "{tail} produced a successful proof"
        );
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains("only one") && error.contains(selector),
            "{tail}: {error}"
        );
        assert!(!out.join("proof-receipt.json").exists(), "{tail}");
        assert!(!out.join("raw-output.log").exists(), "{tail}");
    }
}

fn binary_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::create_dir(root.join("tests")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='same-name'\nversion='0.1.0'\nedition='2021'\n[workspace]\n",
    )
    .unwrap();
    // Cargo builds both the application and its test harness. The application
    // and the integration target also have exactly the same Cargo target name.
    std::fs::write(
        root.join("src/main.rs"),
        r#"fn main() { std::process::exit(77); }
           #[test] fn binary_canary() {}
           #[test] fn binary_failure() { panic!("binary failure"); }"#,
    )
    .unwrap();
    std::fs::write(
        root.join("tests/same-name.rs"),
        "#[test] fn integration_canary() {}",
    )
    .unwrap();
    dir
}

fn manifest_proof(root: &std::path::Path, tail: &str, label: &str) -> std::process::Output {
    let command = format!(
        r#"cargo test --manifest-path "{}" {tail}"#,
        root.join("Cargo.toml").display()
    );
    std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["proof", "run", "--command", &command, "--out"])
        .arg(root.join(label))
        .output()
        .unwrap()
}

fn workspace_fixture(nonvirtual: bool, defaults: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let package = |path: &std::path::Path, name: &str| {
        std::fs::create_dir_all(path.join("src")).unwrap();
        std::fs::write(
            path.join("src/lib.rs"),
            format!("#[test] fn {name}_test() {{}}"),
        )
        .unwrap();
        format!(
            "[package]\nname='{name}'\nversion='0.1.0'\nedition='2021'\n[features]\n{name}=[]\n"
        )
    };
    for name in ["first", "second"] {
        let member = root.join(name);
        let text = package(&member, name);
        std::fs::write(member.join("Cargo.toml"), text).unwrap();
    }
    let prefix = if nonvirtual {
        package(root, "parent")
    } else {
        String::new()
    };
    std::fs::write(
        root.join("Cargo.toml"),
        format!("{prefix}[workspace]\nresolver='2'\nmembers=['first','second']\n{defaults}\n"),
    )
    .unwrap();
    dir
}

fn assert_member_proof(root: &std::path::Path, selector: &str, name: &str) {
    let result = manifest_proof(
        root,
        &format!("{selector} --lib --features {name}"),
        "verified",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let path = root.join("verified/proof-receipt.json");
    xtask::proof::validate_receipt_file(&path).unwrap();
    let saved = xtask::proof::read_receipt(&path).unwrap();
    assert_eq!(saved.selected_test_ids, [format!("{name}_test")]);
    assert_eq!(saved.features, [name]);
    assert_eq!(saved.counts.passed, 1);
}

#[test]
fn proof_cli_uses_the_manifest_selected_workspace_member() {
    let dir = workspace_fixture(false, "default-members=['first']");
    let second = dir.path().join("second");
    assert_member_proof(&second, "", "second");
    let wrong_feature = manifest_proof(&second, "--lib --features first", "wrong-feature");
    assert!(!wrong_feature.status.success());
    let err = String::from_utf8_lossy(&wrong_feature.stderr);
    assert!(err.contains("undeclared feature: first"), "{err}");
    assert!(!second.join("wrong-feature/proof-receipt.json").exists());
}

#[test]
fn proof_cli_honors_workspace_defaults_including_the_root_package() {
    for (nonvirtual, defaults, name) in [
        (true, "", "parent"),
        (true, "default-members=['second']", "second"),
        (false, "default-members=['second']", "second"),
    ] {
        let dir = workspace_fixture(nonvirtual, defaults);
        assert_member_proof(dir.path(), "", name);
        let implicit = run_executed_proof(&ProofSpec {
            root: dir.path().to_path_buf(),
            command: format!("cargo test --lib --features {name}"),
            raw_output_path: dir.path().join("implicit.log"),
            include_ignored: false,
        })
        .unwrap();
        assert_eq!(implicit.selected_test_ids, [format!("{name}_test")]);
    }
}

#[test]
fn proof_cli_requires_an_explicit_package_for_multiple_defaults() {
    let dir = workspace_fixture(false, "");
    let root = dir.path();
    let ambiguous = manifest_proof(root, "--lib", "ambiguous");
    assert!(
        !ambiguous.status.success(),
        "two packages were silently accepted"
    );
    let err = String::from_utf8_lossy(&ambiguous.stderr);
    assert!(
        err.contains("default members") && err.contains("-p"),
        "{err}"
    );
    assert!(!root.join("ambiguous/proof-receipt.json").exists());
    assert!(!root.join("ambiguous/raw-output.log").exists());
    assert_member_proof(root, "-p second", "second");
    assert_member_proof(&root.join("first"), "--package=second", "second");
    let missing = manifest_proof(root, "--lib -p missing", "missing");
    assert!(!missing.status.success());
    assert!(!root.join("missing/proof-receipt.json").exists());
}

#[test]
fn proof_cli_selects_the_integration_test_over_the_same_named_program() {
    let dir = binary_fixture();
    let result = manifest_proof(dir.path(), "--test same-name", "targeted");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let path = dir.path().join("targeted/proof-receipt.json");
    xtask::proof::validate_receipt_file(&path).unwrap();
    let saved = xtask::proof::read_receipt(&path).unwrap();
    assert_eq!(saved.selected_test_ids, ["integration_canary"]);
    assert_eq!(saved.counts.passed, 1);
    assert_eq!(saved.executables.len(), 1);
}

#[test]
fn proof_cli_accounts_for_binary_tests_in_package_wide_selection() {
    let dir = binary_fixture();
    let result = manifest_proof(dir.path(), "", "all");
    assert!(
        !result.status.success(),
        "a failing binary test was silently omitted"
    );
    let err = String::from_utf8_lossy(&result.stderr);
    assert!(err.contains("test child failed"), "{err}");
    assert!(!dir.path().join("all/proof-receipt.json").exists());
    let raw = std::fs::read_to_string(dir.path().join("all/raw-output.log")).unwrap();
    assert!(raw.contains("binary_failure"), "{raw}");

    let result = manifest_proof(dir.path(), "canary", "filtered");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let path = dir.path().join("filtered/proof-receipt.json");
    xtask::proof::validate_receipt_file(&path).unwrap();
    let mut saved = xtask::proof::read_receipt(&path).unwrap();
    saved.selected_test_ids.sort();
    assert_eq!(
        saved.selected_test_ids,
        ["binary_canary", "integration_canary"]
    );
    assert_eq!(saved.counts.passed, 2);
    assert_eq!(saved.executables.len(), 2);
}

#[test]
fn proof_cli_keeps_uncaptured_diagnostics_separate_from_named_outcomes() {
    let dir = tempfile::Builder::new()
        .prefix("proof streams ")
        .tempdir()
        .unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    let manifest = root.join("Cargo.toml");
    std::fs::write(
        &manifest,
        "[package]\nname='streams'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    std::fs::write(root.join("src/lib.rs"), r#"
use std::io::Write;
#[test] fn progress() { print!("progress "); }
#[test] fn two_first() { println!("parallel diagnostic"); }
#[test] fn two_second() { println!("parallel diagnostic"); }
#[test] fn status_word() { println!("ignored"); }
#[test] fn err_print() { eprintln!("test diagnostic ... progress"); }
#[test] fn raw_err() { writeln!(std::io::stderr(), "test pretend ... ok").unwrap(); }
#[test] fn raw_out() { writeln!(std::io::stdout(), "direct diagnostic").unwrap(); }
#[test] fn subprocess() { assert!(std::process::Command::new("rustc").arg("--version").status().unwrap().success()); }
#[test] fn decoy() { println!("test decoy ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"); }
#[test] fn failing_decoy() { println!("test failing_decoy ... ok"); panic!("actual failure"); }
#[test] fn group_active() { print!("ignored"); }
#[test] #[ignore="ordinary first line\nordinary second line"] fn group_ignored() { panic!("ignored body ran"); }
#[test] #[ignore="first line\nok group_active\nlast line"] fn group_echo() { panic!("ignored body ran"); }
#[test] fn amb_active() {}
#[test] #[ignore="common"] fn amb_short() {}
#[test] #[ignore="common amb_short\nlast"] fn amb_long() {}
#[test] fn exits() { println!("before exit"); eprintln!("stderr before exit"); std::process::exit(7); }
#[test] fn binary() { std::io::stdout().write_all(&[255]).unwrap(); }
"#).unwrap();
    for threads in ["1", "2"] {
        for (name, flag, env_on, success, diagnostic) in [
            ("two_", false, false, true, ""),
            ("two_", true, false, true, "parallel diagnostic"),
            ("progress", false, false, true, ""),
            ("status_word", false, false, true, ""),
            ("progress", true, false, true, "progress "),
            ("status_word", false, true, true, "ignored"),
            (
                "err_print",
                true,
                false,
                true,
                "test diagnostic ... progress",
            ),
            (
                "err_print",
                false,
                true,
                true,
                "test diagnostic ... progress",
            ),
            ("raw_err", false, false, true, "test pretend ... ok"),
            ("raw_out", false, false, threads == "2", "direct diagnostic"),
            ("subprocess", false, false, threads == "2", "rustc "),
            ("decoy", true, false, true, "test decoy ... FAILED"),
            (
                "failing_decoy",
                true,
                false,
                false,
                "test failing_decoy ... ok",
            ),
            ("group_", true, false, true, ""),
            ("amb_", true, false, false, ""),
            ("amb_", false, false, true, ""),
            ("raw_out", true, false, true, "direct diagnostic"),
            ("subprocess", true, false, true, "rustc "),
            ("binary", true, false, true, ""),
            ("exits", true, false, false, "stderr before exit"),
            ("binary", false, false, false, ""),
        ] {
            let out = root.join(format!("{threads}-{name}-{flag}-{env_on}"));
            let mut requested = format!(
                r#"cargo test --manifest-path "{}" --lib {name}"#,
                manifest.display()
            );
            if !matches!(name, "group_" | "two_" | "amb_") || flag {
                requested.push_str(" --");
            }
            if !matches!(name, "group_" | "two_" | "amb_") {
                requested.push_str(" --exact");
            }
            if flag {
                requested.push_str(" --nocapture");
            }
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
            cmd.args(["proof", "run", "--command", &requested, "--out"])
                .arg(&out)
                .env("RUST_TEST_THREADS", threads)
                .env_remove("RUST_TEST_NOCAPTURE");
            if env_on {
                cmd.env("RUST_TEST_NOCAPTURE", "1");
            }
            let result = cmd.output().unwrap();
            let err = String::from_utf8_lossy(&result.stderr);
            let raw = std::fs::read_to_string(out.join("raw-output.log")).unwrap();
            assert_eq!(
                result.status.success(),
                success,
                "{name} {threads}: {err}\n{raw}"
            );
            let (_, record) = raw.split_once("\n@process ").unwrap();
            let (record, stdout) = record.split_once('\n').unwrap();
            let record: serde_json::Value = serde_json::from_str(record).unwrap();
            assert_eq!(
                record["exit_code"],
                match name {
                    "exits" => 7,
                    "failing_decoy" => 101,
                    _ => 0,
                }
            );
            let receipt = out.join("proof-receipt.json");
            assert_eq!(receipt.exists(), success);
            if success {
                let saved = xtask::proof::read_receipt(&receipt).unwrap();
                assert_eq!(saved.counts.passed, if name == "two_" { 2 } else { 1 });
                if name == "group_" {
                    assert_eq!(saved.counts.ignored, 2);
                    let mut missing_inventory = saved.clone();
                    missing_inventory.runs.as_mut().unwrap()[0].listed_ignored_ids = None;
                    assert!(missing_inventory.validate_against_output(&raw).is_err());
                    let log = record["outcome_log"].as_str().unwrap();
                    let isolated = &record["isolated_ignored_records"];
                    let echo = isolated["group_echo"].as_str().unwrap();
                    let ordinary = isolated["group_ignored"].as_str().unwrap();
                    assert_eq!(
                        echo,
                        "ignored: first line\nok group_active\nlast line group_echo\n"
                    );
                    assert_eq!(
                        ordinary,
                        "ignored: ordinary first line\nordinary second line group_ignored\n"
                    );
                    // The only apparent active row left is inside the ignored reason.
                    let missing_active = format!("{echo}{ordinary}");
                    for replacement in [
                        missing_active.as_str(),
                        "",
                        "ok group_active\n",
                        "ok group_active\nok group_active\n",
                        "ok group_ignored\nignored group_active\n",
                        "failed group_active\nignored group_ignored\n",
                        "ok group_active\nignored missing\n",
                    ] {
                        let edited = raw.replacen(
                            &serde_json::to_string(log).unwrap(),
                            &serde_json::to_string(replacement).unwrap(),
                            1,
                        );
                        let mut control = saved.clone();
                        control.runs.as_mut().unwrap()[0].output_bytes = edited.len();
                        control.raw_output_sha256 =
                            format!("{:x}", Sha256::digest(edited.as_bytes()));
                        assert!(
                            control.validate_against_output(&edited).is_err(),
                            "{replacement}"
                        );
                        assert!(
                            control.validate_ignore_intent(&edited).is_err(),
                            "{replacement}"
                        );
                    }
                }
                if name == "raw_err" {
                    let edited = raw.replace("\"exit_code\":0", "\"exit_code\":7");
                    let mut contradictory = saved.clone();
                    contradictory.raw_output_sha256 =
                        format!("{:x}", Sha256::digest(edited.as_bytes()));
                    assert!(
                        contradictory
                            .validate_against_output(&edited)
                            .unwrap_err()
                            .to_string()
                            .contains("recorded process exit")
                    );
                }
                assert!(
                    std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
                        .args(["proof", "validate", "--require-ignore-intent", "--receipt"])
                        .arg(receipt)
                        .status()
                        .unwrap()
                        .success()
                );
                if matches!(
                    name,
                    "two_" | "raw_out" | "subprocess" | "status_word" | "progress" | "decoy"
                ) {
                    assert!(stdout.contains(diagnostic));
                } else if !diagnostic.is_empty() {
                    assert!(record["stderr"].as_str().unwrap().contains(diagnostic));
                    assert!(!stdout.contains(diagnostic));
                }
            } else if name == "amb_" {
                assert!(err.contains("ambiguous isolated ignored records"), "{err}");
            } else if name == "failing_decoy" {
                assert!(stdout.contains(diagnostic));
                assert_eq!(record["outcome_log"], "failed failing_decoy\n");
            } else if name == "exits" {
                assert!(err.contains("exit Some(7)") && stdout.contains("before exit"));
                assert!(record["stderr"].as_str().unwrap().contains(diagnostic));
            } else if name == "binary" {
                assert!(
                    err.contains("non-UTF-8")
                        && record["non_utf8_stdout"]
                            .as_array()
                            .unwrap()
                            .contains(&255.into())
                );
            } else {
                assert!(err.contains("unsupported mixed libtest stdout"), "{err}");
                assert!(stdout.contains(diagnostic), "{stdout}");
            }
        }
    }
}
