//! Authoritative negative controls for executed proof (#1058, parents #995/#998).
//!
//! Every control runs through a real entry point: the `xtask proof run` /
//! `xtask proof validate` CLI for the process-level cases, and the retained
//! receipt re-validation used by `xtask proof validate` for the evidence-level
//! cases that a live child cannot produce deterministically (cancellation,
//! partial completion, relabeling). Selection is always the compiled harness
//! listing of a Cargo-built fixture, never a source scan.
//!
//! The table this file pins:
//!
//! | control                   | guard                                            |
//! |---------------------------|--------------------------------------------------|
//! | zero tests selected       | `zero tests selected`                            |
//! | zero tests executed       | `executed 0 + ignored 0 does not account...`      |
//! | ignored-only selection    | `ignored-only selection`                          |
//! | wrong module              | `zero tests selected`                            |
//! | wrong feature profile     | `undeclared feature`                             |
//! | wrong source identity     | `matches_identity` false for changed H/profile/toolchain |
//! | cancelled execution       | `recorded process exit disagrees...`             |
//! | partially completed run   | `test IDs disagree with this executable's selection` |
//! | failed proof as success   | `test child failed` / `1 failed in raw output`   |

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

use xtask::executed_proof::{ProofError, ProofReceipt, ProofSpec, run_executed_proof};

fn fixture() -> PathBuf {
    // Tests in this binary share a process, and several call this helper, so
    // the directory is keyed by a per-call counter: a process-only key lets a
    // parallel test delete the directory another is still writing into.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "adze-negative-controls-{}-{serial}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("fixture src");
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"negative-controls\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\nspecial = []\n",
    )
    .expect("fixture manifest");
    std::fs::write(
        dir.join("src/lib.rs"),
        r#"
pub fn test_helper_lookalike() {}

#[cfg(test)]
mod alpha {
    #[test]
    fn ok_first_canary() { assert_eq!(2 + 2, 4); }

    #[test]
    fn ok_second_canary() { assert!(true); }

    #[test]
    #[ignore = "fixture ignored canary"]
    fn ignored_canary() {}

    #[test]
    fn failing_canary() { panic!("fixture failure"); }

    #[cfg(feature = "special")]
    #[test]
    fn cfg_gated_canary() {}
}
"#,
    )
    .expect("fixture source");
    dir
}

fn manifest(root: &Path) -> String {
    format!(r#""{}""#, root.join("Cargo.toml").display())
}

fn xtask_bin() -> &'static str {
    env!("CARGO_BIN_EXE_xtask")
}

/// Run `xtask proof run` exactly as CI would and return (success, stderr,
/// receipt path). A rejected control must not leave a receipt behind.
fn proof_run(label: &str, command: &str, out: &Path) -> (bool, String, PathBuf) {
    let output = Command::new(xtask_bin())
        .args(["proof", "run", "--command", command, "--out"])
        .arg(out)
        .output()
        .unwrap_or_else(|error| panic!("{label}: failed to spawn xtask: {error}"));
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    println!(
        "[{label}] exit={:?}\n[{label}] stderr:\n{stderr}",
        output.status.code()
    );
    (
        output.status.success(),
        stderr,
        out.join("proof-receipt.json"),
    )
}

#[test]
fn cli_rejects_the_selection_and_profile_controls() {
    let root = fixture();
    let base =
        std::env::temp_dir().join(format!("adze-negative-controls-out-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);

    let cases = [
        (
            "zero tests selected (wrong module)",
            format!(
                "cargo test --manifest-path {} wrong_module::ok_first_canary -- --exact",
                manifest(&root)
            ),
            "zero tests selected",
        ),
        (
            "ignored-only selection",
            format!(
                "cargo test --manifest-path {} alpha::ignored_canary -- --exact",
                manifest(&root)
            ),
            "ignored-only selection",
        ),
        (
            "wrong feature profile (undeclared)",
            format!(
                "cargo test --manifest-path {} --features audit_missing_profile alpha::ok_first_canary -- --exact",
                manifest(&root)
            ),
            "undeclared feature",
        ),
        (
            "failed proof must not report success",
            format!(
                "cargo test --manifest-path {} alpha::failing_canary -- --exact",
                manifest(&root)
            ),
            "test child failed",
        ),
    ];

    for (index, (label, command, expected)) in cases.into_iter().enumerate() {
        let out = base.join(format!("case-{index}"));
        let (success, stderr, receipt) = proof_run(label, &command, &out);
        assert!(!success, "{label}: must not report success\n{stderr}");
        assert!(
            stderr.contains(expected),
            "{label}: expected guard {expected:?}, saw:\n{stderr}"
        );
        assert!(
            !receipt.exists(),
            "{label}: a rejected proof must not publish a receipt at {}",
            receipt.display()
        );
    }
}

fn positive_two_test_run(out: &Path) -> (ProofReceipt, String) {
    let root = fixture();
    let spec = ProofSpec {
        root: root.clone(),
        command: format!("cargo test --manifest-path {} alpha::ok_", manifest(&root)),
        raw_output_path: out.join("raw-output.log"),
        include_ignored: false,
    };
    let receipt = run_executed_proof(&spec).expect("two passing tests must execute");
    assert_eq!(receipt.counts.selected, 2, "fixture selection changed");
    let raw =
        std::fs::read_to_string(receipt.raw_output_ref.as_str()).expect("retained raw output");
    (receipt, raw)
}

fn rebind(receipt: &mut ProofReceipt, raw: &str) {
    receipt.raw_output_sha256 = format!("{:x}", Sha256::digest(raw.as_bytes()));
    if let Some(runs) = receipt.runs.as_mut()
        && let Some(run) = runs.first_mut()
    {
        run.output_bytes = raw.len();
    }
}

#[test]
fn retained_evidence_rejects_zero_execution_accounting() {
    let dir = tempfile::tempdir().expect("temp out dir");
    let (mut receipt, raw) = positive_two_test_run(&dir.path().join("baseline"));
    receipt
        .validate_against_output(&raw)
        .expect("baseline receipt must validate");

    // A receipt that keeps `selected` but reports zero executed and zero
    // ignored is a zero-execution claim; the denominator accounting refuses it.
    receipt.counts.executed = 0;
    receipt.counts.passed = 0;
    receipt.counts.ignored = 0;
    let error = receipt
        .validate_against_output(&raw)
        .expect_err("zero executed must not pass");
    println!("[zero executed] {error}");
    assert!(
        error
            .to_string()
            .contains("executed 0 + ignored 0 does not account for selected 2"),
        "{error}"
    );
}

#[test]
fn retained_evidence_rejects_cancelled_execution() {
    let dir = tempfile::tempdir().expect("temp out dir");
    let (mut receipt, raw) = positive_two_test_run(&dir.path().join("cancelled"));

    // A cancelled/timed-out child has no exit code and an OS status
    // description. Rewrite the retained process record that way.
    let cancelled = raw.replacen(
        "\"exit_code\":0",
        "\"exit_code\":null,\"abnormal_status\":\"signal: 9 (SIGKILL)\"",
        1,
    );
    assert_ne!(cancelled, raw, "process record shape changed");
    rebind(&mut receipt, &cancelled);
    let error = receipt
        .validate_against_output(&cancelled)
        .expect_err("a cancelled child must not validate as success");
    println!("[cancelled execution] {error}");
    assert!(
        error
            .to_string()
            .contains("recorded process exit disagrees with successful receipt"),
        "{error}"
    );

    // The same cancelled evidence relabeled with a missing exit code and
    // terminal status must stay failed, not become a zero-test pass.
    let (mut receipt, raw) = positive_two_test_run(&dir.path().join("missing-exit"));
    receipt.child_exit_code = None;
    receipt.terminal_status = "exit:None".into();
    let error = receipt
        .validate_against_output(&raw)
        .expect_err("exit:None must not validate");
    println!("[missing exit code] {error}");
    assert!(
        matches!(
            error,
            ProofError::InconsistentReceipt(_) | ProofError::ChildFailed { code: None, .. }
        ),
        "{error}"
    );
}

#[test]
fn retained_evidence_rejects_partial_execution_and_success_wrapper() {
    let dir = tempfile::tempdir().expect("temp out dir");
    let (mut receipt, raw) = positive_two_test_run(&dir.path().join("partial"));

    // Partially completed execution: the child was killed or lost output after
    // the first of two selected tests, so the retained log has one outcome and
    // no terminal summary. The captured-format readback validates terminal
    // counts first, so the partial output is refused there.
    let partial = raw
        .lines()
        .filter(|line| {
            !line.contains("test alpha::ok_second_canary ... ok")
                && !line.starts_with("test result:")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    rebind(&mut receipt, &partial);
    let error = receipt
        .validate_against_output(&partial)
        .expect_err("a partially completed run must not validate");
    println!("[partial execution] {error}");
    assert!(
        error
            .to_string()
            .contains("missing/truncated terminal test result"),
        "{error}"
    );

    // Failed proof reported as success: keep the child exit at 0 (a wrapper
    // returned success) but the retained harness row records the failure.
    let (mut receipt, raw) = positive_two_test_run(&dir.path().join("wrapper"));
    let failed = raw
        .replace(
            "test alpha::ok_second_canary ... ok",
            "test alpha::ok_second_canary ... FAILED",
        )
        .replace(
            "test result: ok. 2 passed; 0 failed",
            "test result: FAILED. 1 passed; 1 failed",
        );
    assert_ne!(failed, raw, "failure rewrite changed nothing");
    rebind(&mut receipt, &failed);
    receipt.counts.passed = 1;
    receipt.counts.failed = 1;
    receipt.counts.executed = 2;
    let error = receipt
        .validate_against_output(&failed)
        .expect_err("a failed row behind exit 0 must not validate");
    println!("[failed proof as success] {error}");
    assert!(
        matches!(&error, ProofError::ChildFailed { code: Some(0), detail }
            if detail == "1 failed in raw output"),
        "{error}"
    );
}

#[test]
fn identity_relabel_rejects_changed_source_profile_and_toolchain() {
    let dir = tempfile::tempdir().expect("temp out dir");
    let (receipt, raw) = positive_two_test_run(dir.path());
    receipt
        .validate_against_output(&raw)
        .expect("baseline receipt must validate");

    // The digest proves byte identity of the retained log, not which source
    // built it. Reusing H's evidence as G's requires an identity comparator;
    // every differing identity field must refuse reuse.
    let mut changed_head = receipt.clone();
    changed_head.source_tree = format!("{} (clean)", "0123456789abcdef0123456789abcdef01234567");
    let mut changed_profile = receipt.clone();
    changed_profile.profile = Some("ci".into());
    let mut changed_toolchain = receipt.clone();
    changed_toolchain.toolchain = "rustc 9.99.0 (relabeled)".into();
    let mut changed_features = receipt.clone();
    changed_features.features = vec!["special".into()];
    let mut changed_command = receipt.clone();
    changed_command.command_argv.push("--nocapture".into());

    for (label, other) in [
        ("source head/tree", &changed_head),
        ("profile", &changed_profile),
        ("toolchain", &changed_toolchain),
        ("features", &changed_features),
        ("command argv", &changed_command),
    ] {
        assert!(
            !receipt.matches_identity(other),
            "{label} relabel must not match the recorded identity"
        );
        println!("[identity relabel] {label}: matches_identity=false");
    }

    // The retained log still validates, which is exactly why the identity
    // comparator (not the digest) owns the H-vs-G boundary.
    receipt
        .validate_against_output(&raw)
        .expect("the original receipt still validates");
}
