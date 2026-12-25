//! Real Git histories for both planners. The fallback runs on the Linux workflow host.
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

// In a Git hook the caller's GIT_DIR or GIT_INDEX_FILE could otherwise
// direct the fixture's commits at the caller's own checkout.
fn isolate(command: &mut Command, root: &Path) {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("unused-config"));
}

fn git(root: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    isolate(&mut command, root);
    let output = command
        .args([
            "-c",
            "user.name=Planner",
            "-c",
            "user.email=planner@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn fixture() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
    fs::create_dir(root.join("policy")).unwrap();
    for policy in ["ci-lane-whitelist.toml", "ci-risk-packs.toml"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../policy")
                .join(policy),
            root.join("policy").join(policy),
        )
        .unwrap();
    }
    git(root, &["init", "-q"]);
    git(root, &["config", "diff.renames", "true"]);
    git(root, &["commit", "--allow-empty", "-m", "seed"]);
    dir
}

fn each_planner(dir: &TempDir, check: impl Fn(&mut Command)) {
    let mut rust = Command::new(env!("CARGO_BIN_EXE_xtask"));
    rust.arg("ci-plan");
    for mut command in [
        rust,
        #[cfg(target_os = "linux")]
        {
            let mut fallback = Command::new("python3");
            fallback.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/pr-plan.py"));
            fallback
        },
    ] {
        isolate(&mut command, dir.path());
        for name in [
            "BASE_SHA",
            "HEAD_SHA",
            "PR_LABELS_JSON",
            "GITHUB_STEP_SUMMARY",
        ] {
            command.env_remove(name);
        }
        check(&mut command);
    }
}

fn success(dir: &TempDir, command: &mut Command) -> Value {
    let out = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let result = command.arg("--json-out").arg(out.path()).output().unwrap();
    assert!(result.status.success(), "{command:?}: {result:?}");
    serde_json::from_slice(&fs::read(out.path()).unwrap()).unwrap()
}

fn fails_without_plan(dir: &TempDir, args: &[&str], expected: &str) {
    each_planner(dir, |command| {
        let result = command
            .args(args)
            .env("GITHUB_STEP_SUMMARY", "summary")
            .output()
            .unwrap();
        assert!(!result.status.success(), "{command:?}: {result:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{command:?}: {result:?}"
        );
        assert!(!dir.path().join("target/ci/ci-plan.json").exists());
        assert!(!dir.path().join("summary").exists());
    });
}

#[test]
fn invalid_revisions_do_not_produce_empty_plans() {
    let dir = fixture();
    fails_without_plan(&dir, &[], "origin/main");
    for revision in ["missing", "", "HEAD:"] {
        fails_without_plan(&dir, &["--base", revision], "base");
        fails_without_plan(&dir, &["--base", "HEAD", "--head", revision], "head");
    }
}

#[test]
fn valid_but_unrelated_commits_cannot_produce_a_plan() {
    let dir = fixture();
    let other = git(
        dir.path(),
        &["commit-tree", "HEAD^{tree}", "-m", "unrelated"],
    );
    fails_without_plan(&dir, &["--base", &other], "git merge-base");
}

#[test]
fn verified_equal_revisions_can_produce_empty_plans() {
    let dir = fixture();
    let head = git(dir.path(), &["rev-parse", "HEAD"]);
    each_planner(&dir, |command| {
        let plan = success(&dir, command.args(["--base", "HEAD"]));
        assert_eq!(plan["base"], head);
        assert_eq!(plan["head"], head);
        assert_eq!(plan["changed"]["files"], serde_json::json!([]));
        assert_eq!(plan["changed"]["areas"], serde_json::json!([]));
    });
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_filenames_fail_instead_of_corrupting_json_paths() {
    use std::os::unix::ffi::OsStrExt;

    let dir = fixture();
    let root = dir.path();
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(
        root.join(std::ffi::OsStr::from_bytes(b"docs/\xff")),
        "invalid",
    )
    .unwrap();
    git(root, &["add", "docs"]);
    git(root, &["commit", "-m", "non UTF-8"]);
    fails_without_plan(&dir, &["--base", "HEAD^"], "non-UTF-8");
}

#[test]
fn selected_head_determines_the_merge_base_and_both_sides_of_a_rename_count() {
    let dir = fixture();
    let root = dir.path();
    let before = "runtime/src/old.rs";
    let after = "docs/新 名.md";
    fs::create_dir_all(root.join("runtime/src")).unwrap();
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join(before), "content").unwrap();
    git(root, &["add", before]);
    git(root, &["commit", "-m", "base"]);
    let base = git(root, &["rev-parse", "HEAD"]);
    git(root, &["update-ref", "refs/remotes/origin/main", &base]);
    git(root, &["mv", before, after]);
    git(root, &["commit", "-m", "rename"]);
    let wanted = git(root, &["rev-parse", "HEAD"]);
    // The checkout predates both commits. Using it for merge-base loses the deletion.
    git(root, &["checkout", "--detach", "HEAD~2"]);
    each_planner(&dir, |command| {
        let plan = success(&dir, command.args(["--head", &wanted]));
        assert_eq!(plan["base"], base);
        assert_eq!(plan["head"], wanted);
        assert_eq!(plan["changed"]["files"], serde_json::json!([after, before]));
        assert_eq!(
            plan["changed"]["areas"],
            serde_json::json!(["core_runtime", "docs"])
        );
    });
}

#[cfg(unix)]
#[test]
fn filenames_are_not_quoted_trimmed_or_split_on_newlines() {
    let dir = fixture();
    let root = dir.path();
    let paths = [" leading ", "docs/日\r\n\ttrailing ", "trailing "];
    fs::create_dir(root.join("docs")).unwrap();
    for path in paths {
        fs::write(root.join(path), "contents").unwrap();
    }
    git(root, &["add", "-f", "--", paths[0], paths[1], paths[2]]);
    git(root, &["commit", "-m", "odd paths"]);
    each_planner(&dir, |command| {
        let plan = success(&dir, command.args(["--base", "HEAD^"]));
        assert_eq!(plan["changed"]["files"], serde_json::json!(paths));
    });
}

#[test]
fn documentation_paths_require_exact_names_and_extensions() {
    let dir = fixture();
    let root = dir.path();
    for (path, area) in [
        ("README", "docs"),
        ("CHANGELOG.md", "docs"),
        ("docs/guide.txt", "docs"),
        ("book/guide.html", "docs"),
        ("README.rst", "docs"),
        (".adze/goals/adze-0.10-core-product-completion.toml", "docs"),
        ("README_old.rs", "other"),
        ("CHANGELOG-lint.sh", "other"),
        ("docs/helper.py", "other"),
        ("book/build.rs", "other"),
        (".adze/goals/check.rb", "other"),
        #[cfg(unix)]
        ("README.md\n", "other"),
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "content").unwrap();
        git(root, &["add", "--", path]);
        git(root, &["commit", "-m", path]);
        each_planner(&dir, |command| {
            let plan = success(&dir, command.args(["--base", "HEAD^"]));
            assert_eq!(
                plan["changed"]["areas"],
                serde_json::json!([area]),
                "{path}"
            );
        });
    }
}

#[test]
fn performance_guides_also_contribute_the_performance_area() {
    let dir = fixture();
    let root = dir.path();
    fs::create_dir_all(root.join("docs/status")).unwrap();
    fs::write(root.join("docs/status/PERFORMANCE.md"), "benchmarks").unwrap();
    git(root, &["add", "docs"]);
    git(root, &["commit", "-m", "performance guide"]);
    each_planner(&dir, |command| {
        let plan = success(&dir, command.args(["--base", "HEAD^"]));
        assert_eq!(
            plan["changed"]["areas"],
            serde_json::json!(["docs", "performance"])
        );
    });
}

#[test]
fn unclassified_changes_cannot_disappear_in_a_docs_diff() {
    let dir = fixture();
    let root = dir.path();
    let source = "samples/config-dsl/src/lib.rs";
    fs::create_dir_all(root.join("samples/config-dsl/src")).unwrap();
    fs::write(root.join(source), "sample").unwrap();
    fs::write(root.join("README.md"), "docs").unwrap();
    for args in [
        &["add", "README.md", source][..],
        &["mv", source, "guide.md"],
        &["mv", "guide.md", source],
        &["rm", "README.md", source],
    ] {
        git(root, args);
        git(root, &["commit", "-m", args[0]]);
        each_planner(&dir, |command| {
            let plan = success(&dir, command.args(["--base", "HEAD^"]));
            assert_eq!(
                plan["changed"]["areas"],
                serde_json::json!(["docs", "other"]),
                "{args:?}"
            );
        });
    }
}

#[test]
fn changed_submodule_pins_survive_local_diff_preferences() {
    let dir = fixture();
    let root = dir.path();
    let path = "xtask/fixtures/tree-sitter-c";
    for change in ["add fixture", "update fixture"] {
        let pin = git(root, &["rev-parse", "HEAD"]);
        let entry = format!("160000,{pin},{path}");
        git(root, &["update-index", "--add", "--cacheinfo", &entry]);
        git(root, &["commit", "-m", change]);
    }
    git(root, &["config", "diff.ignoreSubmodules", "all"]);
    each_planner(&dir, |command| {
        let plan = success(&dir, command.args(["--base", "HEAD^"]));
        assert_eq!(plan["changed"]["files"], serde_json::json!([path]));
    });
}

#[test]
fn missing_tree_is_a_diff_error() {
    let dir = fixture();
    let root = dir.path();
    git(root, &["add", "Cargo.toml"]);
    git(root, &["commit", "-m", "head"]);
    let tree = git(root, &["rev-parse", "HEAD^{tree}"]);
    let object = root.join(".git/objects").join(&tree[..2]).join(&tree[2..]);
    fs::rename(object, root.join("unavailable-tree")).unwrap();
    fails_without_plan(&dir, &["--base", "HEAD^"], "git diff");
}
