//! Execute a journaled request with the CLI's native capture backends (#1270).
//! Process-group cleanup on Linux cannot attest to descendants that left the
//! group. Nothing here issues a cache ownership or release qualification token.

use crate::local_release_command::{
    CommandObservation, EnvironmentChange, PendingCommand, RecordedObservation, ReleaseCommand,
};
#[cfg(target_os = "linux")]
use crate::runner_process as backend;
#[cfg(windows)]
use crate::runner_windows as backend;
use anyhow::{Context, Result};
#[cfg(any(target_os = "linux", windows))]
use std::time::Duration;

// Record the actual stderr cap in the intent. The Linux backend rejects a
// policy larger than its cap before spawning.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const fn stderr_limit(_fallback: usize) -> usize {
    backend::CARGO_RUN_POLICY.stderr_bytes
}
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) const fn stderr_limit(fallback: usize) -> usize {
    fallback
}

pub(crate) fn execute_pending(pending: PendingCommand) -> Result<RecordedObservation> {
    let request = pending.request();
    let observation = capture(request).unwrap_or_else(|error| {
        CommandObservation::failed(
            error.context(format!("capturing release command {}", request.name())),
            None,
            Vec::new(),
            Vec::new(),
        )
    });
    match observation.natural_status {
        Some(status) => pending
            .complete(observation)
            .with_context(|| format!("release command observation ({status})")),
        None => pending.complete(observation),
    }
}

#[cfg(not(windows))]
fn command(request: &ReleaseCommand) -> std::process::Command {
    let mut command = std::process::Command::new(request.program());
    command.args(request.arguments()).current_dir(request.cwd());
    for change in request.environment() {
        match change {
            EnvironmentChange::Set { name, value, .. } => command.env(name, value),
            EnvironmentChange::Remove(name) => command.env_remove(name),
        };
    }
    command
}

// Preserve the previous unqualified behavior outside the selected hosts.
#[cfg(not(any(target_os = "linux", windows)))]
fn capture(request: &ReleaseCommand) -> Result<CommandObservation> {
    let output = command(request).output()?;
    Ok(CommandObservation::natural(
        output.status,
        output.stdout,
        output.stderr,
    ))
}

#[cfg(any(target_os = "linux", windows))]
fn capture(request: &ReleaseCommand) -> Result<CommandObservation> {
    // Independent libtest fixtures run in one process. They must not race to
    // own its signal dispositions. Production runs one ordered command plan.
    #[cfg(test)]
    let _exclusive = {
        static OWNER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        OWNER.lock().unwrap_or_else(|error| error.into_inner())
    };
    let bounds = request.policy();
    let policy = backend::CapturePolicy {
        stdout_bytes: bounds.stdout_bytes,
        stderr_bytes: bounds.stderr_bytes,
        total_timeout: Duration::from_millis(bounds.total_millis),
        drain_timeout: Duration::from_millis(bounds.drain_millis),
        cleanup_timeout: Duration::from_millis(bounds.cleanup_millis),
    };
    #[cfg(target_os = "linux")]
    let result = backend::capture(&mut command(request), policy);
    #[cfg(windows)]
    let result = backend::capture(&windows_request(request), &bootstrap()?, policy);

    use crate::local_release_command::CaptureLimit;
    let enforced = if cfg!(windows) {
        "bounded_windows_job_capture"
    } else {
        "bounded_linux_process_group_capture"
    };
    Ok(match result {
        Ok(output) => {
            let mut obs = CommandObservation::natural(output.status, output.stdout, output.stderr);
            obs.capture_enforcement_evidence = enforced;
            obs
        }
        Err(mut error) => {
            // Move, don't decode or duplicate, the captured prefixes. In
            // particular stderr is not part of the public failure text.
            let stdout = std::mem::take(&mut error.stdout);
            let stderr = std::mem::take(&mut error.stderr);
            let status = error.natural_status;
            let limit = match error.cause {
                backend::CaptureCause::Limit(backend::Channel::Stdout, _) => {
                    Some(CaptureLimit::Stdout)
                }
                backend::CaptureCause::Limit(backend::Channel::Stderr, _) => {
                    Some(CaptureLimit::Stderr)
                }
                _ => None,
            };
            let timed_out = matches!(
                error.cause,
                backend::CaptureCause::Deadline | backend::CaptureCause::DrainDeadline
            );
            let cause = if error.cancellation().is_some() {
                anyhow::Error::new(error)
            } else {
                let detail = error.to_string();
                match error.cause {
                    backend::CaptureCause::Spawn(io) => anyhow::Error::new(io).context(detail),
                    #[cfg(windows)]
                    backend::CaptureCause::ExternalSpawn(io) => {
                        anyhow::Error::new(io).context(detail)
                    }
                    _ => anyhow::Error::new(error),
                }
            };
            let mut obs = CommandObservation::failed(
                cause.context(format!("capturing release command {}", request.name())),
                status,
                stdout,
                stderr,
            );
            obs.capture_limit = limit;
            if limit.is_some() || timed_out {
                obs.capture_enforcement_evidence = enforced;
            }
            obs
        }
    })
}

/// Called after recording the failed observation and unwinding all owners.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn relay_cancellation(error: &anyhow::Error) {
    if let Some(signal) = error
        .downcast_ref::<backend::CaptureError>()
        .and_then(backend::CaptureError::cancellation)
    {
        eprintln!("{error:#}");
        #[cfg(target_os = "linux")]
        backend::exit_after_cancellation(signal);
        #[cfg(windows)]
        std::process::exit(signal.exit_code());
    }
}

#[cfg(windows)]
fn windows_request(request: &ReleaseCommand) -> crate::runner_windows_request::RunnerRequest {
    use crate::runner_windows_request::{
        EnvironmentChange as Change, EnvironmentPolicy, RunnerRequest,
    };
    RunnerRequest {
        program: request.program().to_owned(),
        args: request.arguments().to_vec(),
        cwd: Some(request.cwd().to_owned()),
        environment: EnvironmentPolicy::Inherit,
        changes: request
            .environment()
            .iter()
            .map(|change| match change {
                EnvironmentChange::Set { name, value, .. } => {
                    Change::Set(name.clone(), value.clone())
                }
                EnvironmentChange::Remove(name) => Change::Remove(name.clone()),
            })
            .collect(),
    }
}

#[cfg(all(windows, not(test)))]
fn bootstrap() -> Result<std::path::PathBuf> {
    std::env::current_exe().context("locating xtask for the private job bootstrap")
}

// A binary unit test runs libtest's main, which cannot decode job handles.
// Resolve the real workspace executable through Cargo once per test process.
#[cfg(all(windows, test))]
fn bootstrap() -> Result<std::path::PathBuf> {
    use std::path::PathBuf;
    use std::sync::OnceLock;
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    if let Some(path) = EXE.get() {
        return Ok(path.clone());
    }
    let mut cargo = std::process::Command::new(env!("CARGO"));
    cargo.current_dir(env!("CARGO_MANIFEST_DIR")).args([
        "build",
        "--offline",
        "--locked",
        "-p",
        "xtask",
        "--bin",
        "xtask",
        "--message-format=json",
    ]);
    #[cfg(all(target_arch = "x86_64", target_env = "msvc"))]
    cargo.args(["--target", "x86_64-pc-windows-msvc"]);
    let output = cargo.output()?;
    anyhow::ensure!(
        output.status.success(),
        "building xtask bootstrap: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for line in std::str::from_utf8(&output.stdout)?.lines() {
        let message: serde_json::Value = serde_json::from_str(line)?;
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == "xtask"
            && let Some(path) = message["executable"].as_str()
        {
            return Ok(EXE.get_or_init(|| path.into()).clone());
        }
    }
    anyhow::bail!("Cargo did not report the xtask bootstrap executable")
}
