//! Execute the statically quarantined package-wide commands with the normal
//! proof writer. Row numbers are the stable indices used by the selection
//! and execution suites. Only compatible rows share a disposable build.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};

use sha2::{Digest, Sha256};

use super::{RECEIPT_FILE_NAME, RawOutputLayout, SavedProof, checked_receipt, workspace_root};
use crate::executed_proof::{ProofReceipt, fnv_digest, proof_process, tokenize};

#[path = "../../tests/support/package_wide_ledger_rows.rs"]
mod ledger;
use ledger::PACKAGE_WIDE_LEDGER_ROWS as ROWS;

/// Shared by executed proof and the optional grouped listing in xtask tests.
pub const GROUPS: &[(&str, &[usize])] = &[
    ("basics", &[0, 1, 2, 3]),
    (
        "cli",
        &[
            4, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
        ],
    ),
    ("glr-core", &[5, 6]),
    ("tablegen", &[7]),
    ("runtime-glr", &[8]),
    ("parse-errors", &[9]),
    ("scanners", &[10, 11, 12, 13]),
    ("incremental", &[14]),
];

pub fn group_names() -> clap::builder::PossibleValuesParser {
    clap::builder::PossibleValuesParser::new(
        std::iter::once("all").chain(GROUPS.iter().map(|&(name, _)| name)),
    )
}

fn output(root: &Path, program: &str, args: &[&str]) -> Result<String> {
    let result = proof_process(program)
        .args(args)
        .current_dir(root)
        .output()?;
    ensure!(
        result.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?.trim_end().to_owned())
}

#[derive(PartialEq)]
struct Candidate {
    source: String,
    rustc: String,
}

fn candidate(root: &Path) -> Result<Candidate> {
    let top = output(root, "git", &["rev-parse", "--show-toplevel"])?;
    ensure!(
        same_file::is_same_file(root, top)?,
        "expected the workspace Git root"
    );
    // Git status skips entries marked assume-unchanged or skip-worktree.
    // For release evidence ask for a full checkout instead of editing the index.
    let files = output(root, "git", &["ls-files", "-v", "-z"])?;
    if let Some(hidden) = files.split('\0').find(|entry| {
        entry.starts_with('S') || entry.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
    }) {
        anyhow::bail!(
            "tracked path hidden from Git status: {hidden:?}. Use a full, clean checkout"
        );
    }
    let status = output(
        root,
        "git",
        &[
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    ensure!(
        status.is_empty(),
        "use a clean checkout, including untracked files"
    );
    let commit = output(root, "git", &["rev-parse", "--verify", "HEAD"])?;
    let rustc = output(root, "rustc", &["--version"])?;
    ensure!(
        !commit.is_empty() && !rustc.is_empty(),
        "missing source or compiler identity"
    );
    Ok(Candidate {
        source: format!("{commit} (clean)"),
        rustc,
    })
}

fn verify_rows(root: &Path) -> Result<()> {
    // The executable may have been built in another checkout.
    let file = "xtask/tests/support/package_wide_ledger_rows.rs";
    let inventory =
        fs::read_to_string(root.join(file)).with_context(|| format!("reading {file}"))?;
    ensure!(
        inventory
            .lines()
            .eq(include_str!("../../tests/support/package_wide_ledger_rows.rs").lines()),
        "package row inventory changed, rebuild xtask"
    );
    let mut indices: Vec<_> = GROUPS
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    indices.sort_unstable();
    ensure!(
        indices.into_iter().eq(0..ROWS.len()),
        "each ledger row needs exactly one group"
    );
    let tiers = fs::read_to_string(root.join("docs/status/SUPPORT_TIERS.md"))?;
    for (id, command) in ROWS.iter().enumerate() {
        ensure!(
            tiers.contains(&format!("`{command}`")),
            "row {id:02} missing from SUPPORT_TIERS.md"
        );
    }
    Ok(())
}

fn exercise(root: &Path, build: &Path, dir: &Path, command: &str) -> Result<()> {
    // Set build overrides on this child only. Keep the reviewed command
    // intact, including its filters and ignored-test policy.
    let status = proof_process(std::env::current_exe()?)
        .current_dir(root)
        .args(["proof", "run", "--out"])
        .arg(dir)
        .args(["--command", command])
        .env("CARGO_TARGET_DIR", build)
        .env("CARGO_BUILD_BUILD_DIR", build)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .env("CARGO_PROFILE_TEST_DEBUG", "0")
        .env("CARGO_PROFILE_DEV_STRIP", "symbols")
        .env("CARGO_PROFILE_TEST_STRIP", "symbols")
        .env("INSTA_UPDATE", "no")
        .env("INSTA_FORCE_PASS", "0")
        .env_remove("INSTA_FORCE_UPDATE")
        .env_remove("INSTA_FORCE_UPDATE_SNAPSHOTS")
        .env_remove("UPDATE_GOLDEN")
        .status()?;
    ensure!(
        status.success(),
        "proof run returned {status}. Keep the partial output in {}",
        dir.display()
    );
    Ok(())
}

fn read_pair(dir: &Path) -> Result<(ProofReceipt, String)> {
    let path = dir.join(RECEIPT_FILE_NAME);
    ensure!(
        dir.symlink_metadata()?.is_dir() && path.symlink_metadata()?.is_file(),
        "expected a regular receipt at {}",
        path.display()
    );
    let bytes = fs::read(&path)?;
    let saved: SavedProof = serde_json::from_slice(&bytes)?;
    ensure!(
        matches!(saved.raw_output_layout, RawOutputLayout::Adjacent),
        "expected an adjacent raw log"
    );
    let receipt = checked_receipt(&path, saved, true)?;
    Ok((receipt, format!("{:x}", Sha256::digest(&bytes))))
}

fn verify_row(
    dir: &Path,
    build: Option<&Path>,
    expected: &Candidate,
    command: &str,
) -> Result<String> {
    let (receipt, digest) = read_pair(dir)?;
    ensure!(
        receipt.source_tree == expected.source,
        "source differs from {}",
        expected.source
    );
    ensure!(
        receipt.toolchain == expected.rustc,
        "toolchain differs from {}",
        expected.rustc
    );
    ensure!(
        receipt.command_argv == tokenize(command) && !receipt.include_ignored,
        "command or ignore policy differs from {command}"
    );
    if let Some(build) = build {
        // Only open executables from the build we just created. A retained
        // receipt can be checked after that directory has been discarded.
        let build = build.canonicalize()?;
        for executable in &receipt.executables {
            let file = Path::new(&executable.path).canonicalize()?;
            ensure!(
                file.starts_with(&build),
                "executable outside this group build"
            );
            let (digest, len) = fnv_digest(&file)?;
            ensure!(
                len == executable.len && digest == executable.digest,
                "built executable changed: {}",
                file.display()
            );
        }
    }
    let n = &receipt.counts;
    println!(
        "  selected={} executed={} passed={} failed={} ignored={}",
        n.selected, n.executed, n.passed, n.failed, n.ignored
    );
    Ok(digest)
}

// A row can have a valid receipt even if checking its executable or cleaning
// the build fails. Publish this list only once the whole selection succeeded.
fn finish(out: &Path, check: bool, sums: &[u8]) -> Result<()> {
    let path = out.join("SHA256SUMS");
    if check {
        ensure!(
            path.symlink_metadata()
                .context("incomplete run: missing SHA256SUMS")?
                .is_file()
                && fs::read(path)? == sums,
            "SHA256SUMS differs from the selected receipts. Use the original --group and unmodified output"
        );
    } else {
        let mut file = tempfile::NamedTempFile::new_in(out)?;
        file.write_all(sums)?;
        file.persist_noclobber(path)
            .context("publishing SHA256SUMS")?;
    }
    Ok(())
}

pub fn run(group: &str, out: &Path, check: bool) -> Result<()> {
    let root = workspace_root()?;
    let expected = candidate(&root)?;
    verify_rows(&root)?;
    let out = std::path::absolute(out)?;
    let groups: Vec<_> = GROUPS
        .iter()
        .copied()
        .filter(|(name, _)| group == "all" || group == *name)
        .collect();
    ensure!(!groups.is_empty(), "unknown group {group}");
    if !check {
        let parent = out
            .parent()
            .context("expected a fresh results directory")?
            .canonicalize()
            .context("create the parent of --out first")?;
        ensure!(
            !parent.starts_with(root.canonicalize()?),
            "put --out outside the checkout"
        );
        fs::create_dir(&out)
            .with_context(|| format!("use a fresh --out directory: {}", out.display()))?;
    }
    println!("{} with {}", expected.source, expected.rustc);
    let mut verified = Vec::new();
    for (name, ids) in groups {
        let build = if check {
            None
        } else {
            Some(
                tempfile::Builder::new()
                    .prefix(".build-")
                    .tempdir_in(&out)?,
            )
        };
        for &id in ids {
            let command = ROWS[id];
            let dir = out.join(format!("{id:02}"));
            println!("{name} {id:02}: {command}");
            if let Some(build) = &build {
                exercise(&root, build.path(), &dir, command)
                    .with_context(|| format!("running row {id:02}"))?;
            }
            let digest = verify_row(&dir, build.as_ref().map(|b| b.path()), &expected, command)
                .with_context(|| format!("checking row {id:02} in {}", dir.display()))?;
            verified.push((id, digest));
        }
        if let Some(build) = build {
            build
                .close()
                .context("removing the group's temporary build directory")?;
        }
        ensure!(
            candidate(&root)? == expected,
            "source or toolchain changed during {name}"
        );
    }
    // A later command can change an earlier receipt or its adjacent log.
    // After the last command and build cleanup, compare each retained pair
    // with the receipt that passed live executable validation.
    let mut sums = Vec::new();
    for (id, digest) in &verified {
        if !check {
            let (_, retained) = read_pair(&out.join(format!("{id:02}")))
                .with_context(|| format!("rechecking row {id:02} before publishing SHA256SUMS"))?;
            ensure!(
                &retained == digest,
                "row {id:02} receipt changed after executable validation"
            );
        }
        writeln!(sums, "{digest}  {id:02}/{RECEIPT_FILE_NAME}")?;
    }
    finish(&out, check, &sums)?;
    println!(
        "Verified {} package-wide rows in {}",
        verified.len(),
        out.display()
    );
    Ok(())
}
