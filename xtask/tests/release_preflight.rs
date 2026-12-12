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
        ("publish = ['crates-io']", true),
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

#[test]
fn test_package_checks_use_the_selected_member_and_its_resolved_metadata() {
    let root = tempfile::Builder::new()
        .prefix("adze λ ")
        .tempdir()
        .unwrap();
    let member = root.path().join("member");
    fs::create_dir_all(member.join("src")).unwrap();
    for file in ["src/lib.rs", "README.md", "LICENSE"] {
        fs::write(member.join(file), "").unwrap();
    }
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers=['member']\nresolver='2'\n[workspace.package]\nlicense='MIT'\n",
    )
    .unwrap();
    fs::create_dir(root.path().join("policy")).unwrap();
    let graph = root.path().join("policy/release-graph.toml");
    let set_graph = |surface: &str| {
        fs::write(&graph, format!(
            "schema_version='1.0'\npolicy='release-graph'\nsource_ledger='policy/package-boundary.toml'\nselection='ledger-published'\ndependency_kinds=['normal', 'build']\nordered_crates=[{surface}]\n"
        )).unwrap();
    };
    set_graph("'member'");
    let manifest = |fields: &str| {
        fs::write(
            member.join("Cargo.toml"),
            format!(
                "[package]\nname='member'\nversion='0.1.0'\nedition='2024'\nlicense.workspace=true\nrepository='https://example.com/repo'\nreadme='README.md'\n{fields}\n"
            ),
        )
        .unwrap();
    };
    let valid = "description='Works'\npublish=['crates-io']";
    manifest(valid);
    assert!(
        Command::new("cargo")
            .args(["generate-lockfile", "--offline"])
            .current_dir(root.path())
            .status()
            .unwrap()
            .success()
    );
    let check = |args: &[&str], succeeds: bool, expected: &str| {
        let result = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(root.path())
            .env("CARGO_NET_OFFLINE", "true")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.success(), succeeds, "{args:?}: {result:?}");
        let out = if succeeds {
            &result.stdout
        } else {
            &result.stderr
        };
        assert!(
            String::from_utf8_lossy(out).contains(expected),
            "{args:?}: {result:?}"
        );
        if !succeeds {
            assert!(result.stdout.is_empty(), "{args:?}: {result:?}");
        }
    };

    let single = ["check-publishable", "member"];
    let describe = ["print-release-graph", "--describe"];
    check(&single, true, "member");
    check(&describe, true, "member v0.1.0 (no workspace deps)");
    check(&["check-publishable", "unknown"], false, "unknown");
    manifest("description='Missing publish'\n[package.metadata]\npublish=true");
    check(&single, false, "explicit package.publish");
    manifest("publish=true\n[package.metadata]\ndescription='misplaced'");
    check(&single, false, "description");
    check(&describe, false, "description");
    // The Cargo registry key differs from its web domain. Metadata preserves
    // either string, but Cargo rejects the dotted name at publish time.
    manifest("description='Dotted name'\npublish=['crates.io']");
    check(&describe, false, "crates.io");
    manifest("description='Private'\npublish=['private']");
    check(&single, false, "crates.io");
    manifest(valid);

    // A manifest can be valid while the selected package contains changes
    // outside the candidate commit. Let Cargo enforce its VCS file checks.
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(root.path())
            .status()
            .unwrap()
            .success()
    );
    check(&single, false, "--allow-dirty");
    check(&describe, true, "member v0.1.0 (no workspace deps)");

    set_graph("'absent', 'member'");
    let mismatch = r#"committed release graph: ["absent", "member"], Cargo: ["member"]"#;
    check(&describe, false, mismatch);
    check(&["check-publishable"], false, mismatch);
}

#[test]
fn test_preflight_collects_metadata_errors_before_emitting_a_plan() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("Cargo.toml"),
        "[workspace]\nmembers=['alpha','omega']\nresolver='2'\n",
    )
    .unwrap();
    for name in ["alpha", "omega"] {
        let member = root.path().join(name);
        fs::create_dir_all(member.join("src")).unwrap();
        fs::write(member.join("src/lib.rs"), "").unwrap();
        fs::write(
            member.join("Cargo.toml"),
            format!("[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\npublish=true\n"),
        )
        .unwrap();
    }
    fs::create_dir(root.path().join("policy")).unwrap();
    fs::write(root.path().join("policy/release-graph.toml"),
       "schema_version='1.0'\npolicy='release-graph'\nsource_ledger='policy/package-boundary.toml'\nselection='ledger-published'\ndependency_kinds=['normal', 'build']\nordered_crates=['alpha', 'omega']\n").unwrap();
    assert!(
        Command::new("cargo")
            .args(["generate-lockfile", "--offline"])
            .current_dir(root.path())
            .status()
            .unwrap()
            .success()
    );
    let result = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(root.path())
        .env("CARGO_NET_OFFLINE", "true")
        .args(["print-release-graph", "--describe"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    let message = String::from_utf8_lossy(&result.stderr);
    for name in ["alpha", "omega"] {
        for key in ["description", "license", "repository", "readme"] {
            assert!(
                message.contains(&format!("{name}: missing {key}")),
                "{message}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn test_order_report_includes_all_divergent_consumers() {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    let root = tempfile::tempdir().unwrap();
    let cargo = root.path().join("cargo");
    fs::write(
        &cargo,
        r#"#!/bin/bash
case "$*" in
  *--from-workspace) printf 'second\nfirst\n' ;;
  *--describe) printf 'second v1\nfirst v1\n' ;;
  *) printf 'first\nsecond\n' ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(root.path().to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("scripts/check-release-consumers.sh");
    let result = Command::new(script).env("PATH", path).output().unwrap();
    assert!(!result.status.success());
    let message = String::from_utf8_lossy(&result.stderr);
    for label in [
        "release-surface.sh auto",
        "publish-order.sh",
        "release-crates.txt",
    ] {
        assert!(message.contains(label), "{message}");
    }
}
