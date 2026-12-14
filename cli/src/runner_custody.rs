//! Positive descendant-empty custody for the private static runner (#1066).
//!
//! A generated runner is untrusted for custody facts: it cannot attest to the
//! processes it started, and a descendant which outlives its leader can still
//! hold the runner's stdout/stderr pipes or a writable file after the leader
//! reports success. Descendant emptiness is therefore proved by the *parent's*
//! operating-system primitive and never by the child's wire response.
//!
//! That is also the protocol decision: the fact is not a field of the private
//! `adze.static-runner` frame. The private protocol version stays `2`, and an
//! older, unframed or differently versioned runner is still refused by
//! `runner_protocol::unframe` instead of being silently trusted. A custody
//! field in the response header would let a child claim a fact only the parent
//! can observe.
//!
//! [`DescendantCustody`] can only be built from concrete platform evidence
//! ([`CustodyEvidence`]). A generic [`std::process::Output`], a zero exit
//! status, a name or a destructor cannot construct one, so a success result
//! carries the parent's proof out of the capture boundary as a value rather
//! than as a convention. [`require_success_custody`] is the single admission
//! gate: a zero-exit runner result is reported only when an owned boundary
//! supplied that proof.

use std::fmt;
use std::process::Output;

/// Concrete operating-system evidence that an owned descendant set ended.
///
/// The classification is complete on every platform. Production code
/// constructs each tier only on the OS which can observe it.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CustodyEvidence {
    /// Windows: the kill-on-close job reported zero active processes after
    /// termination. Breakaway is not permitted by this job, so that count is
    /// the runner's complete descendant set.
    JobEmpty,
    /// Linux warden: every adopted descendant was reaped and `wait` reached
    /// `ECHILD`. The warden's own terminal frame carries the flag.
    ReapedExhausted,
    /// Linux process group: the owned group was absent or signalled and its
    /// leader was reaped. Descendants which deliberately left the group are
    /// outside this bounded owner and are not claimed.
    GroupTerminated,
}

/// A positive descendant-custody receipt from the selected process boundary.
///
/// Its existence *is* the proof: every constructor below is only reachable
/// from the platform observation named by its evidence. There is deliberately
/// no constructor from an exit status, a captured output or a descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DescendantCustody {
    evidence: CustodyEvidence,
    reaped: u32,
}

#[allow(dead_code)] // Each constructor exists only on the OS that observes it.
impl DescendantCustody {
    /// Windows kill-on-close job accounting reached zero.
    pub(crate) fn job_empty() -> Self {
        Self {
            evidence: CustodyEvidence::JobEmpty,
            // The job primitive reports a count, not reap identities.
            reaped: 0,
        }
    }

    /// Linux warden reached `ECHILD` after reaping every descendant.
    pub(crate) fn reaped_exhausted(reaped: u32) -> Self {
        Self {
            evidence: CustodyEvidence::ReapedExhausted,
            reaped,
        }
    }

    /// Linux owned group ended (absent or signalled) and its leader was reaped.
    pub(crate) fn group_terminated() -> Self {
        Self {
            evidence: CustodyEvidence::GroupTerminated,
            reaped: 0,
        }
    }

    pub(crate) fn evidence(&self) -> CustodyEvidence {
        self.evidence
    }

    pub(crate) fn reaped_descendants(&self) -> u32 {
        self.reaped
    }
}

/// What the selected process boundary promises about descendants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DescendantPolicy {
    /// The boundary owns a bounded descendant set, so a successful result
    /// needs a positive receipt.
    Owned,
    /// No bounded owner exists on this platform. The existing portable runner
    /// path is preserved and makes no descendant claim; the public docs do not
    /// qualify it for these custody bounds.
    #[allow(dead_code)] // Constructed only by the non-Linux, non-Windows fallback.
    Portable,
}

impl fmt::Display for DescendantPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Owned => "owned",
            Self::Portable => "portable",
        })
    }
}

/// One captured runner result together with what its boundary could prove.
#[derive(Debug)]
pub(crate) struct CapturedOutput {
    pub(crate) output: Output,
    custody: Option<DescendantCustody>,
    policy: DescendantPolicy,
}

impl CapturedOutput {
    /// An owned boundary. `custody` is `Some` exactly when that boundary
    /// observed its own descendant set terminated.
    pub(crate) fn owned(output: Output, custody: Option<DescendantCustody>) -> Self {
        Self {
            output,
            custody,
            policy: DescendantPolicy::Owned,
        }
    }

    /// The existing portable path, which has no bounded descendant owner.
    #[allow(dead_code)] // Constructed only by the non-Linux, non-Windows fallback.
    pub(crate) fn portable(output: Output) -> Self {
        Self {
            output,
            custody: None,
            policy: DescendantPolicy::Portable,
        }
    }

    pub(crate) fn custody(&self) -> Option<DescendantCustody> {
        self.custody
    }

    /// Deliberately explicit: a caller which is not reporting a runner success
    /// (for example a compiler fingerprint probe) drops the claim by name.
    #[allow(dead_code)] // Each module copy is compiled into several binaries.
    pub(crate) fn into_output_without_custody_claim(self) -> Output {
        self.output
    }
}

/// A zero-exit runner result whose boundary could not prove descendant
/// emptiness. This is an infrastructure refusal, never a parse diagnostic.
#[derive(Debug)]
pub(crate) struct CustodyRefusal {
    policy: DescendantPolicy,
}

impl fmt::Display for CustodyRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "static runner reported success but its {} process boundary did not prove the \
             descendant set terminated; refusing success",
            self.policy
        )
    }
}

impl std::error::Error for CustodyRefusal {}

/// The single success gate for the private runner boundary.
///
/// A nonzero status keeps its existing precedence: the child failed, so no
/// success is being reported and no custody claim is required here. A zero
/// status on an owned boundary requires the positive receipt. The portable
/// path has no bounded owner to prove and is unchanged.
pub(crate) fn require_success_custody(captured: &CapturedOutput) -> Result<(), CustodyRefusal> {
    if !captured.output.status.success() || captured.custody.is_some() {
        return Ok(());
    }
    if captured.policy == DescendantPolicy::Portable {
        return Ok(());
    }
    Err(CustodyRefusal {
        policy: captured.policy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::ExitStatus;

    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt as _;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt as _;

    fn output(code: i32) -> Output {
        Output {
            status: exit_status(code),
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }

    #[cfg(windows)]
    fn exit_status(code: i32) -> ExitStatus {
        ExitStatus::from_raw(code as u32)
    }

    #[cfg(unix)]
    fn exit_status(code: i32) -> ExitStatus {
        ExitStatus::from_raw(code << 8)
    }

    #[test]
    fn test_owned_success_without_a_receipt_is_refused() {
        let captured = CapturedOutput::owned(output(0), None);
        let refusal = require_success_custody(&captured).unwrap_err();
        assert!(refusal.to_string().contains("did not prove"));
    }

    #[test]
    fn test_nonzero_status_keeps_its_precedence_without_a_receipt() {
        let captured = CapturedOutput::owned(output(7), None);
        assert!(require_success_custody(&captured).is_ok());
    }

    #[test]
    fn test_every_evidence_tier_is_a_positive_receipt() {
        for (receipt, evidence) in [
            (DescendantCustody::job_empty(), CustodyEvidence::JobEmpty),
            (
                DescendantCustody::reaped_exhausted(2),
                CustodyEvidence::ReapedExhausted,
            ),
            (
                DescendantCustody::group_terminated(),
                CustodyEvidence::GroupTerminated,
            ),
        ] {
            assert_eq!(receipt.evidence(), evidence);
            assert!(
                require_success_custody(&CapturedOutput::owned(output(0), Some(receipt))).is_ok()
            );
        }
        assert_eq!(
            DescendantCustody::reaped_exhausted(2).reaped_descendants(),
            2
        );
    }

    #[test]
    fn test_portable_boundary_makes_no_descendant_claim() {
        let captured = CapturedOutput::portable(output(0));
        assert!(captured.custody().is_none());
        assert!(require_success_custody(&captured).is_ok());
    }
}
