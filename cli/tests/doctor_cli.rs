//! Real-binary controls for `adze doctor` (#1131): the installed CLI must
//! run read-only setup probes, agree between human and JSON views, and use
//! the documented exit codes (0 usable, 1 blocked, 2 incomplete/error).

use assert_cmd::cargo::cargo_bin_cmd;
use std::fs;
use std::path::Path;

fn write_healthy_project(root: &Path) {
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"doctor-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nadze = { path = \"../adze-runtime-fixture\" }\n\n\
         [features]\ndefault = [\"pure-rust\"]\npure-rust = [\"adze/pure-rust\"]\n\n[workspace]\n",
    )
    .expect("manifest");
    fs::create_dir_all(root.join("../adze-runtime-fixture")).expect("path dep dir");
    fs::write(
        root.join("../adze-runtime-fixture/Cargo.toml"),
        "[package]\nname = \"adze\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("path dep manifest");
    fs::write(root.join("src/lib.rs"), "").expect("lib");
    fs::write(root.join("src/grammar.rs"), "// fixture grammar\n").expect("grammar");
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries = Vec::new();
    for entry in walk(root) {
        let relative = entry
            .strip_prefix(root)
            .expect("under root")
            .to_string_lossy()
            .into_owned();
        entries.push((relative, fs::read(&entry).expect("readable file")));
    }
    entries.sort();
    entries
}

fn walk(root: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("readable dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

#[test]
fn test_doctor_healthy_project_exits_zero_and_preserves_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("proj");
    fs::create_dir_all(&project).expect("project dir");
    write_healthy_project(&project);
    let before = snapshot(temp.path());

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd.arg("doctor").arg(&project).assert().success();
    let output = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(output.contains("checks_passed"), "human output: {output}");
    for id in ["project", "toolchain", "dependencies", "features"] {
        assert!(
            output.contains(&format!("[passed] {id}:")),
            "missing passed {id} in: {output}"
        );
    }
    assert_eq!(snapshot(temp.path()), before, "doctor must be read-only");
}

#[test]
fn test_doctor_json_agrees_with_human_view_and_exit_code() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("proj");
    fs::create_dir_all(&project).expect("project dir");
    write_healthy_project(&project);

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd
        .arg("doctor")
        .arg(&project)
        .arg("--json")
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let json: serde_json::Value = serde_json::from_slice(&stdout).expect("doctor JSON");
    assert_eq!(json["schema"], "adze.doctor.v1");
    assert_eq!(json["summary"], "checks_passed");
    assert_eq!(json["exit_code"], 0);
    let checks = json["checks"].as_array().expect("checks");
    assert_eq!(checks.len(), 4);
    assert!(checks.iter().all(|check| check["status"] == "passed"));
}

#[test]
fn test_doctor_missing_manifest_is_blocked_with_action_and_exit_one() {
    let temp = tempfile::tempdir().expect("tempdir");
    let empty = temp.path().join("empty");
    fs::create_dir_all(&empty).expect("empty dir");

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd.arg("doctor").arg(&empty).assert().code(1);
    let output = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(output.contains("[blocked] project:"), "output: {output}");
    assert!(
        output.contains("Next:"),
        "blocked needs an action: {output}"
    );
    // Checks that could not run stay visible instead of turning green.
    assert!(output.contains("dependencies:"), "output: {output}");
    assert!(!output.contains("[passed] dependencies:"));
}

#[test]
fn test_doctor_missing_path_dep_is_blocked_not_passed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("proj");
    fs::create_dir_all(&project).expect("project dir");
    write_healthy_project(&project);
    fs::remove_dir_all(temp.path().join("adze-runtime-fixture")).expect("remove path dep");

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd.arg("doctor").arg(&project).assert().code(1);
    let output = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(
        output.contains("[blocked] dependencies:"),
        "output: {output}"
    );
}

#[test]
fn test_doctor_comment_only_adze_mentions_do_not_pass() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("proj");
    fs::create_dir_all(project.join("src")).expect("project dir");
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"comment-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         # adze = { path = \"../missing-adze\" }\n# pure-rust = [\"adze/pure-rust\"]\n\n\
         [dependencies]\nserde = \"1\"\n\n[workspace]\n",
    )
    .expect("manifest");
    fs::write(project.join("src/lib.rs"), "").expect("lib");

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd.arg("doctor").arg(&project).assert().code(1);
    let output = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(
        output.contains("[blocked] dependencies:"),
        "comment must not count as a dependency: {output}"
    );
    assert!(
        !output.contains("[passed] features:"),
        "comment must not count as a feature mapping: {output}"
    );
}

#[test]
fn test_doctor_non_dependency_path_entry_does_not_block_dependencies() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("proj");
    fs::create_dir_all(&project).expect("project dir");
    write_healthy_project(&project);
    fs::write(
        project.join("Cargo.toml"),
        format!(
            "{}\n[[bin]]\nname = \"comment-fixture\"\npath = \"src/not-yet-written.rs\"\n",
            fs::read_to_string(project.join("Cargo.toml")).expect("manifest")
        ),
    )
    .expect("manifest with bin path");

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd.arg("doctor").arg(&project).assert().success();
    let output = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(
        output.contains("[passed] dependencies:"),
        "[[bin]] path is not a path dependency: {output}"
    );
}

#[test]
fn test_doctor_failing_version_probe_is_not_passed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("proj");
    fs::create_dir_all(&project).expect("project dir");
    write_healthy_project(&project);
    let shim = temp.path().join("shim");
    fs::create_dir_all(&shim).expect("shim dir");
    #[cfg(windows)]
    {
        // A `.bat` shim is not a CreateProcess executable, so compile a real
        // `.exe` shim whose behaviour depends on its file name.
        let source = shim.join("shim.rs");
        fs::write(
            &source,
            "fn main() {\n\
             let arg0 = std::env::args().next().unwrap_or_default();\n\
             if arg0.contains(\"cargo\") { println!(\"cargo 1.95.0\"); } else {\n\
             println!(\"bogus-rustc 0.0\"); std::process::exit(1); }\n}\n",
        )
        .expect("shim source");
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
        let status = std::process::Command::new(rustc)
            .arg(&source)
            .arg("-o")
            .arg(shim.join("rustc.exe"))
            .status()
            .expect("compile shim");
        assert!(status.success(), "shim must compile");
        fs::copy(shim.join("rustc.exe"), shim.join("cargo.exe")).expect("cargo shim");
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        for (name, body) in [
            ("rustc", "#!/bin/sh\necho bogus-rustc 0.0\nexit 1\n"),
            ("cargo", "#!/bin/sh\necho cargo 1.95.0\nexit 0\n"),
        ] {
            let file = shim.join(name);
            fs::write(&file, body).expect("shim");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("shim mode");
        }
    }
    let path = std::env::join_paths(
        std::iter::once(shim).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .expect("PATH");

    let mut cmd = cargo_bin_cmd!("adze");
    let assert = cmd
        .env("PATH", path)
        .arg("doctor")
        .arg(&project)
        .assert()
        .code(2);
    let output = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(
        !output.contains("[passed] toolchain:"),
        "a --version probe that exits non-zero must not pass: {output}"
    );
}

#[test]
fn test_doctor_help_lists_command() {
    let mut cmd = cargo_bin_cmd!("adze");
    cmd.arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("doctor"));
}
