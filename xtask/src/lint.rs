use anyhow::{Context, Result, bail};
use std::process::Command;

use crate::debug_blocks::{self, DebugBlockOptions};
use crate::no_mangle;
use xshell::{Shell, cmd};

pub fn lint(
    sh: &Shell,
    fix: bool,
    changed_only: bool,
    since: Option<String>,
    fast: bool,
    clippy_args: Vec<String>,
) -> Result<()> {
    // 1) fmt
    if fix {
        cmd!(sh, "cargo fmt --all")
            .run()
            .context("cargo fmt (write mode) failed")?;
    } else {
        cmd!(sh, "cargo fmt --all -- --check")
            .run()
            .context("cargo fmt --check failed")?;
    }

    // 2) no-mangle check
    no_mangle::run(Vec::new()).context("no-mangle check failed")?;

    // 3) debug-block validator
    debug_blocks::run(DebugBlockOptions {
        fix,
        changed_only,
        since,
        files: Vec::new(),
    })
    .context("debug-block validation failed")?;

    // Keep the two modes on the same error path. Inherit the streams so
    // diagnostics arrive as Cargo prints them, even if it exits early.
    let mut clippy = Command::new("cargo");
    clippy.arg("clippy");
    if fast {
        println!("Running Clippy on the seven supported core crates...");
        for package in [
            "adze",
            "adze-macro",
            "adze-tool",
            "adze-common",
            "adze-ir",
            "adze-glr-core",
            "adze-tablegen",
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
