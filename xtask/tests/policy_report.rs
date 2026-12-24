//! A policy finding is advisory. A check that did not run is an error.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn workspace() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::create_dir_all(dir.join("member/src")).unwrap();
    fs::create_dir(dir.join("policy")).unwrap();
    fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
    fs::write(
        dir.join("policy/package-boundary.toml"),
        "[[package]]\npath = 'member'\ncategory = 'published'\nproduction_use = true\n",
    )
    .unwrap();
    fs::write(dir.join("policy/clippy-lints.toml"), "msrv = '1.95'\n").unwrap();
    fs::write(
        dir.join("member/src/lib.rs"),
        "pub fn number() -> i32 { Some(4).unwrap() }\n",
    )
    .unwrap();
    root
}

fn report(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("policy-report")
        .current_dir(dir)
        // Exercise an unpacked fixture even under a checkout-local TMPDIR.
        .env("GIT_DIR", dir.join("not-a-repository"))
        .output()
        .unwrap()
}

fn summary(dir: &Path) -> String {
    fs::read_to_string(dir.join("target/policy/policy-report.md")).unwrap()
}

#[test]
fn findings_stay_advisory_and_all_three_sections_are_current() {
    let root = workspace();
    let dir = root.path();
    let run = report(dir);
    assert!(run.status.success(), "{run:?}");
    let text = summary(dir);
    for title in ["## No-panic", "## File policy", "## Lint policy"] {
        assert_eq!(text.matches(title).count(), 1, "{text}");
    }
    assert!(text.contains("member/src/lib.rs"), "{text}");
    assert!(
        text.contains("Cargo.toml is missing workspace.package.rust-version"),
        "{text}"
    );
    assert!(text.contains("policy/clippy-lints.toml"), "{text}");
}

#[test]
fn failed_component_cannot_reuse_a_previous_report() {
    for (policy, artifact, label) in [
        ("package-boundary", "no-panic", "No-panic"),
        ("non-rust-allowlist", "file-policy", "File policy"),
        ("clippy-lints", "lint-policy", "Lint policy"),
    ] {
        let root = workspace();
        let dir = root.path();
        assert!(report(dir).status.success());
        let output = dir.join("target/policy");
        fs::write(output.join(format!("{artifact}.md")), "STALE RESULT").unwrap();
        fs::write(output.join("policy-report.md"), "STALE RESULT").unwrap();
        fs::write(dir.join(format!("policy/{policy}.toml")), "[broken\n").unwrap();

        let run = report(dir);
        assert!(!run.status.success(), "{policy}: {run:?}");
        let errors = String::from_utf8_lossy(&run.stderr);
        assert!(
            errors.contains(label) && errors.contains(&format!("{policy}.toml")),
            "{errors}"
        );
        let text = summary(dir);
        assert!(
            text.contains(&format!("## {label}\n\n**Check failed.")),
            "{text}"
        );
        assert!(!text.contains("STALE RESULT"), "{text}");
        if label != "Lint policy" {
            assert!(text.contains("workspace.package.rust-version"), "{text}");
        }
    }
}

#[test]
fn missing_inputs_report_every_failed_component() {
    let root = workspace();
    let dir = root.path();
    fs::remove_file(dir.join("policy/package-boundary.toml")).unwrap();
    fs::remove_file(dir.join("policy/clippy-lints.toml")).unwrap();
    let run = report(dir);
    assert!(!run.status.success(), "{run:?}");
    let errors = String::from_utf8_lossy(&run.stderr);
    for file in ["package-boundary.toml", "clippy-lints.toml"] {
        assert!(errors.contains(file), "{errors}");
    }
    let text = summary(dir);
    assert_eq!(text.matches("**Check failed.").count(), 2, "{text}");
    assert!(
        text.contains("## File policy") && text.contains("unallowlisted"),
        "{text}"
    );
}

#[test]
fn component_output_failure_is_fatal() {
    let root = workspace();
    let dir = root.path();
    fs::create_dir_all(dir.join("target/policy/file-policy.md")).unwrap();
    let run = report(dir);
    assert!(!run.status.success(), "{run:?}");
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("File policy"),
        "{run:?}"
    );
    assert!(summary(dir).contains("## File policy\n\n**Check failed."));
}

#[test]
fn replacing_a_summary_keeps_a_linked_copy_intact() {
    let root = workspace();
    let dir = root.path();
    let output = dir.join("target/policy/policy-report.md");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    let saved = dir.join("saved.md");
    fs::write(&saved, "previous run").unwrap();
    fs::hard_link(&saved, &output).unwrap();

    let run = report(dir);
    assert!(run.status.success(), "{run:?}");
    assert!(summary(dir).contains("## File policy"));
    assert_eq!(fs::read_to_string(&saved).unwrap(), "previous run");
}

#[test]
fn rejects_a_component_report_with_the_wrong_heading() {
    let root = workspace();
    let dir = root.path();
    let output = dir.join("target/policy");
    fs::create_dir_all(&output).unwrap();
    let file_report = output.join("file-policy.md");
    fs::write(&file_report, "old file report").unwrap();
    fs::hard_link(file_report, output.join("lint-policy.md")).unwrap();

    let run = report(dir);
    assert!(!run.status.success(), "{run:?}");
    assert!(String::from_utf8_lossy(&run.stderr).contains("file-policy.md"));
    let text = summary(dir);
    assert!(text.contains("## File policy\n\n**Check failed."), "{text}");
    assert_eq!(
        text.matches("workspace.package.rust-version").count(),
        1,
        "{text}"
    );
}
