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

/// rustup gives this variable priority over the project's own toolchain file.
/// Anything started by a rustup-proxied parent, `cargo run` included, inherits it.
#[cfg(any(target_os = "linux", windows))]
const SELECTION_OVERRIDE: &str = "RUSTUP_TOOLCHAIN";

/// Which toolchain selection a probe observes.
#[cfg(any(target_os = "linux", windows))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    /// What the project directory selects without the inherited override.
    Project,
    /// What this process's environment selects, override included.
    Inherited,
}

#[cfg(target_os = "linux")]
fn capture(
    program: &Path,
    dir: &Path,
    bootstrap: &Path,
    selection: Selection,
) -> anyhow::Result<crate::runner_warden::WardenOutput> {
    let mut env: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> = ENV
        .into_iter()
        .map(|(k, v)| (k.into(), Some(v.into())))
        .collect();
    if selection == Selection::Project {
        env.push((SELECTION_OVERRIDE.into(), None));
    }
    let request = crate::runner_warden::WardenRequest {
        program: program.into(),
        args: vec!["--version".into()],
        cwd: Some(dir.to_owned()),
        env,
    };
    crate::runner_invocation::capture_warden(&request, POLICY, bootstrap)
}

#[cfg(windows)]
fn capture(
    program: &Path,
    dir: &Path,
    bootstrap: &Path,
    selection: Selection,
) -> Result<std::process::Output, native::CaptureError> {
    use crate::runner_windows_request::{EnvironmentChange, EnvironmentPolicy, RunnerRequest};
    let mut changes: Vec<_> = ENV
        .into_iter()
        .map(|(k, v)| EnvironmentChange::Set(k.into(), v.into()))
        .collect();
    if selection == Selection::Project {
        changes.push(EnvironmentChange::Remove(SELECTION_OVERRIDE.into()));
    }
    let request = RunnerRequest {
        program: program.into(),
        args: vec!["--version".into()],
        cwd: Some(dir.to_owned()),
        environment: EnvironmentPolicy::Inherit,
        changes,
    };
    // The doctor process must use the same bootstrap as the runner, never
    // a project-provided program or an unbounded Command::output fallback.
    native::capture(&request, bootstrap, POLICY)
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
            // The TOML date parser validates calendar dates, including leap days.
            || date.parse::<toml::value::Datetime>().ok()?.date?.year == 0
            || parts.next().is_some()
        {
            return None;
        }
    }
    Some(version)
}

#[cfg(target_os = "linux")]
fn supervision_problem(program: &str) -> Finding {
    problem(
        Status::Error,
        format!("{program} --version could not be observed and cleaned up reliably"),
        "Run 'adze doctor' outside PID 1 with default SIGCHLD handling. Check that Linux allows /proc access, child subreaping, pidfd_open and pidfd_send_signal.",
    )
}

#[cfg(target_os = "linux")]
fn refusal(program: &str, error: anyhow::Error) -> anyhow::Result<Finding> {
    use crate::runner_warden::{WardenError, WardenObservation};

    if let Some(signal) = error.downcast_ref::<native::Cancellation>() {
        // Relay the original cancellation after cleanup without printing
        // any untrusted diagnostic bytes from the probe.
        return Err(anyhow::Error::msg(*signal));
    }
    let incomplete = error.downcast_ref::<WardenObservation>().is_some_and(|o| {
        !o.helper_reaped || o.helper_cleanup_error.is_some() || o.cleanup_problem.is_some()
    });
    let (status, message) = match error.downcast_ref::<WardenError>().filter(|_| !incomplete) {
        Some(WardenError::LeaderSpawn(_)) => (Status::Blocked, "was not executable on PATH"),
        Some(WardenError::Deadline { .. }) => (Status::Unknown, "exceeded its execution deadline"),
        Some(WardenError::DrainDeadline) => {
            (Status::Unknown, "exceeded its post-exit pipe deadline")
        }
        Some(WardenError::Limit(_)) => (Status::Unknown, "exceeded its output limit"),
        _ => return Ok(supervision_problem(program)),
    };
    Ok(probe_problem(program, status, message))
}

#[cfg(windows)]
fn refusal(program: &str, error: native::CaptureError) -> anyhow::Result<Finding> {
    use native::CaptureCause;
    if let Some(event) = error.cancellation() {
        // Only the event is needed for exit status. A full capture error
        // can print the version probe's stderr, including local paths.
        return Err(anyhow::Error::msg(event));
    }
    if !matches!(error.supervision_failures(), (None, None)) {
        return Ok(probe_problem(
            program,
            Status::Error,
            "could not be observed and cleaned up reliably",
        ));
    }
    // Never echo untrusted tool output, local paths or environment values.
    let (status, message) = match error.cause {
        CaptureCause::Spawn(_) => (Status::Blocked, "was not executable on PATH"),
        CaptureCause::ExternalSpawn(_) => (Status::Blocked, "was not executable on PATH"),
        CaptureCause::Deadline => (Status::Unknown, "exceeded its execution deadline"),
        CaptureCause::DrainDeadline => (Status::Unknown, "exceeded its post-exit pipe deadline"),
        CaptureCause::Limit(_, _) => (Status::Unknown, "exceeded its output limit"),
        _ => (
            Status::Error,
            "could not be observed and cleaned up reliably",
        ),
    };
    Ok(probe_problem(program, status, message))
}

#[cfg(any(target_os = "linux", windows))]
fn probe_problem(program: &str, status: Status, message: &str) -> Finding {
    problem(
        status,
        format!("{program} --version {message}"),
        "Check the selected toolchain and PATH in the project directory, then rerun 'adze doctor'",
    )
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
    let project = probe(dir, &bootstrap, &minimum, Selection::Project)?;
    if std::env::var_os(SELECTION_OVERRIDE).is_none_or(|value| value.is_empty())
        || matches!(&project, Err(finding) if finding.status == Status::Error)
    {
        // Never start another probe after a failure to supervise the first.
        return Ok(match project {
            Ok(seen) => passed(format!(
                "{seen} on PATH in the selected project meet the minimum {minimum}"
            )),
            Err(finding) => finding,
        });
    }
    let inherited = probe(dir, &bootstrap, &minimum, Selection::Inherited)?;
    Ok(combine_selections(&minimum, project, inherited))
}

/// Report the evidence for both selections. A failed version probe cannot
/// establish that the override selects a different toolchain.
#[cfg(any(target_os = "linux", windows))]
fn combine_selections(
    minimum: &Version,
    project: Result<String, Finding>,
    inherited: Result<String, Finding>,
) -> Finding {
    // Two identical failures establish the same problem in both contexts.
    // They do not establish the selected toolchain's version.
    if let (Err(first), Err(second)) = (&project, &inherited)
        && first.status == second.status
        && first.message == second.message
        && first.next_action == second.next_action
    {
        return Finding {
            status: first.status,
            message: first.message.clone(),
            next_action: first.next_action.as_ref().map(|action| {
                format!("Both probes failed with and without {SELECTION_OVERRIDE}. {action}")
            }),
        };
    }
    let mut local = match project {
        Ok(seen) if inherited.as_ref().is_ok_and(|other| *other == seen) => {
            return passed(format!(
                "{seen} on PATH in the selected project meet the minimum {minimum}"
            ));
        }
        Ok(seen) => passed(format!(
            "{seen} selected by the project meet the minimum {minimum}"
        )),
        Err(mut finding) => {
            finding.message = format!("Without {SELECTION_OVERRIDE}, {}", finding.message);
            finding
        }
    };
    match inherited {
        Ok(seen) => {
            let result = if local.status == Status::Passed {
                "also meet it".to_owned()
            } else {
                format!("meet the minimum {minimum}")
            };
            local.message.push_str(&format!(
                ". This environment's {SELECTION_OVERRIDE} override selects {seen}, which {result}"
            ));
        }
        Err(mut other) => {
            local.message.push_str(&format!(
                ". With {SELECTION_OVERRIDE} set, {}",
                other.message
            ));
            if other.status.priority() < local.status.priority() {
                local.status = other.status;
                local.next_action = other.next_action.take();
            }
            if local.status != Status::Error {
                let advice = format!(
                    "Unset {SELECTION_OVERRIDE} or point it at stable Rust {minimum} or newer, then rerun 'adze doctor'. Commands started through 'cargo run' or 'cargo +toolchain' set it."
                );
                local.next_action = Some(match local.next_action {
                    Some(first) => format!("{}. {advice}", first.trim_end_matches('.')),
                    None => advice,
                });
            }
        }
    }
    local
}

/// Probe rustc and cargo under one selection. The inner error is a finished
/// finding for that selection; the outer error is a cancellation to relay.
#[cfg(any(target_os = "linux", windows))]
fn probe(
    dir: &Path,
    bootstrap: &Path,
    minimum: &Version,
    selection: Selection,
) -> anyhow::Result<Result<String, Finding>> {
    let mut seen = Vec::new();
    for program in ["rustc", "cargo"] {
        let Some(executable) = executable(program) else {
            return Ok(Err(problem(
                Status::Blocked,
                format!("{program} was not found on PATH"),
                "Install the required stable Rust toolchain and check PATH.",
            )));
        };
        let output = match capture(&executable, dir, bootstrap, selection) {
            Ok(output) => output,
            Err(error) => return refusal(program, error).map(Err),
        };
        let action = format!(
            "Check {program} --version in the project directory and select stable Rust {minimum} or newer."
        );
        if !output.status.success() {
            let status = output
                .status
                .code()
                .map_or_else(|| output.status.to_string(), |code| format!("code {code}"));
            return Ok(Err(problem(
                Status::Unknown,
                format!("{program} --version exited with {status}"),
                action,
            )));
        }
        #[cfg(target_os = "linux")]
        {
            // A version probe should finish its own work. Even a clean
            // leader can leave a process holding files after pipe EOF.
            let Some(receipt) = output.owned_cleanup_receipt() else {
                return Ok(Err(supervision_problem(program)));
            };
            if receipt.reaped_descendants() != 0 {
                return Ok(Err(probe_problem(
                    program,
                    Status::Unknown,
                    "left child processes for cleanup",
                )));
            }
        }
        let Some(version) = stable_version(program, &output.stdout) else {
            return Ok(Err(problem(
                Status::Unknown,
                format!("{program} did not return a recognized stable version"),
                action,
            )));
        };
        if version < *minimum {
            return Ok(Err(problem(
                Status::Blocked,
                format!("{program} {version} is older than the required {minimum}"),
                action,
            )));
        }
        seen.push(format!("{program} {version}"));
    }
    Ok(Ok(seen.join(" and ")))
}

#[cfg(all(test, any(target_os = "linux", windows)))]
#[test]
fn inherited_cleanup_error_keeps_its_status_and_guidance() {
    for project in [
        Ok("rustc 1.95.0 and cargo 1.95.0".to_owned()),
        Err(problem(Status::Blocked, "project too old", "check version")),
    ] {
        let result = combine_selections(
            &Version::new(1, 95, 0),
            project,
            Err(problem(
                Status::Error,
                "cleanup failed",
                "inspect supervision",
            )),
        );
        assert_eq!(result.status, Status::Error);
        assert!(result.message.contains("cleanup failed"));
        assert_eq!(result.next_action.as_deref(), Some("inspect supervision"));
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(super) fn check(_: &Path, _: &toml::Table) -> anyhow::Result<Finding> {
    Ok(problem(
        Status::NotRun,
        "This platform lacks bounded toolchain probes",
        "Check rustc --version and cargo --version in the project directory.",
    ))
}
