//! Positive descendant-custody admission for #1066.
//!
//! These contracts separate two facts. The private `adze.static-runner`
//! framing identifies the requested operation and completed serialization; it
//! says nothing about processes the runner started, because only the parent can
//! observe those. The custody receipt is therefore parent-side evidence, and a
//! zero-exit result is reported only when that evidence exists.
//!
//! The native Windows section spawns a real fixture descendant which outlives
//! its leader, so the refused success below is a live orphan and not a
//! hypothetical status code.

#[path = "../src/runner_custody.rs"]
mod runner_custody;
#[path = "../src/runner_protocol.rs"]
mod runner_protocol;

use runner_custody::{CapturedOutput, require_success_custody};
use std::process::{ExitStatus, Output};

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

fn framed(version: u32, extra: &str, payload: &[u8]) -> Vec<u8> {
    let header = format!(
        "{{\"protocol\":\"adze.static-runner\",\"version\":{version},\
         \"operation\":\"document-json\",\"terminal\":\"output\",\
         \"payload_bytes\":{}{extra}}}\n",
        payload.len()
    );
    let mut bytes = header.into_bytes();
    bytes.extend_from_slice(payload);
    bytes
}

/// Custody is not a wire fact and the framing version does not change for it.
/// An older or extra-field response is refused instead of silently accepted.
#[test]
fn test_custody_is_parent_evidence_and_the_wire_version_is_unchanged() {
    assert_eq!(runner_protocol::PROTOCOL_VERSION, 2);
    assert_eq!(
        runner_protocol::request_token(),
        "--adze-static-runner-protocol=2"
    );

    let payload = b"{\"schema\":\"adze.document.v1\"}";
    let mut claimed = framed(2, ",\"custody\":\"empty\"", payload);
    let error = runner_protocol::unframe(&mut claimed, "document-json").unwrap_err();
    assert!(
        error.to_string().contains("typed JSON object"),
        "a child may not assert custody: {error}"
    );

    let mut older = framed(1, "", payload);
    let error = runner_protocol::unframe(&mut older, "document-json").unwrap_err();
    assert!(
        error.to_string().contains("version mismatch"),
        "an older runner must be refused, not silently accepted: {error}"
    );

    let mut current = framed(2, "", payload);
    runner_protocol::unframe(&mut current, "document-json").expect("current framing still admits");
    assert_eq!(current, payload);
}

/// A successful result needs the receipt; a failed one keeps its existing
/// status precedence and is never converted into a custody error.
#[test]
fn test_success_requires_the_receipt_and_failure_keeps_precedence() {
    let refused = require_success_custody(&CapturedOutput::owned(output(0), None))
        .expect_err("zero exit without custody must be refused");
    assert!(refused.to_string().contains("did not prove"));

    let failed = CapturedOutput::owned(output(7), None);
    require_success_custody(&failed).expect("nonzero status is not a success claim");
}

#[cfg(windows)]
#[allow(dead_code)] // Only one fixture entry point is used by this binary.
#[path = "support/windows_fixture.rs"]
mod windows_fixture;

#[cfg(windows)]
mod native {
    use super::runner_custody::{CapturedOutput, require_success_custody};
    use super::windows_fixture;
    use std::ffi::c_void;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };

    type Handle = *mut c_void;

    fn wait_pid(path: &Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(text) = std::fs::read_to_string(path)
                && let Ok(pid) = text.parse()
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "fixture did not publish {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn opened(pid: u32) -> Handle {
        // SAFETY: opens the exact fixture PID this test observed; the returned
        // handle is closed after the owned orphan is terminated.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
        assert!(!handle.is_null(), "OpenProcess failed for fixture {pid}");
        handle
    }

    /// The negative case: a runner child spawns a descendant, exits zero, and
    /// the descendant survives. Reporting that as a successful parse would
    /// leak a process which can still hold pipes or writable state, so the
    /// success is refused.
    #[test]
    fn test_surviving_descendant_refuses_the_success_report() {
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("orphan.pid");
        let output = Command::new(windows_fixture::fixture_exe())
            .arg("descendant")
            .arg(&pid_file)
            .args(["closed", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("fixture leader must run");
        assert!(output.status.success(), "{output:?}");

        let orphan = opened(wait_pid(&pid_file));
        // SAFETY: the handle owns a live process object for this test.
        let observed = unsafe { WaitForSingleObject(orphan, 0) };
        assert_eq!(
            observed, WAIT_TIMEOUT,
            "fixture descendant did not outlive its leader"
        );

        // The plain completed result carries no parent-side proof, so its zero
        // exit cannot be reported as success.
        let refusal = require_success_custody(&CapturedOutput::owned(output, None))
            .expect_err("a live descendant must refuse the success report");
        assert!(refusal.to_string().contains("did not prove"), "{refusal}");

        // This test owns the orphan it created.
        // SAFETY: the handle is still valid and names only this fixture process.
        assert_ne!(unsafe { TerminateProcess(orphan, 1) }, 0);
        // SAFETY: bounded wait for the process this test just terminated.
        assert_ne!(unsafe { WaitForSingleObject(orphan, 5000) }, WAIT_TIMEOUT);
        // SAFETY: the handle was created by OpenProcess above and is not reused.
        assert_ne!(unsafe { CloseHandle(orphan) }, 0);
    }
}
