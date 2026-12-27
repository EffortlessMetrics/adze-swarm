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

/// A throwaway release repository with the real scripts and stub graph readers.
/// `cargo`, `curl` and the networked `git` commands are inert stubs. They log
/// what they were asked and answer from the files in `control`.
#[cfg(unix)]
struct ReleaseFixture {
    root: tempfile::TempDir,
    control: tempfile::TempDir,
}

#[cfg(unix)]
impl ReleaseFixture {
    fn new(origin: &str) -> Self {
        let fixture = Self {
            root: tempfile::tempdir().unwrap(),
            control: tempfile::tempdir().unwrap(),
        };
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("scripts");
        fs::create_dir_all(fixture.path("scripts")).unwrap();
        fs::create_dir_all(fixture.path("bin")).unwrap();
        for name in ["release.sh", "dry-run-publish.sh", "update-versions.sh"] {
            fs::copy(source.join(name), fixture.path("scripts").join(name)).unwrap();
        }
        for name in ["release-surface.sh", "release-graph-crates.sh"] {
            fixture.script(&format!("scripts/{name}"), "printf 'leaf\\ntop\\n'");
        }
        fixture.script("scripts/validate-release-surface.sh", "exit 0");
        // Serve the archive that crates.io would, and keep git off the network.
        fixture.script(
            "bin/curl",
            r#"url="${!#}"; name="${url##*/}"
if [[ "$url" == https://index.crates.io/* ]]; then
  while [[ "$1" != -o ]]; do shift; done
  code="$(cat "$CONTROL/index-status" 2>/dev/null || echo 404)"
  if [[ "$name" == "$(cat "$CONTROL/published" 2>/dev/null)" ]]; then
    yanked="$(cat "$CONTROL/yanked" 2>/dev/null || echo false)"
    printf '{"name":"%s","vers":"%s","yanked":%s}\n' \
      "$name" 1.2.2 false "$name" 1.2.3 "$yanked" > "$2"
    code=200
  elif [[ -f "$CONTROL/index-body" ]]; then
    cp "$CONTROL/index-body" "$2"
  fi
  printf '%s' "$code"
  exit
fi
name="${name%.crate}"
dir="$(mktemp -d)"; mkdir "$dir/$name"
printf '{"git":{"sha1":"%s"}}' "$(cat "$CONTROL/archive-commit")" > "$dir/$name/.cargo_vcs_info.json"
tar -czf - -C "$dir" "$name"; rm -rf "$dir""#,
        );
        fixture.script(
            "bin/git",
            r#"case "$*" in
  "ls-remote "*refs/heads/main) printf '%s\trefs/heads/main\n' "$(cat "$CONTROL/main")"; exit ;;
  "ls-remote "*) exit "$(cat "$CONTROL/tag-status" 2>/dev/null || echo 2)" ;;
  "status "*) [[ ! -f "$CONTROL/status-fails" ]] || exit 128 ;;
  "push "*) echo "git|$*" >> "$CONTROL/log"; exit ;;
esac
PATH="${PATH#*:}" exec git "$@""#,
        );
        fixture.script(
            "bin/cargo",
            r#"printf '%s|%s\n' "$PWD" "$*" >> "$CONTROL/log"
if [[ "$1" == metadata ]]; then
  printf '{"packages":[{"name":"leaf","version":"1.2.3"},{"name":"top","version":"1.2.3"}]}'
fi"#,
        );
        fs::write(
            fixture.path("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.95.0\"\n",
        )
        .unwrap();
        fixture.git(&["init", "-q"]);
        fixture.git(&["remote", "add", "origin", origin]);
        fixture.git(&["config", "user.name", "t"]);
        fixture.git(&["config", "user.email", "t@example.com"]);
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-q", "-m", "release"]);
        fixture.set("main", &fixture.head());
        fixture
    }

    fn set(&self, name: &str, value: &str) {
        fs::write(self.control.path().join(name), value).unwrap();
    }

    fn head(&self) -> String {
        let output = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(self.root.path())
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// Run the release helper, expecting it to stop before any upload or push.
    fn refuses(&self, args: &[&str], expected: &str) {
        let (success, text, log) = self.run("release.sh", args);
        assert!(!success, "{args:?}: {text}");
        assert!(text.contains(expected), "{args:?}: {text}");
        assert!(!log.contains("|publish"), "{args:?}: {log}");
        assert!(!log.contains("git|push"), "{args:?}: {log}");
    }

    fn path(&self, relative: &str) -> std::path::PathBuf {
        self.root.path().join(relative)
    }

    fn script(&self, relative: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(self.path(relative), format!("#!/bin/bash\n{body}\n")).unwrap();
        fs::set_permissions(self.path(relative), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(self.root.path())
            .status();
        assert!(status.unwrap().success(), "git {args:?}");
    }

    fn run(&self, script: &str, args: &[&str]) -> (bool, String, String) {
        self.run_in(script, args, &std::env::temp_dir())
    }

    fn run_in(
        &self,
        script: &str,
        args: &[&str],
        temporary: &std::path::Path,
    ) -> (bool, String, String) {
        let path = std::env::join_paths(
            std::iter::once(self.path("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        self.set("log", "");
        let output = Command::new(self.path("scripts").join(script))
            .args(args)
            .current_dir(self.root.path())
            .env("PATH", path)
            .env("CONTROL", self.control.path())
            .env("TMPDIR", temporary)
            .env("SLEEP_SECS", "0")
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (
            output.status.success(),
            text,
            fs::read_to_string(self.control.path().join("log")).unwrap(),
        )
    }
}

#[cfg(unix)]
const PUBLIC: &str = "https://github.com/EffortlessMetrics/adze.git";

#[cfg(unix)]
#[test]
fn test_release_never_goes_live_on_unrecognized_arguments() {
    let public = ReleaseFixture::new(PUBLIC);
    // Every live precondition holds, so only argument handling can stop these.
    for args in [
        &[][..],
        &[""],
        &["1.2.3", "--dryrun"],
        &["-n", "1.2.3"],
        &["1.2.3", "1.2.3"],
    ] {
        public.refuses(args, "Usage:");
    }
    for args in [
        &["--dry-run", "1.2.3"][..],
        &["1.2.3", "--dry-run"],
        &["v1.2.3", "--dry-run"],
    ] {
        let (success, text, log) = public.run("release.sh", args);
        assert!(success, "{args:?}: {text}");
        assert!(text.contains("DRY RUN: cargo publish"), "{args:?}: {text}");
        assert!(!log.contains("|publish"), "{args:?}: {log}");
        assert!(!log.contains("git|push"), "{args:?}: {log}");
    }
}

#[cfg(unix)]
#[test]
fn test_release_rejects_wrong_version_repository_and_source() {
    let public = ReleaseFixture::new(PUBLIC);
    public.refuses(&["9.9.9"], "leaf is at version '1.2.3', not 9.9.9");
    public.refuses(&["--dry-run", "9.9.9"], "not 9.9.9");

    for origin in [
        "https://github.com/EffortlessMetrics/adze-swarm.git",
        "https://mirror.example/EffortlessMetrics/adze.git",
    ] {
        ReleaseFixture::new(origin).refuses(&["1.2.3"], "publish from EffortlessMetrics/adze");
    }

    public.set("main", "0123456789");
    public.refuses(&["1.2.3"], "public main is 0123456789");
    public.set("main", &public.head());

    fs::write(public.path("untracked"), "").unwrap();
    public.refuses(&["1.2.3"], "uncommitted changes");
    fs::remove_file(public.path("untracked")).unwrap();

    // The fetch URL still names public adze here.
    let mirror = "https://mirror.example/EffortlessMetrics/adze.git";
    public.git(&["remote", "set-url", "--push", "origin", mirror]);
    public.refuses(&["1.2.3"], mirror);
}

#[cfg(unix)]
#[test]
fn test_release_stops_when_a_remote_gives_no_definite_answer() {
    let public = ReleaseFixture::new(PUBLIC);
    for (name, value, expected) in [
        ("tag-status", "128", "could not read tags"),
        ("tag-status", "0", "already exists on origin"),
        ("index-status", "503", "could not look up leaf"),
    ] {
        public.set(name, value);
        public.refuses(&["1.2.3"], expected);
        fs::remove_file(public.control.path().join(name)).unwrap();
    }
    public.set("status-fails", "");
    public.refuses(&["1.2.3"], "could not read the state of the checkout");
    fs::remove_file(public.control.path().join("status-fails")).unwrap();

    // A successful response must still hold rows for the requested crate.
    public.set("index-status", "200");
    for body in [
        "",
        "{}",
        "[]",
        "<html>",
        r#"{"name":"other","vers":"1.2.2","yanked":false}"#,
        r#"{"name":"leaf","yanked":false}"#,
        r#"{"name":"leaf","vers":"1.2.2"}"#,
    ] {
        public.set("index-body", body);
        public.refuses(&["1.2.3"], "could not look up leaf");
    }
    for name in ["index-status", "index-body"] {
        fs::remove_file(public.control.path().join(name)).unwrap();
    }

    let (success, text, log) = public.run("release.sh", &["1.2.3"]);
    assert!(success, "{text}");
    assert_eq!(log.matches("|publish").count(), 2, "{log}");
    assert!(log.ends_with("git|push origin refs/tags/v1.2.3\n"), "{log}");
}

#[cfg(unix)]
#[test]
fn test_release_resumes_only_from_the_published_commit() {
    let public = ReleaseFixture::new(PUBLIC);
    public.set("published", "leaf");
    public.set("archive-commit", "0123456789");
    public.refuses(&["1.2.3"], "came from 0123456789");

    // Public main may have moved on since the first attempt.
    public.set("main", "0123456789");
    public.set("archive-commit", &public.head());
    public.set("yanked", "true");
    public.refuses(&["1.2.3"], "leaf 1.2.3 was yanked");
    public.set("yanked", "false");
    let (success, text, log) = public.run("release.sh", &["1.2.3"]);
    assert!(success, "{text}");
    assert!(text.contains("Skipping leaf 1.2.3"), "{text}");
    let published: Vec<_> = log.lines().filter(|l| l.contains("|publish")).collect();
    assert_eq!(published.len(), 1, "{log}");
    assert!(
        published[0].ends_with("|publish --locked --registry crates-io -p top"),
        "{log}"
    );
}

#[cfg(unix)]
#[test]
fn test_dry_run_builds_the_whole_graph_outside_the_checkout() {
    let fixture = ReleaseFixture::new("https://github.com/EffortlessMetrics/adze-swarm.git");
    let (success, text, log) = fixture.run("dry-run-publish.sh", &[]);
    assert!(success, "{text}");
    let (directory, command) = log.trim().split_once('|').unwrap();
    assert!(!std::path::Path::new(directory).starts_with(fixture.root.path()));
    assert!(command.starts_with("package --locked --registry crates-io"));
    assert!(command.ends_with("-p leaf -p top"), "{command}");

    for option in ["--no-verify", "--list", "--help"] {
        let (success, text, log) = fixture.run("dry-run-publish.sh", &[option]);
        assert!(!success, "{option}: {text}");
        assert!(log.is_empty(), "{option}: {log}");
    }

    // A temporary directory in the checkout would inherit its Cargo config.
    let inside = fixture.path("tmp");
    fs::create_dir(&inside).unwrap();
    let (success, text, log) = fixture.run_in("dry-run-publish.sh", &[], &inside);
    assert!(!success, "{text}");
    assert!(text.contains("outside the checkout"), "{text}");
    assert!(log.is_empty(), "{log}");
}

#[cfg(unix)]
#[test]
fn test_update_versions_changes_only_release_crates_and_their_dependents() {
    let fixture = ReleaseFixture::new("https://github.com/EffortlessMetrics/adze-swarm.git");
    let write = |name: &str, text: &str| {
        fs::create_dir_all(fixture.path(name)).unwrap();
        fs::write(fixture.path(name).join("Cargo.toml"), text).unwrap();
    };
    write(
        "leaf",
        "[package]\nname = \"leaf\"\nversion = \"1.2.3\"\r\nedition = \"2024\"\r\n",
    );
    write(
        "top",
        "[package]\nname = \"top\"\nversion = \"1.2.3\"\n\n[dependencies]\n\
         leaf = { version = \"1.2.3\", path = \"../leaf\" }\nother = { version = \"1.2.3\" }\n\n\
         [dev-dependencies]\nleaf = { path = \"../leaf\" }\n",
    );
    write(
        "tool",
        "[package]\nname = \"tool\"\nversion = \"1.2.3\"\n\n[dependencies]\n\
         top = { version = \"1.2.3\", path = \"../top\" }\n",
    );
    fixture.git(&["add", "."]);

    let snapshot = || {
        ["leaf", "top", "tool"].map(|name| fs::read(fixture.path(name).join("Cargo.toml")).unwrap())
    };
    let before = snapshot();
    for invalid in [
        "1.3.0-rc..1",
        "01.3.0",
        "1.3.0-01",
        "1.3",
        "18446744073709551616.0.0",
        "0.18446744073709551616.0",
        "0.0.18446744073709551616",
    ] {
        let (success, text, _) = fixture.run("update-versions.sh", &[invalid]);
        assert!(!success, "{invalid}: {text}");
        assert_eq!(snapshot(), before, "{invalid}");
    }
    let (success, text, _) = fixture.run("update-versions.sh", &["1.3.0"]);
    assert!(success, "{text}");
    let read = |name: &str| fs::read_to_string(fixture.path(name).join("Cargo.toml")).unwrap();
    assert_eq!(
        read("leaf"),
        "[package]\nname = \"leaf\"\nversion = \"1.3.0\"\r\nedition = \"2024\"\r\n"
    );
    let top = read("top");
    assert!(top.contains("name = \"top\"\nversion = \"1.3.0\""), "{top}");
    assert!(
        top.contains("leaf = { version = \"1.3.0\", path = \"../leaf\" }"),
        "{top}"
    );
    assert!(top.contains("other = { version = \"1.2.3\" }"), "{top}");
    assert!(top.contains("leaf = { path = \"../leaf\" }"), "{top}");
    let tool = read("tool");
    assert!(
        tool.contains("name = \"tool\"\nversion = \"1.2.3\""),
        "{tool}"
    );
    assert!(tool.contains("top = { version = \"1.3.0\""), "{tool}");
}
