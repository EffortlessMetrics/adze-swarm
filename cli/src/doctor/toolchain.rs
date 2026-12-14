//! Invoke only bounded version probes. Preserve cancellation so the CLI's
//! existing outer signal handler can relay it after the native cleanup.

use super::{Finding, Status, passed, problem};
use std::path::Path;

#[cfg(target_os = "linux")]
use crate::runner_process as native;
#[cfg(windows)]
use crate::runner_windows as native;

#[cfg(any(target_os = "linux", windows))]
use semver::Version;

#[cfg(any(target_os = "linux", windows))]
const POLICY: native::CapturePolicy = native::CapturePolicy {
    stdout_bytes: 4096,
    stderr_bytes: 8192,
    total_timeout: std::time::Duration::from_secs(5),
    drain_timeout: std::time::Duration::from_millis(500),
    cleanup_timeout: std::time::Duration::from_secs(2),
};

#[cfg(any(target_os = "linux", windows))]
const ENV: [(&str, &str); 3] = [
    ("CARGO_NET_OFFLINE", "true"),
    ("RUSTUP_AUTO_INSTALL", "0"),
    ("RUSTUP_NO_UPDATE_CHECK", "1"),
];

#[cfg(target_os = "linux")]
fn capture(program: &Path, dir: &Path) -> Result<std::process::Output, native::CaptureError> {
    let mut cmd = std::process::Command::new(program);
    cmd.current_dir(dir).arg("--version").envs(ENV);
    // A version probe reports no runner success, so it does not claim the
    // descendant receipt; the bounded group still owns and stops descendants.
    native::capture(&mut cmd, POLICY).map(|captured| captured.output)
}

#[cfg(windows)]
fn capture(
    program: &Path,
    dir: &Path,
    bootstrap: &Path,
) -> Result<std::process::Output, native::CaptureError> {
    use crate::runner_windows_request::{EnvironmentChange, EnvironmentPolicy, RunnerRequest};
    let request = RunnerRequest {
        program: program.into(),
        args: vec!["--version".into()],
        cwd: Some(dir.to_owned()),
        environment: EnvironmentPolicy::Inherit,
        changes: ENV
            .into_iter()
            .map(|(k, v)| EnvironmentChange::Set(k.into(), v.into()))
            .collect(),
    };
    // The doctor process must use the same bootstrap as the runner, never
    // a project-provided program or an unbounded Command::output fallback.
    // A version probe reports no runner success, so it does not claim the
    // descendant receipt; the bounded job still owns and stops descendants.
    native::capture(&request, bootstrap, POLICY).map(|captured| captured.output)
}

#[cfg(any(target_os = "linux", windows))]
fn stable_version(program: &str, stdout: &[u8]) -> Option<Version> {
    let text = std::str::from_utf8(stdout).ok()?;
    let mut lines = text.lines();
    let mut parts = lines.next()?.split_ascii_whitespace();
    if lines.next().is_some() || parts.next()? != program {
        return None;
    }
    let version = Version::parse(parts.next()?).ok()?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return None;
    }
    // Standard builds append one parenthesized commit and date.
    if let Some(commit) = parts.next() {
        let hash = commit.strip_prefix('(')?;
        let date = parts.next()?.strip_suffix(')')?;
        if !(7..=40).contains(&hash.len())
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || date.len() != 10
            || !date.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 4 | 7) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
            || parts.next().is_some()
        {
            return None;
        }
    }
    Some(version)
}

#[cfg(any(target_os = "linux", windows))]
fn refusal(program: &str, error: native::CaptureError) -> anyhow::Result<Finding> {
    use native::CaptureCause;
    if error.cancellation().is_some() {
        return Err(error.into());
    }
    // Never echo untrusted tool output, local paths or environment values.
    let (status, message) = match error.cause {
        CaptureCause::Spawn(_) => (Status::Blocked, "was not executable on PATH"),
        #[cfg(windows)]
        CaptureCause::ExternalSpawn(_) => (Status::Blocked, "was not executable on PATH"),
        CaptureCause::Deadline => (Status::Unknown, "exceeded its execution deadline"),
        CaptureCause::DrainDeadline => (Status::Unknown, "exceeded its post-exit pipe deadline"),
        CaptureCause::Limit(_, _) => (Status::Unknown, "exceeded its output limit"),
        _ => (
            Status::Error,
            "could not be observed and cleaned up reliably",
        ),
    };
    Ok(problem(
        status,
        format!("{program} --version {message}"),
        "Check the selected toolchain and PATH in the project directory, then rerun 'adze doctor'",
    ))
}

// Do not execute a compiler or wrapper named in a project config. A
// version probe on PATH cannot establish that toolchain's version.
#[cfg(any(target_os = "linux", windows))]
fn uses_path_tools(dir: &Path) -> Option<()> {
    const OVERRIDES: &[&str] = &[
        "RUSTC",
        "CARGO_BUILD_RUSTC",
        "RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    ];
    if OVERRIDES
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|s| !s.is_empty()))
    {
        return None;
    }
    let home = match std::env::var_os("CARGO_HOME").filter(|v| !v.is_empty()) {
        Some(path) => dir.join(path),
        None => std::env::home_dir()?.join(".cargo"),
    };
    let config_dirs = dir.ancestors().map(|p| p.join(".cargo")).chain([home]);
    for config_dir in config_dirs {
        for file in ["config.toml", "config"] {
            let path = config_dir.join(file);
            if !path.try_exists().ok()? {
                continue;
            }
            let config: toml::Table =
                toml::from_str(&super::read_text(&path, super::MANIFEST_LIMIT)?).ok()?;
            // Do not follow includes or run binaries from a selected config.
            if config.contains_key("include") {
                return None;
            }
            if let Some(env) = config.get("env")
                && env.as_table()?.keys().any(|key| {
                    OVERRIDES
                        .iter()
                        .chain(["RUSTUP_TOOLCHAIN", "PATH"].iter())
                        .any(|name| key.eq_ignore_ascii_case(name))
                })
            {
                return None;
            }
            if let Some(build) = config.get("build") {
                let build = build.as_table()?;
                if ["rustc", "rustc-wrapper", "rustc-workspace-wrapper"]
                    .iter()
                    .any(|key| build.contains_key(*key))
                {
                    return None;
                }
            }
        }
    }
    Some(())
}

// Resolve only explicit PATH entries in the caller's context before
// changing cwd. Preserve the executable basename for rustup proxy dispatch.
#[cfg(any(target_os = "linux", windows))]
fn executable(program: &str) -> Option<std::path::PathBuf> {
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    let caller = std::env::current_dir().ok()?;
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| caller.join(path).join(&file))
        .find(|path| path.is_file())
}

#[cfg(any(target_os = "linux", windows))]
pub(super) fn check(dir: &Path, manifest: &toml::Table) -> anyhow::Result<Finding> {
    if uses_path_tools(dir).is_none() {
        return Ok(problem(
            Status::Unknown,
            "Project Cargo configuration or compiler overrides prevent a PATH-only version check",
            "Check Cargo configuration and compiler overrides in the target project.",
        ));
    }
    #[cfg(windows)]
    let bootstrap = std::env::current_exe()?;
    let mut minimum = Version::parse(env!("CARGO_PKG_RUST_VERSION"))?;
    if let Some(required) = manifest.get("package").and_then(|p| p.get("rust-version")) {
        let parsed = required.as_str().and_then(|s| {
            if s.matches('.').count() == 1 {
                Version::parse(&format!("{s}.0")).ok()
            } else {
                Version::parse(s).ok()
            }
        });
        let Some(required) = parsed.filter(|v| v.pre.is_empty() && v.build.is_empty()) else {
            return Ok(problem(
                Status::Unknown,
                "Could not establish the package Rust version requirement",
                "Inspect the selected Cargo.toml and inherited workspace rust-version.",
            ));
        };
        minimum = minimum.max(required);
    }
    let mut seen = Vec::new();
    for program in ["rustc", "cargo"] {
        let Some(executable) = executable(program) else {
            return Ok(problem(
                Status::Blocked,
                format!("{program} was not found on PATH"),
                "Install the required stable Rust toolchain and check PATH.",
            ));
        };
        #[cfg(target_os = "linux")]
        let result = capture(&executable, dir);
        #[cfg(windows)]
        let result = capture(&executable, dir, &bootstrap);
        let output = match result {
            Ok(output) => output,
            Err(error) => return refusal(program, error),
        };
        let action = format!(
            "Check {program} --version in the project directory and select stable Rust {minimum} or newer."
        );
        if !output.status.success() {
            return Ok(problem(
                Status::Unknown,
                format!("{program} --version exited with {}", output.status),
                action,
            ));
        }
        let Some(version) = stable_version(program, &output.stdout) else {
            return Ok(problem(
                Status::Unknown,
                format!("{program} did not return a recognized stable version"),
                action,
            ));
        };
        if version < minimum {
            return Ok(problem(
                Status::Blocked,
                format!("{program} {version} is older than the required {minimum}"),
                action,
            ));
        }
        seen.push(format!("{program} {version}"));
    }
    Ok(passed(format!(
        "{} on PATH in the selected project meet the minimum {minimum}",
        seen.join(" and ")
    )))
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(super) fn check(_: &Path, _: &toml::Table) -> anyhow::Result<Finding> {
    Ok(problem(
        Status::NotRun,
        "This platform lacks bounded toolchain probes",
        "Check rustc --version and cargo --version in the project directory.",
    ))
}
