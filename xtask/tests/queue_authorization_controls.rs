//! Revoked and stale merge-queue authorization controls (#995/#1026/#1058).
//!
//! Runs the real `xtask queue-admission emit|validate|revoke` entry point
//! against an offline live-state fixture. A revoked, withdrawn, or
//! head-advanced record must be refused with a named refusal code; an
//! unchanged record at the reviewed head must be admitted. This is what keeps
//! a stale H receipt from authorizing a different queue candidate.

use std::path::{Path, PathBuf};
use std::process::Command;

const H: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const STALE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const REPO: &str = "EffortlessMetrics/adze-swarm";

fn xtask_bin() -> &'static str {
    env!("CARGO_BIN_EXE_xtask")
}

fn live_state(root: &Path, name: &str, head: &str) -> PathBuf {
    let path = root.join(format!("live-{name}.json"));
    std::fs::write(
        &path,
        format!(
            r#"{{
  "repository": "{REPO}",
  "pr_number": 4242,
  "head_sha": "{head}",
  "is_draft": false,
  "state": "open",
  "is_fork": false,
  "labels": []
}}
"#
        ),
    )
    .expect("write live fixture");
    path
}

fn emit(root: &Path) -> PathBuf {
    let record = root.join("admission.json");
    let output = Command::new(xtask_bin())
        .args([
            "queue-admission",
            "emit",
            "--repository",
            REPO,
            "--pr",
            "4242",
            "--head",
            H,
            "--scope-issue",
            "1058",
            "--proof-command",
            "cargo test -p xtask --test executed_proof",
            "--proof-summary",
            "verified negative controls passed at H",
            "--proof-ref",
            "target/proof-receipt.json",
            "--proof-digest",
            &"0".repeat(64),
            "--reviewer",
            "reviewer-a",
            "--findings-ref",
            "review:1",
            "--requester",
            "maintainer-a",
            "--group-pr",
            "4242",
            "--out",
        ])
        .arg(&record)
        .output()
        .expect("spawn emit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "emit failed: {stderr}");
    println!("[emit] {}", String::from_utf8_lossy(&output.stdout).trim());
    record
}

fn validate(record: &Path, live: &Path) -> (bool, String) {
    let output = Command::new(xtask_bin())
        .args(["queue-admission", "validate", "--record"])
        .arg(record)
        .arg("--live")
        .arg(live)
        .output()
        .expect("spawn validate");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

#[test]
fn revoked_and_stale_queue_authorization_are_refused() {
    let dir = tempfile::tempdir().expect("temp admission dir");
    let record = emit(dir.path());

    // Positive control: the unchanged record at the reviewed head is admitted.
    let (admitted, output) = validate(&record, &live_state(dir.path(), "head", H));
    println!("[admitted] {}", output.trim());
    assert!(admitted, "a matching record must be admitted: {output}");
    assert!(output.contains("ADMITTED pr=4242"), "{output}");

    // Stale authorization: the live PR head advanced past H, so H's receipts
    // no longer describe the candidate.
    let (ok, output) = validate(&record, &live_state(dir.path(), "stale", STALE));
    println!("[stale head] {}", output.trim());
    assert!(!ok, "a stale-head record must be refused: {output}");
    assert!(output.contains("REFUSED [head_mismatch]"), "{output}");
    assert!(
        output.contains("receipts belong to the old head"),
        "{output}"
    );

    // Revocation: the same record withdrawn after review must be refused even
    // at its own head.
    let revoked = Command::new(xtask_bin())
        .args(["queue-admission", "revoke", "--record"])
        .arg(&record)
        .args(["--reason", "post-review defect found"])
        .output()
        .expect("spawn revoke");
    let revoke_out = String::from_utf8_lossy(&revoked.stdout).into_owned()
        + &String::from_utf8_lossy(&revoked.stderr);
    println!("[revoke] {}", revoke_out.trim());
    assert!(revoked.status.success(), "revoke failed: {revoke_out}");
    assert!(revoke_out.contains("REVOKED pr=4242"), "{revoke_out}");

    let (ok, output) = validate(&record, &live_state(dir.path(), "revoked", H));
    println!("[revoked] {}", output.trim());
    assert!(!ok, "a revoked record must be refused: {output}");
    assert!(output.contains("REFUSED [decision_revoked]"), "{output}");
    assert!(
        output.contains("post-review defect found"),
        "the revocation reason must be surfaced: {output}"
    );

    // Withdrawal is a distinct refusal code, not a silent pass.
    let withdrawn = Command::new(xtask_bin())
        .args(["queue-admission", "revoke", "--record"])
        .arg(&record)
        .args(["--reason", "superseded by newer head", "--withdraw"])
        .output()
        .expect("spawn withdraw");
    assert!(withdrawn.status.success());
    let (ok, output) = validate(&record, &live_state(dir.path(), "withdrawn", H));
    println!("[withdrawn] {}", output.trim());
    assert!(!ok, "a withdrawn record must be refused: {output}");
    assert!(output.contains("REFUSED [decision_withdrawn]"), "{output}");
}
