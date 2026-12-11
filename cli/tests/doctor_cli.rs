//! Real-binary controls for `adze doctor` (#1131 wiring slice).
//! Doctor is read-only: it must never create a lockfile, target dir, or
//! any other file in the inspected project.

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn write_project(dir: &Path, with_lock: bool) {
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nadze = \"0.10\"\n\n\
         [features]\ndefault = [\"pure-rust\"]\npure-rust = []\n",
    )
    .expect("manifest");
    if with_lock {
        fs::write(dir.join("Cargo.lock"), "# lock\n").expect("lock");
    }
}

fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            let path = entry.expect("entry").path();
            (path.clone(), fs::read(&path).expect("read file"))
        })
        .collect();
    entries.sort();
    entries
}

fn doctor_json(dir: &Path) -> (Value, std::process::Output) {
    let output = cargo_bin_cmd!("adze")
        .args(["doctor", "--path"])
        .arg(dir)
        .args(["--format", "json"])
        .output()
        .expect("run doctor");
    let json: Value = serde_json::from_slice(&output.stdout).expect("doctor json stdout");
    (json, output)
}

fn check<'a>(json: &'a Value, id: &str) -> &'a Value {
    json["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|check| check["id"] == id)
        .expect("check row")
}

#[test]
fn test_doctor_help_lists_command() {
    cargo_bin_cmd!("adze")
        .args(["doctor", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("read-only"));
}

#[test]
fn test_doctor_healthy_project_passes_and_preserves_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    write_project(temp.path(), true);
    let before = snapshot(temp.path());
    let (json, output) = doctor_json(temp.path());
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(json["schema"], "adze.doctor.v1");
    assert_eq!(json["summary"], "checks_passed");
    assert_eq!(json["exit_code"], 0);
    for id in ["project", "toolchain", "dependencies", "features"] {
        assert_eq!(check(&json, id)["status"], "passed", "check {id}");
    }
    assert_eq!(
        snapshot(temp.path()),
        before,
        "doctor must not modify the project"
    );
}

#[test]
fn test_doctor_missing_manifest_is_blocked_not_success() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (json, output) = doctor_json(temp.path());
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(json["summary"], "blocked");
    assert_eq!(check(&json, "project")["status"], "blocked");
    assert_eq!(check(&json, "dependencies")["status"], "not_run");
}

#[test]
fn test_doctor_without_lockfile_is_incomplete_and_creates_nothing() {
    let temp = tempfile::tempdir().expect("tempdir");
    write_project(temp.path(), false);
    let (json, output) = doctor_json(temp.path());
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json["summary"], "incomplete");
    assert_eq!(check(&json, "dependencies")["status"], "unknown");
    assert!(!temp.path().join("Cargo.lock").exists());
    assert!(!temp.path().join("target").exists());
}

#[test]
fn test_doctor_workspace_member_uses_workspace_root_lockfile() {
    let root = tempfile::tempdir().expect("workspace root");
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"member\"]\n",
    )
    .expect("workspace manifest");
    fs::write(root.path().join("Cargo.lock"), "# lock\n").expect("workspace lock");
    let member = root.path().join("member");
    fs::create_dir(&member).expect("member dir");
    write_project(&member, false);
    let (json, output) = doctor_json(&member);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(check(&json, "dependencies")["status"], "passed");
    assert!(!member.join("Cargo.lock").exists());
}

#[test]
fn test_doctor_selected_target_wins_over_caller_cwd_and_text_agrees() {
    let caller = tempfile::tempdir().expect("caller");
    let target = tempfile::tempdir().expect("target");
    write_project(target.path(), true);
    // Caller has no manifest; a caller-CWD resolver would report blocked.
    let output = cargo_bin_cmd!("adze")
        .current_dir(caller.path())
        .args(["doctor", "--path"])
        .arg(target.path())
        .assert()
        .success();
    let text = String::from_utf8(output.get_output().stdout.clone()).expect("utf8");
    assert!(text.contains("Adze doctor: checks_passed"), "{text}");
    assert!(text.contains("[passed] project:"), "{text}");
    // Direct Cargo.toml form selects the same project.
    let (json, direct) = doctor_json(&target.path().join("Cargo.toml"));
    assert!(direct.status.success());
    assert_eq!(check(&json, "project")["status"], "passed");
}

#[test]
fn test_doctor_malformed_manifest_requires_manual_repair() {
    let root = tempfile::tempdir().expect("project root");
    let project = root.path().join("project Ω");
    fs::create_dir(&project).expect("project");
    write_project(&project, true);
    fs::write(
        project.join("build.rs"),
        r#"fn main() { std::fs::write("build-ran", b"ran").unwrap(); }"#,
    )
    .expect("build sentinel");
    let manifest = project.join("Cargo.toml");
    let valid = fs::read_to_string(&manifest).expect("valid manifest");
    fs::write(&manifest, format!("{valid}broken = [\n")).expect("break manifest");
    let before = snapshot(&project);
    let (json, output) = doctor_json(&manifest);
    assert_eq!(output.status.code(), Some(1));
    let row = check(&json, "project");
    assert_eq!(row["status"], "blocked");
    let action = row["next_action"].as_str().expect("repair guidance");
    assert!(
        action.contains("TOML") && action.contains("rerun"),
        "{action}"
    );
    for id in ["dependencies", "features"] {
        assert_eq!(check(&json, id)["status"], "not_run");
    }
    assert_eq!(snapshot(&project), before);

    fs::write(&manifest, valid).expect("repair manifest");
    let repaired = snapshot(&project);
    let (json, output) = doctor_json(&manifest);
    assert!(output.status.success());
    assert_eq!(json["summary"], "checks_passed");
    assert_eq!(snapshot(&project), repaired);
}
