//! Explicit subprocess inputs for the static runner and its dormant cache.
//!
//! These four call sites inherit the CLI's cwd and environment and apply only
//! ordered environment sets. This is deliberately narrower than `Command`:
//! there is no `env_clear`, removal, raw argument or arbitrary creation option.
//! Linux and Windows use the existing bounded custody implementation and must
//! return a positive descendant receipt with their result. Other platforms
//! retain the existing output path without claiming those bounds.

use crate::runner_custody::CapturedOutput;
#[cfg(target_os = "linux")]
use crate::runner_custody::DescendantCustody;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::fmt;
#[cfg(windows)]
use std::path::PathBuf;

/// Reserved authority boundary for a platform-proved empty execution owner.
///
/// This is the *cache-owner* authority, not the success receipt: a capture may
/// report a runner success with [`crate::runner_custody::DescendantCustody`]
/// while this type stays uninhabited. No platform receipt is bound to a cache
/// owner yet. It has no constructor, including under cfg(test); generic Output,
/// exit status, an error name, pipe EOF, a descendant receipt and a destructor
/// cannot produce release authority. The future platform-only producer must
/// bind its private invocation/cleanup evidence to the exact opaque
/// durable-owner binding supplied by its caller.
pub(crate) enum OwnedCleanupReceipt {}

impl OwnedCleanupReceipt {
    pub(crate) fn is_for(&self, _binding: &[u8; 32]) -> bool {
        match *self {}
    }
}

/// Marks a process refusal which must never become a cache miss or retry.
///
/// Use this as an anyhow context, rather than wrapping the source error in an
/// opaque type: the CLI must still downcast the concrete platform CaptureError
/// to observe and restore its cancellation exit behavior.
#[derive(Debug)]
pub(crate) struct ProcessFailure;

impl fmt::Display for ProcessFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("static runner process boundary failed")
    }
}

/// Explicit data; no subprocess configuration is recovered from Command getters.
pub(crate) struct RunnerInvocation {
    pub(crate) program: OsString,
    pub(crate) args: Vec<OsString>,
    pub(crate) environment: Vec<(OsString, OsString)>,
}

/// Choose custody once, before any cache or build operation.
pub(crate) struct ProcessRunner {
    #[cfg(target_os = "linux")]
    pub(crate) warden: bool,
    #[cfg(windows)]
    pub(crate) bootstrap: PathBuf,
}

impl ProcessRunner {
    pub(crate) fn capture(&self, invocation: &RunnerInvocation) -> Result<CapturedOutput> {
        self.capture_inner(invocation).context(ProcessFailure)
    }

    fn capture_inner(&self, invocation: &RunnerInvocation) -> Result<CapturedOutput> {
        #[cfg(windows)]
        {
            use crate::runner_windows_request::{
                EnvironmentChange, EnvironmentPolicy, RunnerRequest,
            };

            let request = RunnerRequest {
                program: invocation.program.clone(),
                args: invocation.args.clone(),
                environment: EnvironmentPolicy::Inherit,
                changes: invocation
                    .environment
                    .iter()
                    .map(|(key, value)| EnvironmentChange::Set(key.clone(), value.clone()))
                    .collect(),
                // Preserve Cargo's inherited cwd/config discovery.
                cwd: None,
            };
            let captured = crate::runner_windows::capture(
                &request,
                &self.bootstrap,
                crate::runner_windows::CARGO_RUN_POLICY,
            )?;
            // The job-accounting receipt is the parent's proof; a generic
            // `Output` cannot produce one.
            Ok(CapturedOutput::owned(
                captured.output,
                Some(captured.custody),
            ))
        }
        #[cfg(target_os = "linux")]
        if self.warden {
            use crate::runner_process::CARGO_RUN_POLICY;
            use crate::runner_warden::{WardenPolicy, WardenRequest};
            use std::process::Output;

            let request = WardenRequest {
                program: invocation.program.clone(),
                args: invocation.args.clone(),
                env: invocation.environment.clone(),
                cwd: None,
            };
            let policy = WardenPolicy {
                stdout_bytes: CARGO_RUN_POLICY.stdout_bytes,
                stderr_bytes: CARGO_RUN_POLICY.stderr_bytes,
                total_timeout: CARGO_RUN_POLICY.total_timeout,
                cleanup_timeout: CARGO_RUN_POLICY.cleanup_timeout,
            };
            let output = capture_warden(&request, policy)?;
            // The cache-authority receipt stays separate; the warden terminal's
            // exhaustion flag is the positive fact this boundary returns.
            if output.status.success() && output.owned_cleanup_receipt().is_none() {
                anyhow::bail!("static runner warden custody produced no cleanup receipt");
            }
            let custody = output
                .terminal
                .descendants_exhausted
                .then(|| DescendantCustody::reaped_exhausted(output.terminal.reaped_descendants));
            return Ok(CapturedOutput::owned(
                Output {
                    status: output.status,
                    stdout: output.stdout,
                    stderr: output.stderr,
                },
                custody,
            ));
        }
        #[cfg(not(windows))]
        {
            let mut command = std::process::Command::new(&invocation.program);
            command.args(&invocation.args);
            for (key, value) in &invocation.environment {
                command.env(key, value);
            }
            #[cfg(target_os = "linux")]
            {
                let captured = crate::runner_process::capture(
                    &mut command,
                    crate::runner_process::CARGO_RUN_POLICY,
                )?;
                Ok(CapturedOutput::owned(
                    captured.output,
                    Some(captured.custody),
                ))
            }
            #[cfg(not(target_os = "linux"))]
            {
                Ok(CapturedOutput::portable(command.output()?))
            }
        }
    }
}

/// The CLI must remain alive until the warden has finished its cleanup attempt.
/// Relay an owned signal only after run_cli unwinds all temporary resources.
#[cfg(target_os = "linux")]
fn capture_warden(
    request: &crate::runner_warden::WardenRequest,
    policy: crate::runner_warden::WardenPolicy,
) -> Result<crate::runner_warden::WardenOutput> {
    use crate::{runner_process, runner_warden};

    if rustix::process::getpid().is_init() {
        anyhow::bail!("static runner signal custody is unavailable when the CLI is Linux PID 1");
    }
    let exe = std::env::current_exe().context("locating the static runner warden")?;
    let mut guard = runner_process::SignalGuard::acquire()?;
    // Finish even after partial installation. A late signal can win the
    // guard's atomic close after capture_polling has already returned.
    let result = guard
        .install()
        .context("installing static runner signal handlers")
        .and_then(|()| {
            runner_warden::capture_polling(
                request,
                policy,
                runner_process::CARGO_RUN_POLICY.drain_timeout,
                &exe,
                || runner_process::cancellation().is_some(),
            )
            .map_err(|failure| {
                let mut error = anyhow::Error::new(failure.cause);
                if let Some(problem) = failure.observation.cleanup_problem {
                    error = error.context(format!("warden cleanup: {problem}"));
                }
                if let Some(problem) = failure.observation.helper_cleanup_error {
                    error = error.context(format!("warden helper cleanup: {problem}"));
                }
                error
            })
        });
    let (signal, restore_error) = guard.finish();
    if signal.is_none() && restore_error.is_none() {
        return result;
    }
    let mut error = match result {
        Ok(output) => anyhow::anyhow!("static runner finished with {}", output.status),
        Err(error) => error,
    };
    if let Some(problem) = restore_error {
        error = error.context(format!("static runner signal restore: {problem}"));
    }
    if let Some(signal) = signal {
        error = error.context(signal).context("static runner cancellation");
    }
    Err(error)
}
