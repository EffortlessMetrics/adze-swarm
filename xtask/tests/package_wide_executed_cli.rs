//! Executed proof for package-wide ledger rows, compatible CLI batch
//! (#1058 Gate A2, ledger indices 15..30).
//!
//! Every row in this batch targets `-p adze-cli` with default features, so
//! Cargo builds the CLI test executables once and each later row only re-runs
//! the selection. That shared build is the point: executing each row in its
//! own fresh target directory rebuilt the whole CLI graph (and, for the `adze`
//! rows below, exhausted local disk before selection).
//!
//! Each row is built by Cargo, selected from the compiled harness listing,
//! executed directly, and its receipt re-validated against the retained raw
//! output. A row passes only with nonzero selected and executed counts, zero
//! failures, and every selected test passed. The observed counts are printed
//! for the receipt record; they are not pinned here because a ledger-visible
//! source change can legitimately add tests.
//!
//! Observed on 2026-12-15 (Windows, this worktree's first run):
//! `readme_stable_claims_are_in_stable_product_lane` 1/1;
//! `readme_arithmetic_quickstart_builds_and_runs` 1/1;
//! `getting_started_quickstart_builds_parses_and_reports_diagnostics` 1/1;
//! `book_quickstart_builds_parses_and_reports_diagnostics` 1/1;
//! `test_init_default_cwd_generates_buildable_project` 1/1;
//! `test_init_generates_buildable_project` 1/1;
//! `test_init_cargo_toml_references_adze_dependency` 1/1;
//! `test_check_rejects_file_without_adze_grammar` 1/1;
//! `test_stats_rejects_file_without_adze_grammar` 1/1;
//! the four static projection rows and the two document-projection rows 1/1
//! each. All rows: failed=0, ignored=0.

use std::path::PathBuf;

use xtask::executed_proof::{ProofSpec, run_executed_proof};

#[path = "support/package_wide_ledger_rows.rs"]
mod package_wide_ledger_rows;
use package_wide_ledger_rows::PACKAGE_WIDE_LEDGER_ROWS;

/// Ledger rows 15..30, pinned exactly so a ledger edit cannot silently swap
/// the executed batch.
const BATCH_2: &[&str] = &[
    "cargo test -p adze-cli readme_stable_claims_are_in_stable_product_lane -- --exact --nocapture",
    "cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture",
    "cargo test -p adze-cli getting_started_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture",
    "cargo test -p adze-cli book_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture",
    "cargo test -p adze-cli test_init_default_cwd_generates_buildable_project -- --exact --nocapture",
    "cargo test -p adze-cli test_init_generates_buildable_project -- --exact --nocapture",
    "cargo test -p adze-cli test_init_cargo_toml_references_adze_dependency -- --exact --nocapture",
    "cargo test -p adze-cli test_check_rejects_file_without_adze_grammar -- --exact --nocapture",
    "cargo test -p adze-cli test_stats_rejects_file_without_adze_grammar -- --exact --nocapture",
    "cargo test -p adze-cli test_parse_static_tree_mode_emits_document_backed_tree -- --exact --nocapture",
    "cargo test -p adze-cli test_parse_static_sexp_mode_emits_document_backed_sexp -- --exact --nocapture",
    "cargo test -p adze-cli test_parse_static_json_mode_emits_document_json -- --exact --nocapture",
    "cargo test -p adze-cli test_parse_static_dot_mode_emits_document_backed_graph -- --exact --nocapture",
    "cargo test -p adze-cli test_parse_document_projection_modes_emit_schema_envelopes -- --exact --nocapture",
    "cargo test -p adze-cli parse_document_json_modes_emit_recovery_diagnostics -- --exact --nocapture",
];

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

#[test]
fn test_batch2_cli_package_wide_rows_execute_with_nonzero_counts() {
    assert_eq!(
        &PACKAGE_WIDE_LEDGER_ROWS[15..30],
        BATCH_2,
        "ledger CLI batch drifted from the pinned executed batch"
    );
    let root = workspace_root();
    let out_root = std::env::temp_dir().join(format!(
        "adze-package-wide-executed-cli-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out_root);
    std::fs::create_dir_all(&out_root).expect("create raw output dir");

    let mut failures = Vec::new();
    for (index, command) in BATCH_2.iter().enumerate() {
        let spec = ProofSpec {
            root: root.clone(),
            command: (*command).to_string(),
            raw_output_path: out_root.join(format!("batch2-{index}.log")),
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
        "CLI batch executed-proof failures:\n{}",
        failures.join("\n")
    );
}
