//! Real-binary controls for `adze doctor` (#1131 wiring slice).
//! Doctor is read-only: it must never create a lockfile, target dir, or
//! any other file in the inspected project.

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

// Test-only slice of the Windows runner: only Cancellation::exit_code is
// referenced, so the uncaptured API is expectedly dead in this binary.
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/runner_windows.rs"]
mod runner_windows;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/runner_windows_handles.rs"]
mod runner_windows_handles;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/runner_windows_request.rs"]
mod runner_windows_request;

fn lock(dir: &Path) {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(dir)
        .args(["generate-lockfile", "--offline"])
        .output()
        .expect("generate real offline fixture lock");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write_project(dir: &Path, with_lock: bool) {
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "").unwrap();
    // Doctor reports what the project selects. Without a pin that is the
    // machine's default toolchain, which can be beta or nightly.
    fs::write(
        dir.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.95.0\"\n",
    )
    .unwrap();
    for name in ["adze", "adze-tool"] {
        let dependency = dir.join("deps").join(name);
        fs::create_dir_all(dependency.join("src")).unwrap();
        fs::write(dependency.join("src/lib.rs"), "").unwrap();
        fs::write(dependency.join("Cargo.toml"),format!(
            "[package]\nname = \"{name}\"\nversion = \"0.10.0\"\nedition = \"2024\"\n[features]\npure-rust = []\n"
        )).unwrap();
    }
    fs::write(
        dir.join("Cargo.toml"),
        r#"[package]
name = "fixture"
version = "0.1.0"
edition = "2024"

[dependencies]
adze = { path = "deps/adze", version = "0.10" }

[build-dependencies]
adze-tool = { path = "deps/adze-tool", version = "0.10" }

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
"#,
    )
    .expect("manifest");
    if with_lock {
        lock(dir);
    }
}

fn snapshot(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut entries: Vec<_> = walkdir::WalkDir::new(dir)
        .into_iter()
        .map(|entry| {
            let entry = entry.unwrap();
            let path = entry.into_path();
            let bytes = path.is_file().then(|| fs::read(&path).expect("read file"));
            (path, bytes)
        })
        .collect();
    entries.sort();
    entries
}

/// Doctor intentionally honors the `CARGO_HOME` config and compiler
/// override environment, so an ambient developer config (for example a
/// `rustc-wrapper` in `$CARGO_HOME/config.toml`) would leak into these
/// controls. Point every doctor child at a clean, empty cargo home and
/// drop override variables so the fixture project is the only input.
fn isolated_cargo_home() -> &'static Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOME.get_or_init(|| tempfile::tempdir().expect("clean cargo home"))
        .path()
}

const OVERRIDE_ENV: [&str; 6] = [
    "RUSTC",
    "CARGO_BUILD_RUSTC",
    "RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
];

fn doctor_command() -> assert_cmd::Command {
    let mut command = cargo_bin_cmd!("adze");
    command.env("CARGO_HOME", isolated_cargo_home());
    for key in OVERRIDE_ENV {
        command.env_remove(key);
    }
    // Let the generated project's own pin choose: Cargo passes on the
    // toolchain that runs these tests, and doctor rejects beta and nightly.
    command.env_remove("RUSTUP_TOOLCHAIN");
    command
}

fn doctor_json(dir: &Path) -> (Value, std::process::Output) {
    let output = doctor_command()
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
    // The real compiler and linker of this machine.
    #[cfg(any(target_os = "linux", windows))]
    assert!(
        check(&json, "toolchain")["message"]
            .as_str()
            .unwrap()
            .ends_with("rustc can link a program"),
        "{json}"
    );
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
fn test_doctor_blocked_project_row_names_which_selection_failed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let other = temp.path().join("notes.txt");
    fs::write(&other, "not a manifest").expect("other file");
    let empty = temp.path().join("empty");
    fs::create_dir(&empty).expect("empty dir");
    let large = temp.path().join("large");
    fs::create_dir(&large).expect("large dir");
    fs::write(large.join("Cargo.toml"), vec![b'#'; 1024 * 1024 + 1]).expect("large manifest");
    let non_file = temp.path().join("non-file");
    fs::create_dir_all(non_file.join("Cargo.toml")).unwrap();
    for (selected, expected) in [
        (temp.path().join("missing"), "Selected path does not exist"),
        (empty, "Selected directory does not contain a Cargo.toml"),
        (
            non_file,
            "Selected Cargo.toml is not a readable file of at most 1 MiB",
        ),
        (
            other,
            "Selected file is not named Cargo.toml; pass the manifest or its directory",
        ),
        (
            large,
            "Selected Cargo.toml is not a readable file of at most 1 MiB",
        ),
    ] {
        let (json, output) = doctor_json(&selected);
        assert_eq!(output.status.code(), Some(1), "{expected}: {json}");
        let row = check(&json, "project");
        assert_eq!(row["status"], "blocked");
        assert_eq!(row["message"], expected);
        // The report never echoes the selected location.
        assert!(!json.to_string().contains(temp.path().to_str().unwrap()));
        assert_eq!(check(&json, "toolchain")["status"], "not_run");
    }
}

#[test]
#[cfg(unix)]
fn test_doctor_uninspectable_manifest_is_not_reported_as_absent() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Cargo.toml");
    std::os::unix::fs::symlink("Cargo.toml", &path).unwrap();
    for selected in [temp.path(), path.as_path()] {
        let (json, output) = doctor_json(selected);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            check(&json, "project")["message"],
            "Selected Cargo.toml is not a readable file of at most 1 MiB"
        );
        assert_eq!(check(&json, "toolchain")["status"], "not_run");
        assert!(!json.to_string().contains(temp.path().to_str().unwrap()));
    }
    assert_eq!(fs::read_link(path).unwrap(), Path::new("Cargo.toml"));
}

#[test]
fn test_doctor_without_lockfile_is_incomplete_and_creates_nothing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("calc");
    write_project(&project, false);
    let (json, output) = doctor_json(&project);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json["summary"], "incomplete");
    let deps = check(&json, "dependencies");
    assert_eq!(deps["status"], "unknown");
    let message = deps["message"].as_str().unwrap();
    let action = deps["next_action"].as_str().unwrap();
    assert!(message.contains("Cargo.lock is missing"), "{message}");
    assert!(action.contains("cargo generate-lockfile"), "{action}");
    assert!(action.contains("original directory"), "{action}");
    let text = doctor_command()
        .current_dir(temp.path())
        .args(["doctor", "--path", "./calc"])
        .assert()
        .code(2);
    let stdout = String::from_utf8_lossy(&text.get_output().stdout);
    assert!(
        stdout.contains(message) && stdout.contains(action),
        "{stdout}"
    );
    assert!(!project.join("Cargo.lock").exists());
    assert!(!project.join("target").exists());

    // Only the explicit user step creates the lockfile.
    lock(&project);
    let before = snapshot(&project);
    // A relative target is only correct from the original directory.
    for (cwd, target) in [(temp.path(), "./calc"), (project.as_path(), ".")] {
        doctor_command()
            .current_dir(cwd)
            .args(["doctor", "--path", target])
            .assert()
            .success()
            .stdout(predicates::str::contains("package 'fixture'"));
    }
    assert_eq!(snapshot(&project), before);
}

#[test]
fn test_doctor_workspace_member_uses_workspace_root_lockfile() {
    let root = tempfile::tempdir().expect("workspace root");
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"member\"]\n",
    )
    .expect("workspace manifest");
    let member = root.path().join("member");
    fs::create_dir(&member).expect("member dir");
    write_project(&member, false);
    lock(&member);
    let (json, output) = doctor_json(&member);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(check(&json, "dependencies")["status"], "passed");
    assert!(!member.join("Cargo.lock").exists());

    // Cargo also accepts an explicit path relative to the workspace root.
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"./member\"]\n",
    )
    .unwrap();
    lock(&member);
    let before = snapshot(root.path());
    let (json, output) = doctor_json(&member);
    assert!(output.status.success(), "{json}");
    assert_eq!(check(&json, "dependencies")["status"], "passed");
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn test_doctor_selected_target_wins_over_caller_cwd_and_text_agrees() {
    let caller = tempfile::tempdir().expect("caller");
    let target = tempfile::tempdir().expect("target");
    write_project(target.path(), true);
    // The caller is also a Cargo project. Only the target should appear.
    fs::write(
        caller.path().join("Cargo.toml"),
        r#"[package]
name = "unrelated-caller"
version = "0.1.0"
"#,
    )
    .unwrap();
    let output = doctor_command()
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
    let project = check(&json, "project");
    assert_eq!(project["status"], "passed");
    let message = project["message"].as_str().unwrap();
    assert!(message.contains("package 'fixture'"), "{message}");
    assert!(text.contains(message), "{text}");
    assert!(!text.contains("unrelated-caller"));
    assert!(!text.contains(target.path().to_str().unwrap()));

    // Cargo.toml is untrusted. Do not reflect arbitrary strings, paths or
    // oversized names into reports, including their machine-readable form.
    let file = target.path().join("Cargo.toml");
    let original = fs::read_to_string(&file).unwrap();
    for name in [r"private\nnext", "private/secret", &"private".repeat(10)] {
        fs::write(&file, original.replace("fixture", name)).unwrap();
        let (json, output) = doctor_json(&file);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(check(&json, "project")["status"], "passed");
        assert!(!json.to_string().contains("private"), "{json}");
    }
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
        action.contains("TOML")
            && action.contains("rerun")
            && action.contains("original directory"),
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

#[test]
fn doctor_rejects_comment_only_malformed_stale_and_incompatible_locks() {
    let dir = tempfile::tempdir().unwrap();
    write_project(dir.path(), true);
    let lock = dir.path().join("Cargo.lock");
    let valid = fs::read_to_string(&lock).unwrap();
    #[cfg(unix)]
    {
        fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink("absent", &lock).unwrap();
        let (json, output) = doctor_json(dir.path());
        assert_eq!(output.status.code(), Some(2));
        let action = check(&json, "dependencies")["next_action"]
            .as_str()
            .unwrap();
        assert!(!action.contains("generate-lockfile"), "{action}");
        assert!(lock.is_symlink());
        fs::remove_file(&lock).unwrap();
    }
    // Cargo accepts one ASCII space between name and version. Extra
    // whitespace can make the lock unparsable or force an unlocked update.
    let versioned = valid.replace(r#" "adze","#, r#" "adze 0.10.0","#);
    assert_ne!(versioned, valid);
    fs::write(&lock, &versioned).unwrap();
    let before = snapshot(dir.path());
    let (json, output) = doctor_json(dir.path());
    assert_eq!(snapshot(dir.path()), before);
    assert!(output.status.success(), "{json}");
    assert_eq!(check(&json, "dependencies")["status"], "passed");
    for invalid in [
        "# lock\n".into(),
        "version = [".into(),
        valid.replace("version = 4", "version = 400"),
        valid.replace("0.1.0", "0.2.0"),
        valid.replace("0.10.0", "0.9.0"),
        valid.replace(" \"adze-tool\",", " \"other\","),
        valid.replace("name = \"adze\"", "name = \"other\""),
        valid.replace("0.10.0", "garbage"),
        valid.replace(r#" "adze","#, r#" " adze","#),
        valid.replace(r#" "adze","#, r#" "adze ","#),
        versioned.replace("adze 0.10.0", "adze  0.10.0"),
        versioned.replace("adze 0.10.0", "adze\t0.10.0"),
        valid.replace(r#"name = "adze""#, "name = \"adze\"\nreplace = []"),
        format!(
            "{valid}\n[[package]]\nname = \"other\"\nversion = \"0.1.0\"\nsource = \"sparse+garbage\"\nchecksum = \"{}\"\n",
            "a".repeat(64)
        ),
    ] {
        assert_ne!(invalid, valid);
        fs::write(&lock, &invalid).unwrap();
        let before = snapshot(dir.path());
        let (json, output) = doctor_json(dir.path());
        assert!(!output.status.success(), "accepted {invalid:?} {json}");
        assert_ne!(check(&json, "dependencies")["status"], "passed");
        assert!(
            !check(&json, "dependencies")["next_action"]
                .as_str()
                .unwrap()
                .contains("generate-lockfile")
        );
        assert_eq!(snapshot(dir.path()), before);
    }
    fs::write(&lock, &valid).unwrap();
    let manifest = dir.path().join("Cargo.toml");
    let real = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        real.replace("version = \"0.10\"", "version = \"=0.10.8\""),
    )
    .unwrap();
    let (json, output) = doctor_json(dir.path());
    assert!(!output.status.success(), "{json}");
    assert_ne!(check(&json, "dependencies")["status"], "passed");
}

#[test]
fn doctor_names_another_adze_version_instead_of_blaming_the_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    write_project(dir.path(), false);
    let edit = |path: &str, from: &str, to: &str| {
        let path = dir.path().join(path);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from));
        fs::write(&path, text.replace(from, to)).unwrap();
    };
    edit("Cargo.toml", ", version = \"0.10\"", "");
    for (tool, uses) in [
        ("0.10.0", "adze 0.9.0 and adze-tool 0.10.0"),
        ("0.9.0", "adze 0.9.0 and adze-tool 0.9.0"),
    ] {
        edit(
            "deps/adze/Cargo.toml",
            if tool == "0.9.0" { "0.9.0" } else { "0.10.0" },
            "0.9.0",
        );
        edit("deps/adze-tool/Cargo.toml", "0.10.0", tool);
        lock(dir.path());
        let before = snapshot(dir.path());
        let (json, output) = doctor_json(dir.path());
        assert_eq!(snapshot(dir.path()), before);
        assert_eq!(output.status.code(), Some(2), "{json}");
        let row = check(&json, "dependencies");
        assert_eq!(row["status"], "unknown");
        let text = row.to_string();
        assert!(
            text.contains(uses) && text.contains("0.10.0 projects"),
            "{row}"
        );
        assert!(!text.contains("Review the lockfile"), "{row}");
    }

    // A stale lockfile is still reported as such, whatever the version.
    let lockfile = dir.path().join("Cargo.lock");
    let stale = fs::read_to_string(&lockfile)
        .unwrap()
        .replace("0.1.0", "0.2.0");
    fs::write(&lockfile, stale).unwrap();
    let (json, output) = doctor_json(dir.path());
    assert_eq!(output.status.code(), Some(2), "{json}");
    assert!(
        check(&json, "dependencies")
            .to_string()
            .contains("Review the lockfile"),
        "{json}"
    );
}

// Compare against Cargo outside doctor. A lockfile with matching versions can
// remain intact when the next manifest edit invalidates a feature.
fn assert_invalid_feature(dir: &Path, action: &str) {
    let cargo = std::process::Command::new(env!("CARGO"))
        .current_dir(dir)
        .args(["metadata", "--offline", "--locked", "--format-version=1"])
        .output()
        .unwrap();
    let reason = String::from_utf8_lossy(&cargo.stderr);
    assert!(
        cargo.status.code() == Some(101) && reason.contains("feature"),
        "{reason}"
    );
    let before = snapshot(dir);
    let (json, output) = doctor_json(dir);
    assert_eq!(output.status.code(), Some(2), "{json}");
    assert_eq!(json["summary"], "incomplete");
    assert_eq!(check(&json, "dependencies")["status"], "passed");
    let features = check(&json, "features");
    assert_eq!(features["status"], "unknown");
    assert!(
        features["next_action"].as_str().unwrap().contains(action),
        "{json}"
    );
    assert_eq!(snapshot(dir), before);
}

#[test]
fn doctor_requires_the_declared_default_profile_and_runtime_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    write_project(dir.path(), true);
    let manifest = dir.path().join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    for invalid in [
        text.replace("pure-rust", "something-else"),
        text.replace("adze/pure-rust", "adze/fake"),
        text.replace("[\"adze/pure-rust\"]", "[]"),
        text.replace("[\"pure-rust\"]", "[]"),
        text.replace("[\"pure-rust\"]", "[\"pure-rust\", \"unknown\"]"),
        text.replace("pure-rust = [\"adze/pure-rust\"]", "pure-rust = 42"),
        text.replace(
            r#"path = "deps/adze""#,
            r#"path = "deps/adze", default-features = "no""#,
        ),
        text.replace(
            r#"path = "deps/adze-tool""#,
            r#"path = "deps/adze-tool", optional = "no""#,
        ),
        text.replace(
            r#"path = "deps/adze-tool""#,
            r#"path = "deps/adze-tool", features = ["absent"]"#,
        ),
        format!("{text}arbitrary = 42\n"),
        format!("{text}arbitrary = [\"missing-local-feature\"]\n"),
    ] {
        assert_ne!(invalid, text);
        fs::write(&manifest, &invalid).unwrap();
        let before = snapshot(dir.path());
        let (json, output) = doctor_json(dir.path());
        assert_eq!(snapshot(dir.path()), before);
        assert!(!output.status.success(), "{invalid} {json}");
        assert_ne!(check(&json, "features")["status"], "passed");
    }

    // The forwarded feature must exist when its declaration is local.
    fs::write(&manifest, &text).unwrap();
    let runtime = dir.path().join("deps/adze/Cargo.toml");
    let original = fs::read_to_string(&runtime).unwrap();
    for replacement in [
        "different = []",
        "pure-rust = [42]",
        r#"pure-rust = ["missing"]"#,
    ] {
        fs::write(&runtime, original.replace("pure-rust = []", replacement)).unwrap();
        let before = snapshot(dir.path());
        let (json, output) = doctor_json(dir.path());
        assert_eq!(output.status.code(), Some(2), "{json}");
        assert_eq!(check(&json, "features")["status"], "unknown");
        assert_eq!(snapshot(dir.path()), before);
    }
    fs::write(&runtime, &original).unwrap();
    // A supported optional dependency can combine explicit activation and
    // weak feature forwarding. Its prerelease is pinned by the requirement.
    let helper = dir.path().join("deps/helper");
    fs::create_dir_all(helper.join("src")).unwrap();
    fs::write(helper.join("src/lib.rs"), "").unwrap();
    fs::write(
        helper.join("Cargo.toml"),
        "[package]\nname = 'helper'\nversion = '1.0.0-rc.1'\nedition = '2024'\n[features]\nextra = []\n",
    )
    .unwrap();
    let supported = text.replace(
        "[dependencies]",
        "[dependencies]\nhelper = { path = 'deps/helper', optional = true, version = '=1.0.0-rc.1' }",
    );
    fs::write(
        &manifest,
        format!("{supported}alias = ['pure-rust', 'dep:helper', 'helper?/extra']\n"),
    )
    .unwrap();
    lock(dir.path());
    let (json, output) = doctor_json(dir.path());
    assert!(output.status.success(), "{json}");
    assert_eq!(check(&json, "features")["status"], "passed");

    // dep:helper anywhere in this manifest hides the implicit helper feature.
    // A separate explicit feature of that name may expose it again.
    for (invalid, action) in [
        ("alias = ['dep:helper']\nsecond = ['helper']", "dep:NAME"),
        ("helper = []", "[features]"),
        ("'bad name' = []", "[features]"),
        ("'\u{203f}connector' = []", "[features]"),
        ("'suffix\u{1f9ea}' = []", "[features]"),
        ("alias = ['adze/typo']", "adze in [dependencies]"),
        (
            "alias = ['adze-tool/typo']",
            "adze-tool in [build-dependencies]",
        ),
    ] {
        fs::write(&manifest, format!("{supported}{invalid}\n")).unwrap();
        assert_invalid_feature(dir.path(), action);
    }
    fs::write(
        &manifest,
        // Digits and _ can start a feature. A connector and combining mark
        // can continue one, as can Cargo's extra punctuation.
        format!(
            "{supported}helper = ['dep:helper']\n\
             alias = ['helper', 'helper?/extra']\n\
             '_ok' = []\n'1λa\u{0301}\u{203f}.+-' = []\n"
        ),
    )
    .unwrap();
    lock(dir.path());
    let (json, output) = doctor_json(dir.path());
    assert!(output.status.success(), "{json}");

    // Local declarations can contain chains and cycles. No feature expansion
    // is needed to catch a dangling name in a chain.
    fs::write(
        &runtime,
        original.replace(
            "pure-rust = []",
            "pure-rust = ['inner']\ninner = ['missing']",
        ),
    )
    .unwrap();
    assert_invalid_feature(dir.path(), "adze in [dependencies]");
    fs::write(
        &runtime,
        original.replace(
            "pure-rust = []",
            "pure-rust = ['inner']\ninner = ['pure-rust']",
        ),
    )
    .unwrap();
    lock(dir.path());
    let (json, output) = doctor_json(dir.path());
    assert!(output.status.success(), "{json}");

    // An optional dependency without dep: can itself declare the requested
    // local feature, even without a [features] table.
    fs::write(
        &runtime,
        original.replace(
            "[features]\npure-rust = []",
            "[dependencies]\npure-rust = { path = '../helper', package = 'helper', optional = true }",
        ),
    )
    .unwrap();
    lock(dir.path());
    let (json, output) = doctor_json(dir.path());
    assert!(output.status.success(), "{json}");
}

#[test]
fn doctor_does_not_borrow_an_unrelated_workspace_lock_or_a_shadow_member_lock() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("member");
    fs::create_dir(&dir).unwrap();
    write_project(&dir, true);
    let member_lock = dir.join("Cargo.lock");
    let valid = fs::read(&member_lock).unwrap();
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"member\"]\n",
    )
    .unwrap();
    let (json, output) = doctor_json(&dir);
    assert!(!output.status.success(), "{json}");
    assert_ne!(check(&json, "dependencies")["status"], "passed");
    assert!(
        check(&json, "dependencies")["message"]
            .as_str()
            .unwrap()
            .contains("missing at the workspace root"),
        "{json}"
    );
    let (workspace, output) = doctor_json(root.path());
    assert_eq!(output.status.code(), Some(2));
    assert!(
        check(&workspace, "dependencies")["next_action"]
            .as_str()
            .unwrap()
            .contains("member"),
        "{workspace}"
    );
    fs::write(root.path().join("Cargo.lock"), valid).unwrap();
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers = []\nexclude = [\"member\"]\n",
    )
    .unwrap();
    fs::remove_file(member_lock).unwrap();
    let (json, output) = doctor_json(&dir);
    assert!(!output.status.success(), "{json}");
    assert_ne!(check(&json, "dependencies")["status"], "passed");
    assert!(
        !check(&json, "dependencies")["next_action"]
            .as_str()
            .unwrap()
            .contains("generate-lockfile")
    );
}

#[cfg(any(target_os = "linux", windows))]
mod native {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    fn probe_dir() -> &'static Path {
        static BIN: OnceLock<tempfile::TempDir> = OnceLock::new();
        BIN.get_or_init(|| {
            let bin = tempfile::Builder::new()
                .prefix("doctor tools ")
                .tempdir()
                .unwrap();
            let name = |name: &str| {
                bin.path()
                    .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
            };
            let rustc = name("rustc");
            let source =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/doctor_probe.rs");
            let built = Command::new("rustc")
                .args([
                    "--edition=2024",
                    "-Dwarnings",
                    "--crate-name",
                    "doctor_probe",
                ])
                .arg(source)
                .arg("-o")
                .arg(&rustc)
                .output()
                .unwrap();
            assert!(
                built.status.success(),
                "{}",
                String::from_utf8_lossy(&built.stderr)
            );
            fs::copy(rustc, name("cargo")).unwrap();
            bin
        })
        .path()
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("project Ω");
        fs::create_dir(&target).unwrap();
        write_project(&target, true);
        fs::create_dir(root.path().join(".cargo")).unwrap();
        fs::write(root.path().join(".cargo/config.toml"), "# old").unwrap();
        fs::create_dir(target.join(".cargo")).unwrap();
        fs::write(
            target.join("build.rs"),
            r#"fn main() { panic!("doctor must never build"); }"#,
        )
        .unwrap();
        (root, target)
    }

    fn command(dir: &Path, scenario: &str, format: &str) -> Command {
        fs::write(
            dir.join(".cargo/config.toml"),
            format!("# {scenario}\n[net]\noffline = true\n"),
        )
        .unwrap();
        let caller = dir.parent().unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_adze"));
        cmd.env("CARGO_HOME", isolated_cargo_home());
        for key in OVERRIDE_ENV {
            cmd.env_remove(key);
        }
        cmd.current_dir(caller)
            .env("PATH", probe_dir())
            .env("ADZE_FIXTURE_LEASE", caller.join("lease"))
            .args(["doctor", "--path"])
            .arg(dir)
            .args(["--format", format])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn bounded(mut child: std::process::Child) -> std::process::Output {
        let deadline = Instant::now() + Duration::from_secs(20);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("doctor did not return within the failure bound");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        child.wait_with_output().unwrap()
    }

    fn verify_released(root: &Path) {
        let path = root.join("lease");
        assert_eq!(fs::read(&path).unwrap(), b"running");
        let file = fs::File::open(path).unwrap();
        file.try_lock()
            .expect("probe still owns the lock after doctor returned");
    }

    #[test]
    fn target_controls_both_version_probes_and_old_or_malformed_tools_never_pass() {
        let (_root, target) = fixture();
        for (scenario, expected) in [
            ("good", 0),
            ("old", 1),
            ("old-cargo", 1),
            ("unstable", 2),
            ("custom", 2),
            ("bad-month", 2),
            ("bad-day", 2),
            ("non-leap", 2),
            ("leap", 0),
            ("short-stable", 0),
            ("malformed", 2),
            ("garbage", 2),
            ("nonzero", 2),
            ("stdout", 2),
            ("stderr", 2),
        ] {
            let mut cmd = command(&target, scenario, "json");
            let before = snapshot(&target);
            let output = bounded(cmd.spawn().unwrap());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(expected), "{scenario}: {json}");
            assert_eq!(json["exit_code"], expected);
            let status = check(&json, "toolchain")["status"].as_str().unwrap();
            let expected_status = match expected {
                0 => "passed",
                1 => "blocked",
                _ => "unknown",
            };
            assert_eq!(status, expected_status, "{scenario}: {json}");
            assert!(!json.to_string().contains("sensitive-canary"));
            assert!(output.stderr.is_empty());
            let text = bounded(command(&target, scenario, "text").spawn().unwrap());
            assert_eq!(text.status.code(), Some(expected));
            let text = String::from_utf8(text.stdout).unwrap();
            assert!(text.contains(&format!("[{status}] toolchain:")), "{text}");
            assert!(!text.contains("sensitive-canary"));
            assert_eq!(snapshot(&target), before);
        }
    }

    const LINKS: &str = ". rustc can link a program";

    #[test]
    fn missing_or_broken_linker_blocks_setup_and_a_configured_one_is_not_run() {
        let (_root, target) = fixture();
        for (scenario, code, status, expected) in [
            ("no-linker", 1, "blocked", "rustc found no linker"),
            ("broken-linker", 1, "blocked", "could not link an empty"),
            (
                "unstartable-linker",
                1,
                "blocked",
                "could not link an empty",
            ),
            ("no-std", 2, "unknown", "the linker was not checked"),
        ] {
            drop(command(&target, scenario, "json"));
            let before = snapshot(&target);
            let output = bounded(command(&target, scenario, "json").spawn().unwrap());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(code), "{scenario}: {json}");
            let row = check(&json, "toolchain");
            assert_eq!(row["status"], status, "{json}");
            let message = row["message"].as_str().unwrap();
            // The versions stay visible: they are not the problem.
            assert!(message.contains("rustc 1.95.0 and cargo 1.95.0"), "{json}");
            assert!(message.contains(expected), "{scenario}: {json}");
            assert!(row["next_action"].is_string());
            assert!(!json.to_string().contains("sensitive-canary"), "{json}");
            assert!(output.stderr.is_empty());
            assert_eq!(snapshot(&target), before);
        }

        // Doctor never starts a linker that Cargo configuration names, and does
        // not decide which setting wins. If the default linker works, the row
        // passes with a note. If not, the configured one could still work.
        let host = match (std::env::consts::ARCH, cfg!(windows)) {
            (arch, true) => format!("{arch}-pc-windows-msvc"),
            (arch, false) => format!("{arch}-unknown-linux-gnu"),
        };
        let home = target.parent().unwrap().join("linker home");
        fs::create_dir(&home).unwrap();
        for (config, code) in [
            (format!("[target.{host}]\nlinker = 'custom'\n"), 2),
            ("[target.'cfg(all())']\nlinker = 'custom'\n".into(), 2),
            ("[build]\nrustflags = '-C linker=custom'\n".into(), 2),
            (
                format!("[target.{host}]\nrustflags = ['-C', 'link-arg=-fuse-ld=mold']\n"),
                2,
            ),
            // These leave the linker for this machine alone.
            (
                "[target.wasm32-unknown-unknown]\nlinker = 'x'\nrustflags = '-Clinker=x'\n".into(),
                1,
            ),
            ("[build]\nrustflags = ['-Dwarnings']\n".into(), 1),
        ] {
            fs::write(home.join("config.toml"), &config).unwrap();
            let mut cmd = command(&target, "no-linker", "json");
            cmd.env("CARGO_HOME", &home).env_remove("RUSTFLAGS");
            let output = bounded(cmd.spawn().unwrap());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(code), "{config}: {json}");
            const NOTE: &str = "was not checked";
            let message = check(&json, "toolchain")["message"].as_str().unwrap();
            assert_eq!(message.ends_with(NOTE), code == 2, "{config}: {json}");
            let mut cmd = command(&target, "good", "json");
            cmd.env("CARGO_HOME", &home).env_remove("RUSTFLAGS");
            let output = bounded(cmd.spawn().unwrap());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(0), "{config}: {json}");
            let message = check(&json, "toolchain")["message"].as_str().unwrap();
            assert_eq!(message.ends_with(NOTE), code == 2, "{config}: {json}");
        }
        let mut cmd = command(&target, "no-linker", "json");
        cmd.env("RUSTFLAGS", "-Clinker=custom");
        assert_eq!(bounded(cmd.spawn().unwrap()).status.code(), Some(2));
        let mut cmd = command(&target, "no-linker", "json");
        cmd.env(
            "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS",
            "-Clinker=x",
        );
        assert_eq!(bounded(cmd.spawn().unwrap()).status.code(), Some(1));

        // The real compiler with nothing but itself on PATH.
        #[cfg(target_os = "linux")]
        {
            let tools = tempfile::tempdir().unwrap();
            for tool in ["rustc", "cargo"] {
                let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
                    .map(|dir| dir.join(tool))
                    .find(|path| path.is_file())
                    .unwrap();
                std::os::unix::fs::symlink(real, tools.path().join(tool)).unwrap();
            }
            let output = doctor_command()
                .env("PATH", tools.path())
                .args(["doctor", "--format", "json", "--path"])
                .arg(&target)
                .output()
                .unwrap();
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(1), "{json}");
            let message = check(&json, "toolchain")["message"].as_str().unwrap();
            assert!(message.contains("rustc found no linker"), "{json}");

            // A relative PATH entry belongs to the caller's directory. The
            // project must not get its own `cc` started through it.
            use std::os::unix::fs::PermissionsExt;
            let planted = target.join("bin/cc");
            fs::create_dir(target.join("bin")).unwrap();
            fs::write(&planted, "#!/bin/sh\n/bin/touch \"$0.ran\"\n").unwrap();
            fs::set_permissions(&planted, fs::Permissions::from_mode(0o755)).unwrap();
            for relative in ["bin", "."] {
                fs::copy(&planted, target.join("cc")).unwrap();
                let path = std::env::join_paths([Path::new(relative), tools.path()]).unwrap();
                let output = doctor_command()
                    .current_dir(target.parent().unwrap())
                    .env("PATH", path)
                    .args(["doctor", "--path"])
                    .arg(&target)
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(1), "{relative}");
                assert!(!target.join("bin/cc.ran").exists());
                assert!(!target.join("cc.ran").exists());
            }
        }
    }

    #[test]
    fn inherited_toolchain_override_is_never_reported_as_the_project_selection() {
        let (_root, target) = fixture();
        let project = "rustc 1.95.0 and cargo 1.95.0";
        for (inherited, code, status, expected) in [
            (
                None,
                0,
                "passed",
                format!("{project} on PATH in the selected project meet the minimum 1.95.0{LINKS}"),
            ),
            (
                Some("newer"),
                0,
                "passed",
                format!(
                    "{project} selected by the project meet the minimum 1.95.0. This environment's RUSTUP_TOOLCHAIN override selects rustc 1.96.0 and cargo 1.96.0, which also meet it{LINKS}"
                ),
            ),
            (
                Some("old"),
                1,
                "blocked",
                format!(
                    "{project} selected by the project meet the minimum 1.95.0. With RUSTUP_TOOLCHAIN set, rustc 1.42.0 is older than the required 1.95.0"
                ),
            ),
            (
                Some("broken"),
                2,
                "unknown",
                format!(
                    "{project} selected by the project meet the minimum 1.95.0. With RUSTUP_TOOLCHAIN set, rustc --version exited with code 13"
                ),
            ),
            // An empty value does not select a toolchain.
            (
                Some(""),
                0,
                "passed",
                format!("{project} on PATH in the selected project meet the minimum 1.95.0{LINKS}"),
            ),
        ] {
            // Building a command writes the scenario marker into the fixture.
            drop(command(&target, "override", "json"));
            let before = snapshot(&target);
            let run = |format: &str| {
                let mut cmd = command(&target, "override", format);
                match inherited {
                    Some(value) => cmd.env("RUSTUP_TOOLCHAIN", value),
                    None => cmd.env_remove("RUSTUP_TOOLCHAIN"),
                };
                bounded(cmd.spawn().unwrap())
            };
            let output = run("json");
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(code), "{inherited:?}: {json}");
            let row = check(&json, "toolchain");
            assert_eq!(row["status"], status, "{inherited:?}: {json}");
            assert_eq!(row["message"], expected.as_str(), "{inherited:?}");
            assert_eq!(
                row["next_action"].is_null(),
                code == 0,
                "{inherited:?}: {json}"
            );
            let text = run("text");
            assert_eq!(text.status.code(), Some(code));
            let text = String::from_utf8(text.stdout).unwrap();
            assert!(
                text.contains(&format!("[{status}] toolchain: {expected}")),
                "{text}"
            );
            assert_eq!(snapshot(&target), before);
        }
    }

    #[test]
    fn project_blocker_and_inherited_selection_are_both_reported() {
        let (_root, target) = fixture();
        let manifest = target.join("Cargo.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(
            &manifest,
            text.replace("[package]", "[package]\nrust-version = \"1.96\""),
        )
        .unwrap();
        for (inherited, detail) in [
            ("newer", "rustc 1.96.0 and cargo 1.96.0"),
            ("old", "rustc 1.42.0 is older than the required 1.96.0"),
            ("broken", "rustc --version exited with code 13"),
        ] {
            drop(command(&target, "override", "json"));
            let before = snapshot(&target);
            let run = |format| {
                let mut cmd = command(&target, "override", format);
                cmd.env("RUSTUP_TOOLCHAIN", inherited);
                bounded(cmd.spawn().unwrap())
            };
            let output = run("json");
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(1), "{json}");
            let row = check(&json, "toolchain");
            assert_eq!(row["status"], "blocked");
            let message = row["message"].as_str().unwrap();
            for fact in [
                "rustc 1.95.0 is older than the required 1.96.0",
                "RUSTUP_TOOLCHAIN",
                detail,
            ] {
                assert!(message.contains(fact), "{message}");
            }
            assert!(!message.contains("different toolchain"));
            assert!(!json.to_string().contains(target.to_str().unwrap()));
            let text = run("text");
            assert_eq!(text.status.code(), Some(1));
            assert!(String::from_utf8(text.stdout).unwrap().contains(message));
            assert_eq!(snapshot(&target), before);
        }
    }

    #[test]
    fn target_build_override_and_project_minimum_cannot_be_ignored() {
        let (_root, target) = fixture();
        // Cargo reads its home config as well as the selected path's ancestors.
        // A successful PATH probe cannot vouch for that compiler override.
        let relative = target.join("local-home");
        fs::create_dir(&relative).unwrap();
        fs::write(relative.join("config.toml"), "[build]\nrustc = 'missing'\n").unwrap();
        let mut cmd = command(&target, "good", "json");
        cmd.env("CARGO_HOME", "local-home");
        let before = snapshot(&target);
        let output = bounded(cmd.spawn().unwrap());
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(2), "{json}");
        assert_eq!(check(&json, "toolchain")["status"], "unknown");
        assert_eq!(snapshot(&target), before);
        let home = target.parent().unwrap().join("cargo home");
        fs::create_dir(&home).unwrap();
        fs::write(home.join("config.toml"), "[build]\nrustc = 'missing'\n").unwrap();
        let mut cmd = command(&target, "good", "json");
        cmd.env("CARGO_HOME", &home);
        let before = snapshot(&home);
        let output = bounded(cmd.spawn().unwrap());
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(2), "{json}");
        assert_eq!(check(&json, "toolchain")["status"], "unknown");
        assert_eq!(snapshot(&home), before);
        for config in [
            "[build]\nrustc = 'missing'\n",
            "[build]\nrustc = [",
            "include = ['compiler.toml']\n",
            "[env]\nRUSTC_WRAPPER = 'unavailable'\n",
            "[env]\nRUSTUP_TOOLCHAIN = 'different'\n",
        ] {
            let mut cmd = command(&target, "good", "json");
            fs::write(
                target.join(".cargo/config.toml"),
                format!("# good\n{config}"),
            )
            .unwrap();
            let before = snapshot(&target);
            let output = bounded(cmd.spawn().unwrap());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(2), "{json}");
            assert_eq!(check(&json, "toolchain")["status"], "unknown");
            assert_eq!(snapshot(&target), before);
        }
        let manifest = target.join("Cargo.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(
            &manifest,
            text.replace("[package]", "[package]\nrust-version = \"1.98\""),
        )
        .unwrap();
        let output = bounded(command(&target, "good", "json").spawn().unwrap());
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(1), "{json}");
        assert_eq!(check(&json, "toolchain")["status"], "blocked");
    }

    #[test]
    fn missing_executable_cannot_pass() {
        let (root, target) = fixture();
        let mut cmd = command(&target, "good", "json");
        cmd.env("PATH", root.path().join("no-tools"));
        let output = bounded(cmd.spawn().unwrap());
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(1), "{json}");
        assert_eq!(check(&json, "toolchain")["status"], "blocked");
    }

    #[test]
    fn present_but_unexecutable_tool_fails_closed() {
        let (root, target) = fixture();
        let tools = root.path().join("broken");
        fs::create_dir(&tools).unwrap();
        fs::write(
            tools.join(format!("rustc{}", std::env::consts::EXE_SUFFIX)),
            b"invalid executable",
        )
        .unwrap();
        let mut cmd = command(&target, "good", "json");
        cmd.env("PATH", tools);
        let output = bounded(cmd.spawn().unwrap());
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!output.status.success(), "{json}");
        assert_ne!(check(&json, "toolchain")["status"], "passed");
    }

    #[test]
    fn version_probe_bounds_both_a_live_child_and_descendant_held_pipes() {
        for scenario in [
            #[cfg(target_os = "linux")]
            "silent",
            "held",
            "timeout",
        ] {
            let (root, target) = fixture();
            let mut cmd = command(&target, scenario, "json");
            let before = snapshot(&target);
            let output = bounded(cmd.spawn().unwrap());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(2), "{json}");
            let row = check(&json, "toolchain");
            assert_eq!(row["status"], "unknown", "{json}");
            assert!(output.stderr.is_empty());
            #[cfg(target_os = "linux")]
            {
                // A child holding pipes may outlast the drain budget on a busy
                // host. Without inherited pipes the cleanup check must suffice.
                assert!(
                    matches!(
                        (scenario, row["message"].as_str().unwrap()),
                        ("timeout", "rustc --version exceeded its execution deadline")
                            | (
                                "held",
                                "rustc --version exceeded its post-exit pipe deadline"
                            )
                            | (
                                "held" | "silent",
                                "rustc --version left child processes for cleanup"
                            )
                    ),
                    "{scenario}: {json}"
                );
            }
            #[cfg(windows)]
            assert!(
                row["message"].as_str().unwrap().contains("deadline"),
                "{json}"
            );
            verify_released(root.path());
            assert_eq!(snapshot(&target), before);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancelled_doctor_stops_the_probe_before_relaying_the_signal() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        let (root, target) = fixture();

        // With automatic child reaping the CLI can't wait for the helper.
        // Refuse before launching the same probe that runs below.
        let mut refused = command(&target, "timeout", "json");
        let before = snapshot(&target);
        // SAFETY: change only the forked child's signal disposition using
        // an async-signal-safe call before exec.
        unsafe {
            refused.pre_exec(|| {
                if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let output = bounded(refused.spawn().unwrap());
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stderr.is_empty());
        assert!(!root.path().join("lease").try_exists().unwrap());
        assert_eq!(snapshot(&target), before);
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        let row = check(&json, "toolchain");
        assert_eq!(row["status"], "error", "{json}");
        let action = row["next_action"].as_str().unwrap();
        for requirement in ["SIGCHLD", "/proc", "pidfd"] {
            assert!(action.contains(requirement), "{json}");
        }

        let child = command(&target, "timeout", "json").spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !fs::read(root.path().join("lease")).is_ok_and(|v| v == b"running") {
            assert!(Instant::now() < deadline, "probe did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        // SAFETY: signal only the CLI child owned by this test.
        assert_eq!(unsafe { libc::kill(child.id() as _, libc::SIGTERM) }, 0);
        let output = bounded(child);
        assert_eq!(output.status.signal(), Some(libc::SIGTERM));
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("sensitive-canary"));
        verify_released(root.path());
    }

    #[cfg(windows)]
    const NEW_PROCESS_GROUP: u32 = 0x200; // CREATE_NEW_PROCESS_GROUP.

    /// Deliver Ctrl-Break to exactly one group. A nonzero group id keeps the
    /// event away from the harness console group and every sibling test, so a
    /// cancelled doctor can never take the harness down with it.
    #[cfg(windows)]
    fn group_break(group: u32) -> Result<(), std::io::Error> {
        use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
        // SAFETY: the caller passes only a child group it created with
        // CREATE_NEW_PROCESS_GROUP. All processes in that group share the
        // harness console, which is what makes delivery possible at all.
        if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, group) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// Fixture-level soundness proof for the doctor cancellation test below.
    /// The same probe binary, in its own process group, must observe the
    /// group event (marker file) yet keep holding the lease: only then is
    /// "the doctor stopped the probe" non-vacuous, and only then is a missing
    /// delivery (wrong group, no console) loud instead of a vacuous pass.
    #[cfg(windows)]
    fn probe_holding(lease: &Path) -> bool {
        // Windows file locks are mandatory: the content is unreadable while
        // the probe holds it, so a lock conflict is the liveness signal.
        fs::File::open(lease).is_ok_and(|file| file.try_lock().is_err())
    }

    #[cfg(windows)]
    #[test]
    fn windows_group_break_reaches_a_live_probe_that_swallows_it() {
        use std::os::windows::process::CommandExt;
        let lease_dir = tempfile::tempdir().unwrap();
        let lease = lease_dir.path().join("lease");
        let marker = lease.with_extension("swallowed");
        let probe = probe_dir().join(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        let mut cmd = Command::new(&probe);
        cmd.arg("--hold")
            .env("ADZE_FIXTURE_LEASE", &lease)
            .creation_flags(NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !probe_holding(&lease) {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("probe did not start");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Err(error) = group_break(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!(
                "SKIP: console control events are unavailable ({error}); headless CI has no console"
            );
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if fs::read(&marker).is_ok_and(|v| v == b"swallowed") {
                break;
            }
            if child.try_wait().unwrap().is_some() {
                panic!("probe died from the group event instead of swallowing it");
            }
            assert!(
                Instant::now() < deadline,
                "group event never reached a live probe (no console? wrong group?)"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // Survival is indefinite (the hold lasts 45 s), so a still-locked
        // lease well after the event proves the handler swallowed it.
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            let file = fs::File::open(&lease).unwrap();
            assert!(
                file.try_lock().is_err(),
                "probe died from the group event instead of swallowing it"
            );
        }
        let _ = child.kill();
        let _ = child.wait();
        verify_released(lease_dir.path());
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_doctor_stops_the_probe_before_relaying_the_signal() {
        use std::os::windows::process::CommandExt;
        let (root, target) = fixture();
        let mut cmd = command(&target, "timeout", "json");
        // Inherit the harness console (no DETACHED_PROCESS/CREATE_NO_WINDOW)
        // in a fresh group so the break reaches the doctor and its probe but
        // never the harness group.
        cmd.creation_flags(NEW_PROCESS_GROUP);
        let mut child = cmd.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !probe_holding(&root.path().join("lease")) {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("probe did not start");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Err(error) = group_break(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!(
                "SKIP: console control events are unavailable ({error}); headless CI has no console"
            );
            return;
        }
        let output = bounded(child);
        // The fixture-level test above proves the probe ignores the group
        // event, so this exit code means the doctor stopped the probe through
        // job cleanup (Cancellation::exit_code, STATUS_CONTROL_C_EXIT).
        assert_eq!(
            output.status.code(),
            Some(crate::runner_windows::Cancellation::Break.exit_code()),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(!diagnostic.contains("sensitive-canary"));
        assert_eq!(diagnostic.trim(), "Ctrl-Break");
        verify_released(root.path());
    }
}
