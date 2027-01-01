use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::Command;

use crate::debug_blocks::{self, DebugBlockOptions};
use crate::no_mangle;
use xshell::{Shell, cmd};

// Filter Git's NUL-delimited output here so pathspec settings in a caller's
// environment cannot turn a recursive Rust scan into a literal "*.rs" query.
// Preserve Git's choice of repository, worktree and index.
pub(crate) fn rust_paths(bytes: &[u8]) -> Result<Vec<PathBuf>> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|name| name.ends_with(b".rs"))
        .map(|name| {
            let path = std::str::from_utf8(name).context("non-UTF-8 Git filename")?;
            Ok(PathBuf::from(path))
        })
        .collect()
}

pub fn lint(
    sh: &Shell,
    fix: bool,
    changed_only: bool,
    since: Option<String>,
    fast: bool,
    clippy_args: Vec<String>,
) -> Result<()> {
    if !fix {
        cmd!(sh, "cargo fmt --all -- --check")
            .run()
            .context("cargo fmt --check failed")?;
    }

    // Refuse invalid scopes and linked repair targets before formatting
    // the workspace in write mode.
    debug_blocks::run(DebugBlockOptions {
        fix,
        changed_only,
        since,
        files: Vec::new(),
    })
    .context("debug-block validation failed")?;

    if fix {
        cmd!(sh, "cargo fmt --all")
            .run()
            .context("cargo fmt (write mode) failed")?;
    }
    no_mangle::run(Vec::new()).context("no-mangle check failed")?;

    // Keep the two modes on the same error path. Inherit the streams so
    // diagnostics arrive as Cargo prints them, even if it exits early.
    let mut clippy = Command::new("cargo");
    clippy.arg("clippy");
    if fast {
        println!("Running Clippy on the eight supported core crates...");
        for package in [
            "adze",
            "adze-macro",
            "adze-tool",
            "adze-common",
            "adze-ir",
            "adze-glr-core",
            "adze-tablegen",
            "adze-engine",
        ] {
            clippy.args(["-p", package]);
        }
    } else {
        println!("Running Clippy on the workspace with all features...");
        clippy.args(["--workspace", "--all-features"]);
    }
    let status = clippy
        .args(["--", "-D", "warnings"])
        .args(clippy_args)
        .status()
        .context("could not start cargo clippy")?;
    if !status.success() {
        bail!("cargo clippy failed ({status})");
    }

    println!("✓ lint passed");
    Ok(())
}
