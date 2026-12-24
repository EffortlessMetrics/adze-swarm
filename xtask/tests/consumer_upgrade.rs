//! Replay a documented 0.9.0 source consumer against committed HEAD (#1139).
//! Only the dependency checkout changes. No starter generation or publication.
//! See docs/how-to/upgrade-a-parser.md for setup, scope and rollback.

use anyhow::{Context, Result, ensure};
use std::fs;
use std::path::{Component, Path, PathBuf};
use xtask::executed_proof::{ProofError, ProofSpec, proof_process, run_executed_proof};
use xtask::proof;

// The same documented checkout as the #874 source journey. The consumer
// includes build.rs, the manifest (including test features), grammar and app.
const PRIOR: &str = "174f9dfb646cafb8a3df901e0629089c12cc32a5";
const DEMO: &str = "samples/downstream-demo";
const EXTRACT: &str = "runtime/tests/extract_open_contract.rs";
const CUSTOM: &str = "samples/downstream-demo/tests/extract_open_contract.rs";
const APP: &str =
    "input: 1 + 2 * 3\ntyped AST: Add(Number(1), (), Mul(Number(2), (), Number(3)))\n";
const LIB: &str = "cargo test -p downstream-demo --features pure-rust --lib";
const MANUAL: &str =
    "cargo test -p downstream-demo --features pure-rust --test extract_open_contract";

fn checked(root: &Path, program: &str, args: &[&str]) -> Result<String> {
    let result = proof_process(program)
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("could not run {program} {args:?}"))?;
    ensure!(
        result.status.success(),
        "{program} {args:?} exited {}\n{}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?.replace("\r\n", "\n"))
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    Ok(checked(root, "git", args)?.trim_end().to_owned())
}

fn require_git_root(root: &Path) -> Result<()> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    ensure!(
        same_file::is_same_file(root, &top)?,
        "expected Git root {}, found {top}",
        root.display()
    );
    Ok(())
}

fn prepare(repo: &Path, root: &Path, out: &Path, commit: &str, version: &str) -> Result<String> {
    // Fetch only from the local checkout. A shallow CI checkout can have
    // both objects without a branch pointing at the historical commit.
    git(root, &["init", "--quiet"])?;
    // Confirm the disposable worktree before fetch, checkout or restore.
    require_git_root(root)?;
    git(
        root,
        &[
            "fetch",
            "--depth=1",
            "--no-tags",
            repo.to_str().context("repository path")?,
            commit,
            PRIOR,
        ],
    )?;
    git(root, &["checkout", "--detach", commit])?;
    git(
        root,
        &[
            "restore",
            "--source",
            PRIOR,
            "--staged",
            "--worktree",
            "--",
            DEMO,
        ],
    )?;
    // Test the historical hand-written implementation as an actual downstream
    // integration test, alongside the macro-generated implementation.
    fs::create_dir(root.join(DEMO).join("tests"))?;
    let original = checked(repo, "git", &["show", &format!("{PRIOR}:{EXTRACT}")])?;
    fs::write(root.join(CUSTOM), original)?;
    // A downstream build must not borrow the repo's -Awarnings or local patch.
    fs::remove_file(root.join(".cargo/config.toml"))?;
    git(root, &["add", "--", CUSTOM, ".cargo/config.toml"])?;
    let tree = git(root, &["write-tree"])?;
    ensure!(
        git(root, &["rev-parse", &format!("{tree}:{CUSTOM}")])?
            == git(repo, &["rev-parse", &format!("{PRIOR}:{EXTRACT}")])?,
        "hand-written Extract implementation changed"
    );
    for package in ["runtime", "tool"] {
        let manifest = fs::read_to_string(root.join(package).join("Cargo.toml"))?;
        let manifest: toml::Value = toml::from_str(&manifest)?;
        ensure!(
            manifest["package"]["version"].as_str() == Some(version),
            "expected {package} {version}"
        );
    }
    let consumer = git(root, &["rev-parse", &format!("{tree}:{DEMO}")])?;
    let lock = git(root, &["rev-parse", &format!("{tree}:Cargo.lock")])?;
    fs::create_dir(out)?;
    let identity = format!(
        "source={commit}\nversion={version}\nfixture={tree}\nconsumer={consumer}\nlock={lock}\n"
    );
    println!("{identity}");
    fs::write(out.join("source.txt"), identity)?;
    Ok(consumer)
}

fn suite(root: &Path, output: &Path, command: &str, expected: usize) -> Result<Vec<String>> {
    let receipt = proof::read_receipt(&proof::run_command(root, command, output, None)?)?;
    let counts = &receipt.counts;
    println!("{command}: {counts:?} ({})", receipt.toolchain);
    ensure!(
        counts.selected == expected
            && counts.executed == expected
            && counts.passed == expected
            && counts.ignored == 0
            && counts.failed == 0
            && receipt.child_exit_code == Some(0),
        "expected exactly {expected} passing tests"
    );
    Ok(receipt.selected_test_ids)
}

#[derive(serde::Deserialize)]
struct CargoDirectories {
    workspace_root: PathBuf,
    target_directory: PathBuf,
    build_directory: PathBuf,
}

impl CargoDirectories {
    // Both versions build a cdylib alongside the rlib. Sharing either
    // directory can replace libadze.rlib even while Cargo reports "Fresh".
    fn require_private(&self, copy: &Path) -> Result<()> {
        ensure!(
            self.workspace_root.canonicalize()? == copy.canonicalize()?,
            "Cargo selected a different workspace for the upgrade"
        );
        for (kind, path) in [
            ("target", &self.target_directory),
            ("build", &self.build_directory),
        ] {
            // Require a new subtree of this disposable checkout. A lexical
            // prefix alone also admits ../ and pre-existing directory links.
            let private = path.strip_prefix(&self.workspace_root).is_ok_and(|relative| {
                let mut parts = relative.components();
                let Some(Component::Normal(top)) = parts.next() else {
                    return false;
                };
                parts.all(|part| matches!(part, Component::Normal(_)))
                    && matches!(copy.join(top).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            });
            ensure!(
                private,
                "Cargo {kind} directory {} is not private to this upgrade copy. Set CARGO_TARGET_DIR=target and CARGO_BUILD_BUILD_DIR=target for the comparison.",
                path.display()
            );
        }
        Ok(())
    }
}

// Exercise these controls inside the single opt-in comparison. Its native
// jobs require one executed test with no ignored or filtered-out rows.
fn check_directory_controls() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("copy");
    fs::create_dir(&root)?;
    // A valid repository above the copy is still the wrong repository.
    git(temp.path(), &["init", "--quiet"])?;
    require_git_root(temp.path())?;
    ensure!(
        require_git_root(&root).is_err(),
        "accepted a parent checkout"
    );
    let local = root.join("target");
    let mut paths = CargoDirectories {
        workspace_root: root.clone(),
        target_directory: local.clone(),
        build_directory: local.clone(),
    };
    paths.require_private(&root)?;
    paths.build_directory = root.join("private/build");
    paths.require_private(&root)?;
    for shared in [
        temp.path().join("other"),
        root.join("new/../../other"),
        root.join("."),
    ] {
        paths.target_directory = shared.clone();
        paths.build_directory = local.clone();
        assert!(paths.require_private(&root).is_err());
        paths.target_directory = local.clone();
        paths.build_directory = shared;
        assert!(paths.require_private(&root).is_err());
    }
    paths.build_directory = local.join("build");
    paths.require_private(&root)?;
    fs::create_dir(&local)?;
    assert!(paths.require_private(&root).is_err());
    Ok(())
}

fn exercise(root: &Path, out: &Path) -> Result<Vec<Vec<String>>> {
    let metadata = checked(
        root,
        "cargo",
        &["metadata", "--locked", "--no-deps", "--format-version", "1"],
    )?;
    serde_json::from_str::<CargoDirectories>(&metadata)?.require_private(root)?;
    let args = [
        "run",
        "--locked",
        "-p",
        "downstream-demo",
        "--no-default-features",
        "--features",
        "pure-rust",
    ];
    let stdout = checked(root, "cargo", &args)?;
    fs::write(out.join("app.txt"), &stdout)?;
    ensure!(stdout == APP, "unexpected application output: {stdout:?}");
    println!("cargo {} -> {stdout}", args.join(" "));
    let ids = vec![
        suite(root, &out.join("library"), LIB, 25)?,
        suite(root, &out.join("manual"), MANUAL, 3)?,
    ];
    // The shared proof runner doesn't forward --locked. Check the lock and
    // every other tracked input against the prepared index after execution.
    git(root, &["diff", "--exit-code"])?;
    Ok(ids)
}

fn incompatible_default(root: &Path, out: &Path) -> Result<()> {
    let file = root.join("runtime/src/lib.rs");
    let source = fs::read_to_string(&file)?;
    let original = r#"const GRAMMAR_NAME: &'static str = "unknown";"#;
    ensure!(
        source.matches(original).count() == 1,
        "update the negative control"
    );
    fs::write(
        file,
        source.replace(
            original,
            r#"const GRAMMAR_NAME: &'static str = "incompatible";"#,
        ),
    )?;
    let spec = ProofSpec {
        root: root.into(),
        command: MANUAL.into(),
        raw_output_path: out.join("incompatible.log"),
        include_ignored: false,
    };
    let result = run_executed_proof(&spec);
    ensure!(
        matches!(
            result,
            Err(ProofError::ChildFailed {
                code: Some(101),
                ..
            })
        ),
        "expected a libtest failure, got {result:?}"
    );
    let raw = fs::read_to_string(spec.raw_output_path)?;
    ensure!(
        raw.contains("test test_extract_added_items_default_for_downstream_impl ... FAILED")
            && raw.contains("incompatible")
            && raw.contains("unknown")
            && raw.contains("2 passed; 1 failed; 0 ignored"),
        "wrong failure in the negative control: {raw}"
    );
    println!("Observed the expected incompatible Extract default (2 passed, 1 failed).");
    Ok(())
}

#[test]
#[ignore = "opt-in source upgrade builds two historical dependency graphs and a negative control"]
fn preserved_consumer_upgrade() -> Result<()> {
    let repo = proof::workspace_root()?;
    require_git_root(&repo)?;
    git(&repo, &["cat-file", "-e", &format!("{PRIOR}^{{commit}}")])
        .context("missing 0.9.0 checkout, see docs/how-to/upgrade-a-parser.md")?;
    let head = git(&repo, &["rev-parse", "HEAD"])?;
    if let Ok(expected) = std::env::var("ADZE_UPGRADE_HEAD") {
        ensure!(expected == head, "expected {expected}, checked out {head}");
    }
    check_directory_controls()?;
    let target = std::env::var_os("ADZE_UPGRADE_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repo.join("target/consumer-upgrade"));
    fs::create_dir_all(&target)?;
    let out = tempfile::Builder::new()
        .prefix("attempt-")
        .tempdir_in(target)?
        .keep();
    println!(
        "Source upgrade on {}: {}",
        std::env::consts::OS,
        out.display()
    );

    let prior = tempfile::tempdir()?;
    let original = prepare(&repo, prior.path(), &out.join("prior"), PRIOR, "0.9.0")?;
    let tests = exercise(prior.path(), &out.join("prior"))?;
    prior.close()?;
    let candidate = tempfile::tempdir()?;
    let preserved = prepare(
        &repo,
        candidate.path(),
        &out.join("candidate"),
        &head,
        "0.10.0",
    )?;
    ensure!(
        original == preserved,
        "the consumer tree changed during upgrade"
    );
    let upgraded = exercise(candidate.path(), &out.join("candidate"))?;
    ensure!(
        tests == upgraded,
        "the executed test identities changed during upgrade"
    );
    incompatible_default(candidate.path(), &out)
}
