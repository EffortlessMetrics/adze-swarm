//! Durable receipt writer/reader proofs (#1058 fix item 5).
//!
//! Exercises `xtask::proof` against a tiny fixture crate built by Cargo
//! itself (never the workspace build): a positive run retains a rereadable
//! receipt, non-execution/failure retains no success receipt, and a raw log
//! substituted from an unrelated success fails re-validation.

use std::path::PathBuf;
use std::sync::OnceLock;
use xtask::proof::{RAW_FILE_NAME, RECEIPT_FILE_NAME, STABLE_CANARY_COMMAND, run_command};

#[path = "support/package_wide_receipts.rs"]
mod package_wide;

fn fixture() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("adze proof receipt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"proof-receipt-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\nfirst = []\nsecond = []\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/lib.rs"),
            r#"
#[cfg(test)]
mod alpha {
    #[test]
    fn real_canary() { assert_eq!(2 + 2, 4); }

    #[test]
    fn other_canary() { assert_eq!(3 + 3, 6); }

    #[test]
    #[ignore = "intentionally ignored"]
    fn ignored_canary() {}

    #[test]
    fn failing_canary() { panic!("intentional fixture failure"); }
}
"#,
        )
        .unwrap();
        dir
    })
}

fn command(tail: &str) -> String {
    format!(
        r#"cargo test --manifest-path "{}" {tail}"#,
        fixture().join("Cargo.toml").display()
    )
}

fn out_dir(name: &str) -> PathBuf {
    let dir = fixture().join("receipts").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn run_fixture(out_name: &str, tail: &str) -> Result<PathBuf, String> {
    run_command(fixture(), &command(tail), &out_dir(out_name), None).map_err(|e| e.to_string())
}

// One xtask binary can be shared by several worktrees. Never let a
// caller's Git hook redirect this fixture's commits into their checkout.
fn isolated(program: &str, cwd: &std::path::Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    for (name, _) in std::env::vars_os() {
        // Windows environment keys can preserve mixed-case spellings.
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(name);
        }
    }
    cmd.current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", cwd.join("unused-config"));
    cmd
}

#[test]
fn cli_proves_the_invoking_workspace_from_a_member() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("other checkout");
    let src = root.join("member/src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = ['member']\nresolver = '2'\n",
    )
    .unwrap();
    std::fs::write(root.join(".gitignore"), "/Cargo.lock\n").unwrap();
    std::fs::write(
        root.join("member/Cargo.toml"),
        "[package]\nname = 'invoking-member'\nversion = '0.1.0'\nedition = '2021'\n",
    )
    .unwrap();
    std::fs::write(
        src.join("lib.rs"),
        "#[test]\nfn only_in_this_checkout() {}\n",
    )
    .unwrap();

    let git = |args: &[&str]| {
        let result = isolated("git", &root)
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .args([
                "-c",
                "user.name=Proof",
                "-c",
                "user.email=proof@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "git {args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "fixture"]);
    let head = git(&["rev-parse", "HEAD"]);

    // Model an invocation from another checkout's Git hook. Even a
    // successful test and strict readback could otherwise name its commit.
    git(&["init", "--quiet", "../caller"]);
    git(&[
        "-C",
        "../caller",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "caller",
    ]);
    let caller = tmp.path().join("caller");
    let foreign = caller.join(".git");
    let out = tmp.path().join("proof");
    let build = tmp.path().join("build");
    let run = isolated(env!("CARGO_BIN_EXE_xtask"), &src)
        .env("GIT_DIR", &foreign)
        .env("GIT_WORK_TREE", &caller)
        .env("GIT_COMMON_DIR", &foreign)
        .env("GIT_INDEX_FILE", foreign.join("index"))
        .env("GIT_OBJECT_DIRECTORY", foreign.join("objects"))
        .env("CARGO_TARGET_DIR", &build)
        .env("CARGO_BUILD_BUILD_DIR", &build)
        .env("CARGO_NET_OFFLINE", "true")
        .args(["proof", "run", "--command"])
        .arg("cargo test --manifest-path member/Cargo.toml --lib only_in_this_checkout -- --exact")
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let path = out.join(RECEIPT_FILE_NAME);
    let receipt = xtask::proof::read_receipt(&path).unwrap();
    assert_eq!(receipt.source_tree, format!("{head} (clean)"));
    assert_eq!(receipt.selected_test_ids, ["only_in_this_checkout"]);
    assert_eq!(receipt.counts.passed, 1);
    xtask::proof::validate_receipt_with_mode(&path, true).unwrap();
}

#[test]
fn cli_workspace_error_cannot_fall_back_to_the_build_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    // Prevent Cargo from finding an ancestor, even with a checkout-local TMPDIR.
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace\n").unwrap();
    let out = tmp.path().join("unused");
    let run = isolated(env!("CARGO_BIN_EXE_xtask"), tmp.path())
        .args([
            "proof",
            "run",
            "--command",
            "cargo test -p missing-member --lib",
            "--out",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert!(!run.status.success(), "{run:?}");
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("locate"),
        "{run:?}"
    );
    assert!(!out.exists(), "no workspace was selected");
}

#[test]
fn writer_retains_rereadable_receipt_for_fixture_canary() {
    let out = out_dir("positive");
    let receipt_path =
        run_fixture("positive", "alpha::real_canary -- --exact").expect("canary must pass");
    assert_eq!(receipt_path, out.join(RECEIPT_FILE_NAME));
    assert!(receipt_path.is_file(), "receipt JSON missing");
    assert!(out.join(RAW_FILE_NAME).is_file(), "raw log missing");

    let receipt = xtask::proof::read_receipt(&receipt_path).expect("receipt must parse");
    assert_eq!(receipt.selected_test_ids, vec!["alpha::real_canary"]);
    assert_eq!(receipt.counts.selected, 1);
    assert_eq!(receipt.counts.executed, 1);
    assert_eq!(receipt.counts.passed, 1);
    assert_eq!(receipt.counts.failed, 0);
    assert_eq!(receipt.child_exit_code, Some(0));
    xtask::proof::validate_receipt_file(&receipt_path).expect("disk receipt must validate");
    let legacy = without_run_inventory(&receipt_path);
    xtask::proof::validate_receipt_file(&legacy).expect("one executable owns the full selection");
}

#[test]
fn proof_validate_checks_features_and_profile_against_recorded_argv() {
    let path = run_fixture(
        "selectors",
        "--features first --features=second --profile=test alpha::real_canary -- --exact",
    )
    .expect("fixture run");
    let original = xtask::proof::read_receipt(&path).unwrap();
    assert_eq!(original.features, ["first", "second"]);
    assert_eq!(original.profile.as_deref(), Some("test"));

    // Keep the original raw log, selected tests and exit status unchanged.
    // A single edited field on either side must invalidate the receipt.
    let mut cleared = original.clone();
    cleared.features.clear();
    let mut reordered = original.clone();
    reordered.features.reverse();
    let mut omitted = original.clone();
    omitted.profile = None;
    let mut features_arg = original.clone();
    let mut profile_arg = original.clone();
    for (receipt, before, after) in [
        (&mut features_arg, "--features=second", "--features=first"),
        (&mut profile_arg, "--profile=test", "--profile=release"),
    ] {
        *receipt
            .command_argv
            .iter_mut()
            .find(|arg| *arg == before)
            .unwrap() = after.into();
    }
    for strict in [false, true] {
        let validate = |file: &std::path::Path| {
            let mut cli = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
            cli.args(["proof", "validate", "--receipt"]).arg(file);
            if strict {
                cli.arg("--require-ignore-intent");
            }
            cli.output().unwrap()
        };
        assert!(validate(&path).status.success(), "strict={strict}");
        for (label, field, receipt) in [
            ("cleared", "features", &cleared),
            ("reordered", "features", &reordered),
            ("omitted", "profile", &omitted),
            ("features-argv", "features", &features_arg),
            ("profile-argv", "profile", &profile_arg),
        ] {
            let edited = path.with_file_name(format!("{label}.json"));
            std::fs::write(&edited, serde_json::to_vec(receipt).unwrap()).unwrap();
            let result = validate(&edited);
            assert!(
                !result.status.success(),
                "{label} passed with strict={strict}"
            );
            let error = String::from_utf8_lossy(&result.stderr);
            assert!(
                error.contains(field) && error.contains("command_argv"),
                "{label}: {error}"
            );
        }
    }
}

fn validate_copy(path: &std::path::Path, failure: Option<&str>) {
    for strict in [false, true] {
        let mut cli = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
        cli.args(["proof", "validate", "--receipt"]).arg(path);
        if strict {
            cli.arg("--require-ignore-intent");
        }
        let output = cli.output().unwrap();
        assert_eq!(
            output.status.success(),
            failure.is_none(),
            "strict={strict} path={path:?} result={output:?}"
        );
        if let Some(message) = failure {
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains(message), "strict={strict} error={error}");
        }
    }
}

#[test]
fn copied_proof_checks_its_own_log_while_the_original_is_available() {
    let original = run_fixture("copied", "alpha::real_canary -- --exact").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(RECEIPT_FILE_NAME);
    let raw = dir.path().join(RAW_FILE_NAME);
    let original_log = original.with_file_name(RAW_FILE_NAME);
    std::fs::copy(&original, &copy).unwrap();
    std::fs::copy(&original_log, &raw).unwrap();
    validate_copy(&copy, None);

    std::fs::write(&raw, "truncated\n").unwrap();
    validate_copy(&copy, Some("raw output SHA-256 mismatch"));
    validate_copy(&original, None);

    // Nor should damage to the first copy invalidate a complete second copy.
    std::fs::copy(&original_log, &raw).unwrap();
    std::fs::write(&original_log, "truncated\n").unwrap();
    validate_copy(&copy, None);
    validate_copy(&original, Some("raw output SHA-256 mismatch"));
}

#[test]
fn copied_proof_requires_its_log_even_with_a_custom_name() {
    let out = out_dir("copied-name");
    let path = run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        Some(&out.join(".").join("named.json")),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("renamed.json");
    std::fs::copy(&path, &copy).unwrap();
    validate_copy(&copy, Some("raw-output.log"));
    std::fs::copy(out.join(RAW_FILE_NAME), dir.path().join(RAW_FILE_NAME)).unwrap();
    validate_copy(&copy, None);
}

#[test]
fn copied_proof_distinguishes_a_separate_ledger_from_a_sibling_log() {
    let out = out_dir("other-ledger-dir");
    let ledger = out.join("ledgers").join(RECEIPT_FILE_NAME);
    std::fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    std::fs::write(ledger.with_file_name(RAW_FILE_NAME), "unrelated\n").unwrap();
    run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        Some(&ledger),
    )
    .unwrap();
    validate_copy(&ledger, None);
    std::fs::write(out.join(RAW_FILE_NAME), "truncated\n").unwrap();
    validate_copy(&ledger, Some("raw output SHA-256 mismatch"));
}

#[test]
fn copied_proof_split_ledger_resolves_relative_output_from_the_writer() {
    let tmp = tempfile::tempdir_in(fixture()).unwrap();
    let result = isolated(env!("CARGO_BIN_EXE_xtask"), tmp.path())
        .args([
            "proof",
            "run",
            "--out",
            "logs",
            "--ledger",
            "index/record.json",
            "--command",
            &command("alpha::real_canary -- --exact"),
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let ledger = tmp.path().join("index/record.json");
    validate_copy(&ledger, None);
    let raw = tmp.path().join("logs").join(RAW_FILE_NAME);
    std::fs::copy(&raw, ledger.with_file_name(RAW_FILE_NAME)).unwrap();
    std::fs::remove_file(raw).unwrap();
    validate_copy(&ledger, Some("raw-output.log"));
}

#[cfg(unix)]
#[test]
fn copied_proof_rejects_a_link_back_to_the_original_log() {
    let path = run_fixture("copy-link", "alpha::real_canary -- --exact").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(RECEIPT_FILE_NAME);
    std::fs::copy(&path, &copy).unwrap();
    std::os::unix::fs::symlink(
        path.with_file_name(RAW_FILE_NAME),
        dir.path().join(RAW_FILE_NAME),
    )
    .unwrap();
    validate_copy(&copy, Some("regular raw output file"));
}

#[test]
fn copied_proof_prefers_a_local_log_for_an_older_receipt() {
    let path = run_fixture("copied-legacy", "alpha::real_canary -- --exact").unwrap();
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("raw_output_layout");
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join(RECEIPT_FILE_NAME);
    std::fs::write(&old, serde_json::to_vec(&json).unwrap()).unwrap();
    // A legacy ledger may keep only the stored reference. It can even
    // have the same name as a log in a different directory.
    validate_copy(&old, None);
    let raw = dir.path().join(RAW_FILE_NAME);
    std::fs::copy(&old, &raw).unwrap();
    validate_copy(&raw, None);
    std::fs::write(&raw, "truncated\n").unwrap();
    validate_copy(&old, Some("raw output SHA-256 mismatch"));
    std::fs::copy(path.with_file_name(RAW_FILE_NAME), &raw).unwrap();
    validate_copy(&old, None);
}

#[test]
fn copied_proof_rejects_a_separate_log_relative_to_the_reader() {
    let receipt = run_fixture("split-cwd", "alpha::real_canary -- --exact").unwrap();
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    json["raw_output_layout"] = "separate".into();
    json["raw_output_ref"] = RAW_FILE_NAME.into();
    let tmp = tempfile::tempdir().unwrap();
    let ledger = tmp.path().join("record.json");
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();
    // The current directory contains a valid log for exactly this selection.
    let result = isolated(env!("CARGO_BIN_EXE_xtask"), receipt.parent().unwrap())
        .args(["proof", "validate", "--receipt"])
        .arg(&ledger)
        .output()
        .unwrap();
    assert!(!result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("absolute"));
}

#[cfg(unix)]
#[test]
fn copied_proof_refuses_lossy_split_paths_before_running() {
    use std::os::unix::ffi::OsStringExt;

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join(std::ffi::OsString::from_vec(vec![0xff]));
    let ledger = tmp.path().join("index.json");
    let err = run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        Some(&ledger),
    )
    .unwrap_err();
    assert!(err.to_string().contains("UTF-8"), "{err:#}");
    assert!(!out.join(".proof-attempt").exists());
    assert!(!out.join(RAW_FILE_NAME).exists());
    assert!(!ledger.exists());
}

#[test]
fn writer_honors_ledger_path_for_receipt_json() {
    let out = out_dir("ledger");
    let ledger = out.join("nested").join("ledger.json");
    let written = run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        Some(ledger.as_path()),
    )
    .expect("canary must pass");
    assert_eq!(written, ledger);
    assert!(ledger.is_file(), "ledger JSON missing");
    assert!(out.join(RAW_FILE_NAME).is_file(), "raw log missing");
    xtask::proof::validate_receipt_file(&ledger).expect("ledger receipt must validate");
}

#[test]
fn zero_selection_fixture_fails_without_receipt() {
    // Negative control per the #995/#1058 contract: a filter matching no
    // compiled test must fail, never retain a vacuous receipt.
    let out = out_dir("zero");
    let err = run_fixture("zero", "audit_no_such_test_9ef921 -- --exact")
        .expect_err("nonexistent filter must fail");
    assert!(
        err.contains("zero tests"),
        "expected ZeroSelection, got: {err}"
    );
    assert!(
        !out.join(RECEIPT_FILE_NAME).is_file(),
        "zero-selection must not retain a receipt"
    );
    // The attempt is reserved even though this failure produced neither
    // a receipt nor a child log.
    let err = run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        None,
    )
    .expect_err("a zero-selection attempt still used this directory");
    assert!(err.to_string().contains("use a fresh --out"), "{err:#}");
    assert!(!out.join(RAW_FILE_NAME).exists());
}

#[test]
fn test_used_output_is_rejected_before_a_zero_or_ignored_rerun() {
    let out = out_dir("used-output");
    // Existing empty directories remain supported (for example, mktemp -d).
    std::fs::create_dir_all(&out).unwrap();
    let receipt_path = run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        None,
    )
    .expect("first attempt must pass");
    let prior_receipt = std::fs::read(&receipt_path).unwrap();
    let prior_raw = std::fs::read(out.join(RAW_FILE_NAME)).unwrap();
    // Use the *same* --out, not run_fixture(), which prepares a clean dir.
    for tail in [
        "audit_no_such_test_9ef921 -- --exact",
        "alpha::ignored_canary -- --exact",
    ] {
        let err = run_command(fixture(), &command(tail), &out, None).unwrap_err();
        assert!(err.to_string().contains("use a fresh --out"), "{err:#}");
    }
    assert_eq!(std::fs::read(&receipt_path).unwrap(), prior_receipt);
    assert_eq!(std::fs::read(out.join(RAW_FILE_NAME)).unwrap(), prior_raw);
    // Validation is still allowed for the explicit historical artifact.
    xtask::proof::validate_receipt_file(&receipt_path).unwrap();
}

#[test]
fn test_used_custom_ledger_is_rejected_before_running_and_left_intact() {
    let first_out = out_dir("ledger-first");
    let ledger = first_out.join("separate.json");
    run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &first_out,
        Some(&ledger),
    )
    .expect("first attempt must pass");
    let prior = std::fs::read(&ledger).unwrap();
    let second_out = out_dir("ledger-second");
    let err = run_command(
        fixture(),
        &command("alpha::other_canary -- --exact"),
        &second_out,
        Some(&ledger),
    )
    .expect_err("must not write over a previously valid custom ledger");
    assert!(err.to_string().contains("use a fresh --ledger"), "{err:#}");
    assert_eq!(std::fs::read(&ledger).unwrap(), prior);
    assert!(!second_out.join(RAW_FILE_NAME).exists());
    xtask::proof::validate_receipt_file(&ledger).unwrap();
}

#[test]
fn test_legacy_output_without_attempt_marker_is_rejected_and_preserved() {
    for artifact in [RAW_FILE_NAME, RECEIPT_FILE_NAME] {
        let out = out_dir(&format!("legacy-{artifact}"));
        std::fs::create_dir_all(&out).unwrap();
        let path = out.join(artifact);
        std::fs::write(&path, b"previous-format artifact").unwrap();
        let err = run_command(
            fixture(),
            &command("alpha::real_canary -- --exact"),
            &out,
            None,
        )
        .expect_err("an earlier attempt's files cannot be reused in place");
        assert!(err.to_string().contains("use a fresh --out"), "{err:#}");
        assert_eq!(std::fs::read(path).unwrap(), b"previous-format artifact");
    }
}

#[test]
fn test_custom_ledger_cannot_alias_an_attempt_artifact() {
    let out = out_dir("alias");
    for name in [RAW_FILE_NAME, ".proof-attempt"] {
        let ledger = out.join(".").join(name);
        let err = run_command(
            fixture(),
            &command("alpha::real_canary -- --exact"),
            &out,
            Some(&ledger),
        )
        .expect_err("a custom ledger cannot also be an attempt artifact");
        assert!(
            err.to_string().contains("--ledger must not name"),
            "{err:#}"
        );
        assert!(!ledger.exists());
    }
}

#[test]
fn test_concurrent_attempts_cannot_both_claim_one_output_directory() {
    let out = out_dir("concurrent-out");
    let command = command("alpha::real_canary -- --exact");
    let barrier = std::sync::Barrier::new(2);
    let attempt = || {
        barrier.wait();
        run_command(fixture(), &command, &out, None)
    };
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(attempt);
        let second = scope.spawn(attempt);
        (first.join().unwrap(), second.join().unwrap())
    });
    let (receipt, err) = match (first, second) {
        (Ok(receipt), Err(err)) | (Err(err), Ok(receipt)) => (receipt, err),
        otherwise => panic!("expected one successful attempt: {otherwise:?}"),
    };
    assert!(err.to_string().contains("use a fresh --out"), "{err:#}");
    xtask::proof::validate_receipt_file(&receipt).unwrap();
}

#[test]
fn ignored_only_fixture_fails_without_receipt() {
    let out = out_dir("ignored");
    let err = run_fixture("ignored", "alpha::ignored_canary -- --exact")
        .expect_err("ignored-only selection must fail");
    assert!(err.contains("ignored-only selection"), "{err}");
    assert!(!out.join(RECEIPT_FILE_NAME).exists());
}

#[test]
fn failed_fixture_preserves_raw_log_but_not_success_receipt() {
    let out = out_dir("failed");
    let err = run_fixture("failed", "alpha::failing_canary -- --exact")
        .expect_err("failing child must fail");
    assert!(err.contains("test child failed"), "{err}");
    assert!(!out.join(RECEIPT_FILE_NAME).exists());
    let raw = std::fs::read_to_string(out.join(RAW_FILE_NAME)).unwrap();
    assert!(raw.contains("alpha::failing_canary"), "{raw}");
    assert!(raw.contains("test result: FAILED."), "{raw}");
    let err = run_command(
        fixture(),
        &command("alpha::real_canary -- --exact"),
        &out,
        None,
    )
    .expect_err("a retry must not wipe the failed attempt");
    assert!(err.to_string().contains("use a fresh --out"), "{err:#}");
    assert_eq!(
        std::fs::read_to_string(out.join(RAW_FILE_NAME)).unwrap(),
        raw
    );
    assert!(!out.join(RECEIPT_FILE_NAME).exists());
}

#[test]
fn same_count_log_from_another_real_canary_fails_revalidation() {
    let receipt_path =
        run_fixture("original-log", "alpha::real_canary -- --exact").expect("canary must pass");
    let other_path =
        run_fixture("other-log", "alpha::other_canary -- --exact").expect("other canary must pass");
    let receipt = xtask::proof::read_receipt(&receipt_path).unwrap();
    let other = xtask::proof::read_receipt(&other_path).unwrap();
    assert_eq!(receipt.counts, other.counts);
    assert_eq!(receipt.counts.passed, 1);
    assert_ne!(receipt.selected_test_ids, other.selected_test_ids);

    std::fs::copy(&other.raw_output_ref, &receipt.raw_output_ref).unwrap();
    let err = xtask::proof::validate_receipt_file(&receipt_path)
        .expect_err("a passing raw log from the other selection must not validate");
    assert!(
        err.to_string().contains("raw output SHA-256 mismatch"),
        "{err}"
    );
}

#[test]
fn legacy_receipt_without_raw_binding_is_rejected() {
    let receipt_path =
        run_fixture("legacy", "alpha::real_canary -- --exact").expect("canary must pass");
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
    assert!(
        json.as_object_mut()
            .unwrap()
            .remove("raw_output_sha256")
            .is_some()
    );
    std::fs::write(&receipt_path, serde_json::to_vec(&json).unwrap()).unwrap();
    let err = xtask::proof::validate_receipt_file(&receipt_path)
        .expect_err("a count-only legacy receipt must be regenerated");
    assert!(format!("{err:#}").contains("missing field `raw_output_sha256`"));
}

#[test]
fn tampered_raw_log_fails_revalidation() {
    let receipt_path =
        run_fixture("tampered", "alpha::real_canary -- --exact").expect("canary must pass");
    let receipt = xtask::proof::read_receipt(&receipt_path).expect("receipt must parse");
    let raw_path = PathBuf::from(&receipt.raw_output_ref);
    std::fs::write(
        &raw_path,
        "running 1 test\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n",
    )
    .unwrap();
    let err = xtask::proof::validate_receipt_file(&receipt_path)
        .expect_err("tampered raw output must fail");
    assert!(
        err.to_string().contains("invalid"),
        "expected invalid receipt, got: {err}"
    );
}

#[test]
fn stable_canary_command_is_runner_supported() {
    // The default canary must survive the runner's strict flag parsing:
    // `--test` + one filter + `--exact` only, and the `ts-compat` feature the
    // file-level cfg requires (omitting it compiles to zero tests).
    assert!(
        STABLE_CANARY_COMMAND.contains("--test projection_equivalence"),
        "{STABLE_CANARY_COMMAND}"
    );
    assert!(
        STABLE_CANARY_COMMAND.contains("--exact"),
        "{STABLE_CANARY_COMMAND}"
    );
    assert!(
        !STABLE_CANARY_COMMAND.contains("--nocapture"),
        "runner rejects harness flags besides --exact"
    );
    for feature in ["pure-rust", "glr", "ts-compat", "serialization"] {
        assert!(
            STABLE_CANARY_COMMAND.contains(feature),
            "missing feature {feature}: {STABLE_CANARY_COMMAND}"
        );
    }
}

fn without_run_inventory(path: &std::path::Path) -> PathBuf {
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(json.as_object_mut().unwrap().remove("runs").is_some());
    let legacy = path.with_file_name("legacy-inventory.json");
    std::fs::write(&legacy, serde_json::to_vec(&json).unwrap()).unwrap();
    legacy
}

#[test]
fn retained_test_selection_belongs_to_its_executable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("tests")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='pair'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    for target in ["left", "right"] {
        std::fs::write(
            root.join(format!("tests/{target}.rs")),
            format!("#[test] fn {target}_canary() {{}}\n#[test] fn shared_canary() {{}}\n"),
        )
        .unwrap();
    }
    // One extra ignored test makes both the target selection sizes and outcomes distinct.
    std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("tests/right.rs"))
        .and_then(|mut file| {
            std::io::Write::write_all(&mut file, b"#[test] #[ignore] fn ignored_canary() {}\n")
        })
        .unwrap();
    let receipt_path = run_command(
        root,
        "cargo test -p pair canary",
        &root.join("receipt"),
        None,
    );
    let receipt_path = receipt_path.unwrap();
    xtask::proof::validate_receipt_file(&receipt_path).unwrap();
    let mut receipt = xtask::proof::read_receipt(&receipt_path).unwrap();
    assert_eq!(receipt.executables.len(), 2);
    assert_eq!(receipt.counts.passed, 4);
    assert_eq!(receipt.counts.selected, 5);
    assert_eq!(receipt.counts.ignored, 1);
    let legacy = without_run_inventory(&receipt_path);
    let err = xtask::proof::validate_receipt_file(&legacy).unwrap_err();
    assert!(
        err.to_string().contains("missing executable run inventory"),
        "{err}"
    );
    let runs = receipt.runs.as_mut().unwrap();
    let (first, rest) = runs.split_at_mut(1);
    std::mem::swap(
        &mut first[0].selected_test_ids,
        &mut rest[0].selected_test_ids,
    );
    let other = root.join("different-association.json");
    std::fs::write(&other, serde_json::to_vec(&receipt).unwrap()).unwrap();
    let err = xtask::proof::validate_receipt_file(&other).unwrap_err();
    assert!(
        err.to_string()
            .contains("test IDs disagree with this executable's selection"),
        "{err}"
    );
    eprintln!("{err}");
}
