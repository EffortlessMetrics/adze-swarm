//! Executed proof for package-wide ledger rows, Batch 1 (#1058 Gate A2).
//!
//! Enumeration (`package_wide_enumeration`) proves nonzero listing only.
//! This suite runs the next batch of ledger rows through the executed
//! runner (`run_executed_proof`): each row is built by Cargo, selected
//! against the compiled executables, executed directly, and its receipt
//! is re-validated against the retained raw output. A row passes only
//! with nonzero selected and executed counts and zero failures.
//! Remaining ledger rows stay quarantined until their own batch lands.

use std::path::PathBuf;

use xtask::executed_proof::{ProofSpec, run_executed_proof};

#[path = "support/package_wide_ledger_rows.rs"]
mod package_wide_ledger_rows;
use package_wide_ledger_rows::PACKAGE_WIDE_LEDGER_ROWS;

/// Executed Batch 1 rows (ledger indices 5..8), pinned exactly so a
/// ledger edit cannot silently swap the executed batch. The two `adze`
/// rows at indices 8 and 9 stay quarantined in this batch: executing them
/// package-wide builds every `adze` test target, which exhausted local
/// disk (`no space on device`, PDB failures) before any selection; they
/// need a runner that can scope the build or a larger build volume.
const BATCH_1: &[&str] = &[
    "cargo test -p adze-glr-core conflict -- --nocapture",
    "cargo test -p adze-glr-core ambiguity -- --nocapture",
    "cargo test -p adze-tablegen typed_cst_generator -- --nocapture",
];

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

#[test]
fn test_batch1_package_wide_rows_execute_with_nonzero_counts() {
    assert_eq!(
        &PACKAGE_WIDE_LEDGER_ROWS[5..8],
        BATCH_1,
        "ledger Batch 1 drifted from the pinned executed batch"
    );
    let root = workspace_root();
    let out_root =
        std::env::temp_dir().join(format!("adze-package-wide-executed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out_root);
    std::fs::create_dir_all(&out_root).expect("create raw output dir");

    let mut failures = Vec::new();
    for (index, command) in BATCH_1.iter().enumerate() {
        let spec = ProofSpec {
            root: root.clone(),
            command: (*command).to_string(),
            raw_output_path: out_root.join(format!("batch1-{index}.log")),
            include_ignored: false,
        };
        match run_executed_proof(&spec) {
            Ok(receipt) => {
                println!(
                    "EXECUTED: {command} -> selected={} executed={} passed={} failed={} ignored={}",
                    receipt.counts.selected,
                    receipt.counts.executed,
                    receipt.counts.passed,
                    receipt.counts.failed,
                    receipt.counts.ignored
                );
                if receipt.counts.selected == 0
                    || receipt.counts.executed == 0
                    || receipt.counts.failed != 0
                    || receipt.counts.passed != receipt.counts.executed
                {
                    failures.push(format!("{command}: bad counts {:?}", receipt.counts));
                    continue;
                }
                let raw = std::fs::read_to_string(&receipt.raw_output_ref)
                    .expect("read retained raw output");
                if let Err(error) = receipt.validate_against_output(&raw) {
                    failures.push(format!("{command}: receipt revalidation: {error}"));
                }
            }
            Err(error) => failures.push(format!("{command}: {error}")),
        }
    }
    assert!(
        failures.is_empty(),
        "Batch 1 executed-proof failures:\n{}",
        failures.join("\n")
    );
}
