//! Exercise the real packet generator on two local commits, without a network fetch.
use std::{fs, path::Path, process::Command};

use serde_json::{Value, json};
use sha2::Digest;

const JSON: &str = "docs/release/promotion-packet-0.10.0.json";
const MARKDOWN: &str = "docs/release/promotion-packet-0.10.0.md";
const LOG: &str = "docs/release/evidence.log";
const JOB: &str = "https://github.com/EffortlessMetrics/adze-swarm/actions/runs/1/job/2";

fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Packet fixture",
            "-c",
            "user.email=fixture@example.org",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn repository() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    git(root, &["init", "-q"]);
    git(root, &["commit", "--allow-empty", "-qm", "target"]);
    fs::create_dir(root.join("policy")).unwrap();
    fs::create_dir_all(root.join("docs/release")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\n[package]\nname='fixture'\nversion='0.10.0'\n",
    )
    .unwrap();
    fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
    fs::write(
        root.join("policy/release-graph.toml"),
        "ordered_crates=['fixture']\n",
    )
    .unwrap();
    fs::write(
        root.join("policy/package-boundary.toml"),
        "[[package]]\nname='fixture'\npath='.'\n",
    )
    .unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "source"]);
    temp
}

fn packet(root: &Path, receipt: Option<(Value, &str)>, check: bool, error: Option<&str>) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_xtask"));
    cmd.current_dir(root).args([
        "promotion-packet",
        "--source",
        "HEAD",
        "--public-target",
        "HEAD^",
    ]);
    if let Some((counts, artifact)) = receipt {
        let value = json!({
            "name":"focused test", "command":"cargo test", "exit_code":0,
            "executed_counts":counts, "source_commit": git(root, &["rev-parse", "HEAD"]),
            "timestamp_utc":git(root, &["log", "-1", "--format=%cI"]), "artifact":artifact,
        });
        fs::write(root.join("receipt.json"), value.to_string()).unwrap();
        cmd.args(["--receipt", "receipt.json"]);
    }
    if check {
        cmd.arg("--check");
    } else {
        cmd.args(["--output", "docs/release"]);
    }
    let result = cmd.output().unwrap();
    assert_eq!(
        result.status.success(),
        error.is_none(),
        "{cmd:?}: {result:?}"
    );
    if let Some(needle) = error {
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(needle), "expected {needle:?} in {stderr:?}");
    }
}

#[test]
fn rejects_counts_that_do_not_establish_a_successful_execution() {
    let repo = repository();
    for counts in [
        json!(-1),
        json!({"total":1,"ignored":1,"passed":0}),
        json!({"elapsed_ms":1}),
        json!({"passed":1,"failed":"1"}),
        json!({"passed":1,"failed":-1}),
        json!({"passed":1,"executed":2}),
        json!({"selected":1}),
        json!({"selected":1,"executed":1,"ignored":1}),
        json!({"passed":1,"failed":0.5}),
        json!({"passed":1,"ignored":u64::MAX,"skipped":1}),
    ] {
        packet(
            repo.path(),
            Some((counts, JOB)),
            false,
            Some("executed_counts"),
        );
    }
}

#[test]
fn requires_a_tracked_local_artifact_that_remains_available() {
    let repo = repository();
    let root = repo.path();
    let run = |check, error| packet(root, Some((json!(1), LOG)), check, error);
    run(false, Some("artifact"));
    fs::write(root.join(LOG), "1 passed\n").unwrap();
    run(false, Some("artifact"));
    git(root, &["add", LOG]);
    run(false, None);
    run(true, None);
    let generated = fs::read_to_string(root.join(JSON)).unwrap();
    let expected = format!("{:x}", sha2::Sha256::digest(b"1 passed\n"));
    assert!(generated.contains(&expected));
    assert!(
        fs::read_to_string(root.join(MARKDOWN))
            .unwrap()
            .contains(&expected)
    );
    fs::write(root.join(LOG), "2 passed\n").unwrap();
    run(true, Some("artifact"));
    git(root, &["add", LOG]);
    run(true, Some("committed packet differs"));
    fs::remove_file(root.join(LOG)).unwrap();
    run(true, Some("artifact"));
}

#[test]
fn rejects_missing_ci_run_or_job_locations() {
    let repo = repository();
    for url in [
        "https://",
        "https:///runs/1",
        "https://ci.example",
        "http://ci.example/",
        "http://:444/runs/1",
        "https://ci.example/#fragment",
    ] {
        packet(repo.path(), Some((json!(1), url)), false, Some("artifact"));
    }
}

#[test]
fn only_a_well_formed_generation_commit_can_differ() {
    let repo = repository();
    let root = repo.path();
    packet(root, None, false, None);
    packet(root, None, true, None);
    let original = fs::read_to_string(root.join(JSON)).unwrap();
    let line = original
        .lines()
        .find(|line| line.contains("\"packet_commit\""))
        .unwrap();
    fs::write(
        root.join(JSON),
        original.replace(line, "  \"packet_commit\": null,"),
    )
    .unwrap();
    packet(root, None, true, Some("committed packet differs"));
    let head = git(root, &["rev-parse", "HEAD"]);
    let earlier = git(root, &["rev-parse", "HEAD^"]);
    let changed = line.replace(&head, &earlier);
    fs::write(root.join(JSON), original.replace(line, &changed)).unwrap();
    packet(root, None, true, Some("committed packet differs"));
    let md = fs::read_to_string(root.join(MARKDOWN)).unwrap();
    let row = md
        .lines()
        .find(|line| line.starts_with("| Packet commit |"))
        .unwrap();
    fs::write(
        root.join(MARKDOWN),
        md.replace(row, &row.replace(&head, &earlier)),
    )
    .unwrap();
    packet(root, None, true, None);
    fs::write(root.join(JSON), original).unwrap();
    fs::write(
        root.join(MARKDOWN),
        md.replace("| Packet commit |", "| Packet commit | extra |"),
    )
    .unwrap();
    packet(root, None, true, Some("committed packet differs"));
}

#[test]
fn empty_and_partial_packets_still_make_explicit_non_claims() {
    let repo = repository();
    let root = repo.path();
    for receipt in [
        None,
        Some((
            json!({"passed":1,"executed":1,"failed":0,"ignored":1,"selected":2,"total":2}),
            JOB,
        )),
    ] {
        packet(root, receipt.clone(), false, None);
        packet(root, receipt.clone(), true, None);
        let doc: Value = serde_json::from_slice(&fs::read(root.join(JSON)).unwrap()).unwrap();
        assert_eq!(
            doc["receipts"].as_array().unwrap().len(),
            usize::from(receipt.is_some())
        );
        assert_eq!(doc["roadmap_counts"]["status"], "uncomputed");
        assert_eq!(
            doc["candidate_status"],
            "usable-core candidate, #853 not complete"
        );
        assert!(
            fs::read_to_string(root.join(MARKDOWN))
                .unwrap()
                .contains("does NOT authorize")
        );
    }
}

#[path = "promotion_packet/journey.rs"]
mod journey;
