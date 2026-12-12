//! Release readiness checks must use complete, explicit package selections.
use std::{fs, process::Command};

#[test]
fn test_publish_stance_reads_member_manifest_instead_of_inherited_metadata() {
    let root = tempfile::Builder::new()
        .prefix("adze λ ")
        .tempdir()
        .unwrap();
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers = ['member']\nresolver='2'\n[workspace.package]\npublish=false\n",
    )
    .unwrap();
    let member = root.path().join("member");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(member.join("src/lib.rs"), "").unwrap();
    for (key, explicit) in [
        ("publish = false", true),
        ("publish = true", true),
        ("publish = ['crates.io']", true),
        ("publish.workspace = true", false),
        ("publish = { workspace = true }", false),
        (
            "# publish = true\n[package.metadata]\npublish = true",
            false,
        ),
    ] {
        fs::write(
            member.join("Cargo.toml"),
            format!("[package]\nname='member'\nversion='0.1.0'\nedition='2024'\n{key}\n"),
        )
        .unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(root.path())
            .arg("check-publish-stance")
            .output()
            .unwrap();
        assert_eq!(result.status.success(), explicit, "{key}: {result:?}");
        if explicit {
            assert!(String::from_utf8_lossy(&result.stdout).contains("1 workspace package"));
        } else {
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("member/Cargo.toml"),
                "{key}: {result:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn test_fixed_surface_never_syncs_empty_duplicate_or_partial_graphs() {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    let root = tempfile::tempdir().unwrap();
    let cargo = root.path().join("cargo");
    let target = root.path().join("release-crates.txt");
    fs::write(
        &cargo,
        "#!/bin/bash\nprintf '%s' \"$GRAPH\"\nexit \"$EXIT_CODE\"\n",
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("scripts");
    let path = std::env::join_paths(
        std::iter::once(root.path().to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    for (graph, exit_code, valid) in [
        ("a\r\nb\r\n", "0", true),
        ("", "0", false),
        ("a\nb\na\n", "0", false),
        ("a\n\nb\n", "0", false),
        ("a b\n", "0", false),
        ("a\n", "23", false),
        ("a\nb\n", "23", false),
    ] {
        fs::write(&target, "sentinel").unwrap();
        let result = Command::new(scripts.join("release-surface.sh"))
            .args(["--mode", "fixed", "--sync"])
            .env("RELEASE_CRATE_FILE", &target)
            .env("PATH", &path)
            .env("GRAPH", graph)
            .env("EXIT_CODE", exit_code)
            .output()
            .unwrap();
        assert_eq!(
            result.status.success(),
            valid,
            "{graph:?} exit {exit_code}: {result:?}"
        );
        let saved = fs::read_to_string(&target).unwrap();
        if valid {
            assert_eq!(result.stdout, b"a\nb\n");
            assert!(saved.ends_with("\na\nb\n"));
        } else {
            assert!(result.stdout.is_empty(), "{result:?}");
            assert_eq!(saved, "sentinel");
        }
    }
}
