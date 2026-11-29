//! First executed (not merely enumerated) package-wide ledger row
//! (Gate A2 / #1058, #853).
//!
//! `package_wide_enumeration.rs` proves nonzero `--list` selection for the
//! quarantined package-wide rows; enumeration is not execution. This test
//! runs the cheapest ledger row (`cargo test -p downstream-demo`) through
//! the executed-proof runner, which builds the real executables, lists with
//! the harness's own rules, executes the selected tests, and binds the
//! receipt to the raw terminal output. A bogus exact filter on the same
//! real package must be rejected as zero selection, not pass vacuously.
//!
//! Scope boundary: this proves one of the 39 quarantined package-wide rows
//! at execution scope. The remaining rows stay quarantined in
//! `support_tier_proof_commands.rs` until each is executed the same way;
//! this test does not close Gate A2 or #1058.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::executed_proof::{ProofError, ProofSpec, run_executed_proof};

#[path = "support/package_wide_ledger_rows.rs"]
mod package_wide_ledger_rows;
use package_wide_ledger_rows::PACKAGE_WIDE_LEDGER_ROWS;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

fn unique_raw_output(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "adze-executed-ledger-{}-{nanos}-{name}",
        std::process::id()
    ))
}

#[test]
fn first_package_wide_ledger_row_executes_with_bound_receipt() {
    let root = workspace_root();
    let command = PACKAGE_WIDE_LEDGER_ROWS[0];
    assert_eq!(
        command, "cargo test -p downstream-demo -- --nocapture",
        "cheapest ledger row changed; review the executed-row scope deliberately"
    );

    let receipt = run_executed_proof(&ProofSpec {
        root: root.clone(),
        command: command.to_string(),
        raw_output_path: unique_raw_output("downstream-demo.txt"),
        include_ignored: false,
    })
    .expect("first package-wide ledger row must execute and pass");

    assert!(
        receipt.counts.selected >= 1,
        "executed row must select nonzero work: {receipt:?}"
    );
    assert_eq!(receipt.selected_test_ids.len(), receipt.counts.selected);
    assert_eq!(
        receipt.counts.executed, receipt.counts.passed,
        "no selected test may fail or vanish: {receipt:?}"
    );
    assert_eq!(receipt.counts.failed, 0);
    assert_eq!(receipt.child_exit_code, Some(0));
    assert!(!receipt.executables.is_empty(), "receipt needs executables");
    assert!(!receipt.toolchain.is_empty(), "receipt needs toolchain");

    let raw = std::fs::read_to_string(&receipt.raw_output_ref)
        .expect("raw executed output must be retained");
    receipt
        .validate_against_output(&raw)
        .expect("receipt must validate against its retained raw output");

    // Negative control on the same real package: a filter matching no
    // compiled test is zero selection, never executed proof.
    let error = run_executed_proof(&ProofSpec {
        root,
        command: "cargo test -p downstream-demo audit_no_such_test_9ef921 -- --exact --nocapture"
            .to_string(),
        raw_output_path: unique_raw_output("bogus-filter.txt"),
        include_ignored: false,
    })
    .expect_err("bogus exact filter on a real package must be rejected");
    assert!(
        matches!(error, ProofError::ZeroSelection(_)),
        "unexpected negative-control error: {error}"
    );
}
