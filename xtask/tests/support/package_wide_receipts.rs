//! Cheap, real Cargo and Git fixtures for the opt-in support command.

use super::isolated;
use std::fs;
use std::path::{Path, PathBuf};

fn git(root: &Path, args: &[&str]) -> String {
    let r = isolated("git", root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(r.status.success(), "{r:?}");
    String::from_utf8(r.stdout).unwrap().trim().to_owned()
}

fn project(temp: &Path, source: &str) -> PathBuf {
    let root = temp.join("fixture checkout");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("docs/status")).unwrap();
    fs::create_dir_all(root.join("xtask/tests/support")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = 'adze-glr-core'\nversion = '0.0.0'\nedition = '2024'\n",
    )
    .unwrap();
    fs::write(root.join(".gitignore"), "/Cargo.lock\n").unwrap();
    fs::write(root.join("src/lib.rs"), source).unwrap();
    fs::write(
        root.join("docs/status/SUPPORT_TIERS.md"),
        include_str!("../../../docs/status/SUPPORT_TIERS.md"),
    )
    .unwrap();
    fs::write(
        root.join("xtask/tests/support/package_wide_ledger_rows.rs"),
        include_str!("package_wide_ledger_rows.rs"),
    )
    .unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "fixture"]);
    root
}

fn rows(root: &Path, out: &Path, check: bool, error: Option<&str>) {
    let mut cmd = isolated(env!("CARGO_BIN_EXE_xtask"), &root.join("src"));
    cmd.args(["proof", "package-wide", "--group", "glr-core", "--out"])
        .arg(out)
        .env("CARGO_NET_OFFLINE", "true")
        // Neither clean-source discovery nor readback can use the hook's repository.
        .env("GIT_DIR", root.join("wrong-repository"))
        .env("GIT_INDEX_FILE", root.join("wrong-index"))
        .env("CARGO_TARGET_DIR", root.join("wrong-target"))
        .env("CARGO_BUILD_BUILD_DIR", root.join("wrong-build"));
    if check {
        cmd.arg("--check");
    }
    let result = cmd.output().unwrap();
    let log = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.success(), error.is_none(), "{result:?}");
    if let Some(message) = error {
        assert!(log.contains(message), "expected {message:?} in {log}");
    }
    assert!(!root.join("wrong-target").exists() && !root.join("wrong-build").exists());
}

const OK: &str =
    "#[test] fn conflict() {} #[test] #[ignore] fn conflict_later() {} #[test] fn ambiguity() {}";

#[test]
fn retained_group_binds_both_rows_to_the_clean_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let root = project(temp.path(), OK);
    let out = temp.path().join("results");
    rows(&root, &out, false, None);
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        3,
        "only the two rows and their completion file remain"
    );
    let first = out.join("05/proof-receipt.json");
    let receipt = xtask::proof::read_receipt(&first).unwrap();
    assert_eq!(receipt.selected_test_ids.len(), 2);
    assert_eq!(receipt.counts.passed, 1);
    assert_eq!(receipt.counts.ignored, 1);
    assert_eq!(
        receipt.source_tree,
        format!("{} (clean)", git(&root, &["rev-parse", "HEAD"]))
    );
    let second = out.join("06/proof-receipt.json");
    let other = xtask::proof::read_receipt(&second).unwrap();
    assert_eq!(other.selected_test_ids, ["ambiguity"]);
    assert_eq!(receipt.executables, other.executables);
    assert!(!Path::new(&receipt.executables[0].path).exists());
    rows(&root, &out, false, Some("fresh"));
    let copy = temp.path().join("moved");
    fs::rename(&out, &copy).unwrap();
    rows(&root, &copy, true, None);
    let first = copy.join("05/proof-receipt.json");
    let bytes = fs::read(&first).unwrap();
    // A syntactically valid replacement with the same observations must
    // still match the bytes checked before the build was removed.
    let mut changed = bytes.clone();
    changed.push(b'\n');
    fs::write(&first, &changed).unwrap();
    rows(&root, &copy, true, Some("SHA256SUMS"));
    let mut edited: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    edited["toolchain"] = "other compiler".into();
    fs::write(&first, serde_json::to_vec(&edited).unwrap()).unwrap();
    rows(&root, &copy, true, Some("toolchain"));
    fs::write(&first, &bytes).unwrap();
    let second = copy.join("06");
    for file in ["proof-receipt.json", "raw-output.log"] {
        fs::copy(second.join(file), first.with_file_name(file)).unwrap();
    }
    rows(&root, &copy, true, Some("command"));
    fs::write(&first, bytes).unwrap();
    rows(&root, &copy, true, Some("SHA-256 mismatch"));
}

#[test]
fn changed_checkout_and_ledger_cannot_claim_a_retained_group() {
    let temp = tempfile::tempdir().unwrap();
    let root = project(temp.path(), OK);
    let out = temp.path().join("rows");
    rows(&root, &out, false, None);
    let ledger = root.join("docs/status/SUPPORT_TIERS.md");
    fs::write(root.join("untracked"), "dirty").unwrap();
    rows(&root, &out, true, Some("clean"));
    let unused = temp.path().join("unused");
    rows(&root, &unused, false, Some("clean"));
    assert!(!unused.exists());
    fs::remove_file(root.join("untracked")).unwrap();
    git(&root, &["commit", "-qm", "other commit", "--allow-empty"]);
    rows(&root, &out, true, Some("source"));
    fs::write(&ledger, "row removed\n").unwrap();
    git(&root, &["commit", "-qam", "change ledger"]);
    rows(&root, &unused, false, Some("SUPPORT_TIERS.md"));
    assert!(!unused.exists());
}

#[test]
fn failed_group_keeps_the_first_row_and_refuses_incomplete_readback() {
    let temp = tempfile::tempdir().unwrap();
    let root = project(
        temp.path(),
        "#[test] fn conflict() {} #[test] fn ambiguity() { panic!() }",
    );
    let out = temp.path().join("rows");
    rows(&root, &out, false, Some("06"));
    assert!(out.join("05/proof-receipt.json").is_file());
    assert!(!out.join("06/proof-receipt.json").exists());
    assert!(out.join("06/raw-output.log").is_file());
    rows(&root, &out, true, Some("06"));
    rows(&root, &out, false, Some("fresh"));
}

#[test]
fn hidden_tracked_edits_do_not_qualify_as_clean_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = project(temp.path(), OK);
    let out = temp.path().join("results");
    rows(&root, &out, false, None);
    for (set, unset) in [
        ("--assume-unchanged", "--no-assume-unchanged"),
        ("--skip-worktree", "--no-skip-worktree"),
    ] {
        git(&root, &["update-index", set, "src/lib.rs"]);
        fs::write(
            root.join("src/lib.rs"),
            format!("{OK}\n// concealed change\n"),
        )
        .unwrap();
        assert!(git(&root, &["status", "--porcelain"]).is_empty());
        rows(&root, &out, true, Some("hidden"));
        let attempt = temp.path().join("unused");
        rows(&root, &attempt, false, Some("hidden"));
        assert!(!attempt.exists());
        fs::write(root.join("src/lib.rs"), OK).unwrap();
        git(&root, &["update-index", unset, "src/lib.rs"]);
    }
}

#[cfg(unix)]
#[test]
fn a_failed_live_executable_check_cannot_be_replayed_as_success() {
    let temp = tempfile::tempdir().unwrap();
    let root = project(
        temp.path(),
        r#"
        #[test] fn conflict() {}
        #[test] fn ambiguity() {
            let exe = std::env::current_exe().unwrap();
            std::fs::rename(&exe, exe.with_extension("moved")).unwrap();
        }
    "#,
    );
    let out = temp.path().join("results");
    rows(&root, &out, false, Some("06"));
    for id in ["05", "06"] {
        let path = out.join(id).join("proof-receipt.json");
        xtask::proof::validate_receipt_with_mode(&path, true).unwrap();
    }
    assert!(!out.join("SHA256SUMS").exists());
    rows(&root, &out, true, Some("SHA256SUMS"));
}

#[test]
fn later_row_cannot_change_a_previously_verified_pair() {
    for (file, live_error, saved_error) in [
        ("proof-receipt.json", "receipt changed", "SHA256SUMS"),
        ("raw-output.log", "SHA-256 mismatch", "SHA-256 mismatch"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let code = r#"
            #[test] fn conflict() {}
            #[test] fn ambiguity() {
                let build = std::path::PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
                let first = build.parent().unwrap().join("05/FILE");
                // A trailing newline changes a receipt's bytes but keeps the JSON valid.
                let mut bytes = std::fs::read(&first).unwrap();
                bytes.push(b'\n');
                std::fs::write(first, bytes).unwrap();
            }
        "#
        .replace("FILE", file);
        let root = project(temp.path(), &code);
        let out = temp.path().join("results");
        rows(&root, &out, false, Some(live_error));
        // Both tests finished and each row had passed the live check.
        assert!(out.join("06/proof-receipt.json").is_file());
        assert!(!out.join("SHA256SUMS").exists());
        rows(&root, &out, true, Some(saved_error));
    }
}
