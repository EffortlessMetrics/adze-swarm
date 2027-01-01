//! Explicit subprocess inputs for the static runner and its dormant cache.
//!
//! A call site either inherits the CLI's cwd and environment and applies ordered
//! environment sets, or starts in a named directory with only the variables it
//! lists. This is deliberately narrower than `Command`: there is no single
//! removal, raw argument or arbitrary creation option.
//! Linux and Windows use bounded capture and require positive descendant
//! evidence before reporting a successful runner result. Other platforms
//! retain the existing output path without claiming those bounds.

use crate::runner_custody::CapturedOutput;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// Proof that the process started for one cache owner, and every descendant of
/// it, is gone.
///
/// Only [`ProcessRunner::capture_owned`] creates one, from the platform's own
/// evidence for that invocation, and it names the owner given to that call.
/// Exit status, output, pipe EOF, time and destructors cannot produce it. A
/// cancelled, timed out or otherwise refused capture has none, so its owner
/// stays reserved.
#[derive(Debug)]
pub(crate) struct OwnedCleanupReceipt {
    binding: [u8; 32],
}

impl OwnedCleanupReceipt {
    pub(crate) fn is_for(&self, binding: &[u8; 32]) -> bool {
        self.binding == *binding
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
    /// Start in this directory with only `environment`. `None` inherits the
    /// CLI's cwd and environment, including Cargo's configuration discovery.
    pub(crate) isolated_in: Option<PathBuf>,
}

/// Choose custody once, before any cache or build operation.
pub(crate) struct ProcessRunner {
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) bootstrap: PathBuf,
}

impl ProcessRunner {
    pub(crate) fn capture(&self, invocation: &RunnerInvocation) -> Result<CapturedOutput> {
        self.capture_inner(invocation).context(ProcessFailure)
    }

    /// Run a process on behalf of a durable owner. The receipt is present when
    /// the platform proved that no process of this invocation remains, whether
    /// or not the program itself succeeded.
    pub(crate) fn capture_owned(
        &self,
        invocation: &RunnerInvocation,
        binding: [u8; 32],
    ) -> Result<(CapturedOutput, Option<OwnedCleanupReceipt>)> {
        let captured = self.capture(invocation)?;
        let receipt = captured
            .left_no_process()
            .then_some(OwnedCleanupReceipt { binding });
        Ok((captured, receipt))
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
                environment: match invocation.isolated_in {
                    Some(_) => EnvironmentPolicy::Clear,
                    None => EnvironmentPolicy::Inherit,
                },
                changes: invocation
                    .environment
                    .iter()
                    .map(|(key, value)| EnvironmentChange::Set(key.clone(), value.clone()))
                    .collect(),
                cwd: invocation.isolated_in.clone(),
            };
            let captured = crate::runner_windows::capture_with_custody(
                &request,
                &self.bootstrap,
                crate::runner_windows::CARGO_RUN_POLICY,
            )?;
            Ok(CapturedOutput::from_job(captured))
        }
        #[cfg(target_os = "linux")]
        {
            use crate::runner_process::CARGO_RUN_POLICY;
            use crate::runner_warden::WardenRequest;

            // A warden request can only remove variables by name.
            let withheld = std::env::vars_os()
                .filter(|_| invocation.isolated_in.is_some())
                .map(|(name, _)| (name, None));
            let listed = invocation
                .environment
                .iter()
                .map(|(name, value)| (name.clone(), Some(value.clone())));
            let request = WardenRequest {
                program: invocation.program.clone(),
                args: invocation.args.clone(),
                env: withheld.chain(listed).collect::<Vec<_>>(),
                cwd: invocation.isolated_in.clone(),
            };
            capture_warden(&request, CARGO_RUN_POLICY, &self.bootstrap)
                .map(CapturedOutput::from_warden)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let mut command = std::process::Command::new(&invocation.program);
            command.args(&invocation.args);
            if let Some(directory) = &invocation.isolated_in {
                command.env_clear().current_dir(directory);
            }
            for (key, value) in &invocation.environment {
                command.env(key, value);
            }
            Ok(CapturedOutput::unverified(command.output()?))
        }
    }
}

// Keep the process-group entry point used by xtask and the signal contract
// tests type-checked against the same policy. CLI probes use the warden.
#[cfg(target_os = "linux")]
const _: fn(
    &mut std::process::Command,
    crate::runner_process::CapturePolicy,
) -> std::result::Result<std::process::Output, crate::runner_process::CaptureError> =
    crate::runner_process::capture;

/// The CLI must remain alive until the warden has finished its cleanup attempt.
/// Relay an owned signal only after run_cli unwinds all temporary resources.
#[cfg(target_os = "linux")]
pub(crate) fn capture_warden(
    request: &crate::runner_warden::WardenRequest<impl crate::runner_warden::EnvironmentValue>,
    policy: crate::runner_process::CapturePolicy,
    bootstrap: &std::path::Path,
) -> Result<crate::runner_warden::WardenOutput> {
    use crate::{runner_process, runner_warden};

    if rustix::process::getpid().is_init() {
        anyhow::bail!("static runner signal custody is unavailable when the CLI is Linux PID 1");
    }
    let mut guard = runner_process::SignalGuard::acquire()?;
    // Finish even after partial installation. A late signal can win the
    // guard's atomic close after capture_polling has already returned.
    let result = guard
        .install()
        .context("installing static runner signal handlers")
        .and_then(|()| {
            runner_warden::capture_polling(
                request,
                runner_warden::WardenPolicy {
                    stdout_bytes: policy.stdout_bytes,
                    stderr_bytes: policy.stderr_bytes,
                    total_timeout: policy.total_timeout,
                    cleanup_timeout: policy.cleanup_timeout,
                },
                policy.drain_timeout,
                bootstrap,
                || runner_process::cancellation().is_some(),
            )
            .map_err(|failure| anyhow::Error::new(failure.cause).context(failure.observation))
        });
    let (signal, restore_error) = guard.finish();
    if signal.is_none() && restore_error.is_none() {
        return result;
    }
    let mut error = match result {
        Ok(output) => anyhow::Error::msg(runner_warden::WardenObservation::from(output)),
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
