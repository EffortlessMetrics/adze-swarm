//! Parent-side admission of a completed static runner (#1066).
//!
//! A version-2 wire response describes the operation and its serialized output.
//! Neither that response nor a signal sent to a process group proves that every
//! descendant exited. On Linux and Windows only a completed native capture can
//! supply the evidence used here.

use std::process::Output;

/// A summary of the native receipt retained alongside the exact captured bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CustodyEvidence {
    #[cfg(windows)]
    JobEmpty,
    #[cfg(target_os = "linux")]
    ReapedExhausted { reaped: u32 },
}

/// A zero exit on an owned platform must also carry its parent-side evidence.
/// Keep the fields private so consumers cannot pair unrelated bytes and proof.
#[derive(Debug)]
pub(crate) struct CapturedOutput {
    output: Output,
    custody: Option<CustodyEvidence>,
    /// Every descendant is proved gone, even if the program itself failed.
    emptied: bool,
}

impl CapturedOutput {
    #[cfg(target_os = "linux")]
    pub(crate) fn from_warden(captured: crate::runner_warden::WardenOutput) -> Self {
        // A failed program has no success receipt, but the warden can still
        // have reaped everything it started.
        let emptied = captured.terminal.kind == crate::runner_warden::TerminalKind::Natural
            && captured.terminal.descendants_exhausted;
        // The receipt requires a checked terminal, EOF, clean helper and leader,
        // and subreaper exhaustion. A terminal flag alone is insufficient.
        let custody =
            captured
                .owned_cleanup_receipt()
                .map(|proof| CustodyEvidence::ReapedExhausted {
                    reaped: proof.reaped_descendants(),
                });
        Self {
            output: Output {
                status: captured.status,
                stdout: captured.stdout,
                stderr: captured.stderr,
            },
            custody,
            emptied,
        }
    }

    #[cfg(windows)]
    pub(crate) fn from_job(captured: crate::runner_windows::Captured) -> Self {
        // This native type requires signaled member handles, a stable empty
        // job and successful console restoration.
        Self {
            output: captured.into_output(),
            custody: Some(CustodyEvidence::JobEmpty),
            emptied: true,
        }
    }

    // Only an unqualified platform or a negative test can supply bare output.
    #[cfg(any(test, not(any(target_os = "linux", windows))))]
    pub(crate) fn unverified(output: Output) -> Self {
        Self {
            output,
            custody: None,
            emptied: false,
        }
    }

    pub(crate) fn custody(&self) -> Option<CustodyEvidence> {
        self.custody
    }

    pub(crate) fn left_no_process(&self) -> bool {
        self.emptied
    }

    /// Compiler probes and builds do not report a parser success.
    pub(crate) fn into_output_without_custody_claim(self) -> Output {
        self.output
    }

    /// Preserve the real nonzero exit and diagnostic channels. Reject an
    /// unproved zero exit before decoding the runner's private response.
    pub(crate) fn into_runner_output(self) -> anyhow::Result<Output> {
        #[cfg(any(target_os = "linux", windows))]
        anyhow::ensure!(
            !self.output.status.success() || self.custody.is_some(),
            "static runner reported success but its process boundary did not prove the descendant set terminated"
        );
        Ok(self.output)
    }
}
