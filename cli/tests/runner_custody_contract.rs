//! Positive descendant-custody admission for #1066.
//!
//! These contracts separate two facts. The private `adze.static-runner`
//! framing identifies the requested operation and completed serialization; it
//! says nothing about processes the runner started, because only the parent can
//! observe those. The custody receipt is therefore parent-side evidence, and a
//! zero-exit result is reported only when that evidence exists.
//!
//! The required Windows process target covers a live orphan and verifies
//! active job accounting against actual native child processes.

#[cfg(target_os = "linux")]
#[path = "../src/runner_warden.rs"]
#[allow(dead_code)] // The real bootstrap is the Cargo-built CLI.
mod runner_warden;
#[cfg(windows)]
#[path = "../src/runner_windows.rs"]
#[allow(dead_code)] // Only the job capture is exercised by this binary.
mod runner_windows;
#[cfg(windows)]
#[path = "../src/runner_windows_handles.rs"]
#[allow(dead_code)]
mod runner_windows_handles;
#[cfg(windows)]
#[path = "../src/runner_windows_request.rs"]
#[allow(dead_code)]
mod runner_windows_request;

#[path = "../src/runner_custody.rs"]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Native jobs are tested separately.
mod runner_custody;
#[cfg(not(windows))]
#[path = "../src/runner_job_snapshot.rs"]
mod runner_job_snapshot;
#[path = "../src/runner_protocol.rs"]
mod runner_protocol;

use runner_custody::CapturedOutput;
#[cfg(not(windows))]
use runner_job_snapshot::JobCounts;
#[cfg(windows)]
use runner_windows_handles::job_snapshot::JobCounts;
use std::process::{ExitStatus, Output};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt as _;
#[cfg(windows)]
use std::os::windows::process::ExitStatusExt as _;

#[test]
fn test_job_list_uses_only_confirmed_members_after_natural_exit() {
    use std::time::{Duration, Instant};
    let before = JobCounts {
        active: 3,
        total: 6,
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    let unchanged = before.confirmed_len(3, 3, deadline, || panic!("unchanged list"));
    assert_eq!(unchanged.unwrap(), 3);
    for active in [2, 1, 0] {
        let len = before.confirmed_len(active, active, deadline, || {
            Ok(JobCounts { active, total: 6 })
        });
        assert_eq!(len.unwrap(), active as usize);
    }
}

#[test]
fn test_job_list_rejects_partial_or_contradictory_counts() {
    use std::time::{Duration, Instant};
    let before = JobCounts {
        active: 3,
        total: 6,
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    for (assigned, listed, active, total) in [
        (3, 2, 2, 6), // truncated list
        (2, 3, 3, 6), // more IDs than assigned
        (4, 4, 4, 7), // growth beyond the allocated extent
        (1, 1, 1, 7), // new assignment concealed by exits
        (1, 1, 1, 5), // contradictory lifetime count
        (1, 1, 2, 6), // an unaccounted member
        (2, 2, 1, 6), // still changing
        (0, 0, 0, 7), // zero active cannot excuse a new assignment
    ] {
        let length = before.confirmed_len(assigned, listed, deadline, || {
            Ok(JobCounts { active, total })
        });
        assert!(length.is_err(), "{assigned}/{listed} then {active}/{total}");
    }
}

#[test]
fn test_job_list_keeps_the_cleanup_deadline_and_observation_errors() {
    use std::io;
    use std::time::{Duration, Instant};
    let before = JobCounts {
        active: 1,
        total: 2,
    };
    let expired = before.confirmed_len(0, 0, Instant::now(), || {
        panic!("expired observation must not refresh")
    });
    assert_eq!(expired.unwrap_err().kind(), io::ErrorKind::TimedOut);
    let deadline = Instant::now() + Duration::from_secs(1);
    let unavailable = before.confirmed_len(0, 0, deadline, || {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    });
    assert_eq!(
        unavailable.unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

/// Windows can count an exiting process that it no longer lists.
#[test]
fn test_job_list_is_read_again_while_a_process_is_exiting() {
    use std::time::{Duration, Instant};
    let first = JobCounts {
        active: 1,
        total: 2,
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let gone = JobCounts {
        active: 0,
        total: 2,
    };
    // The exact counts of a failed Windows run: assigned 1, listed 0.
    let mut refreshes = 0;
    let settled = first.until_settled(
        deadline,
        || {
            refreshes += 1;
            Ok(if refreshes < 3 { first } else { gone })
        },
        |counts| match counts.active {
            0 => Ok(0),
            _ => counts.confirmed_len(1, 0, deadline, || panic!("incomplete list")),
        },
    );
    assert_eq!(settled.unwrap(), 0);
    assert_eq!(refreshes, 3);

    // A second exit while a shorter list is being confirmed.
    let first = JobCounts {
        active: 3,
        total: 3,
    };
    let last = JobCounts {
        active: 1,
        total: 3,
    };
    let settled = first.until_settled(
        deadline,
        || Ok(last),
        |counts| {
            let listed = counts.active.min(2);
            counts.confirmed_len(listed, listed, deadline, || Ok(last))
        },
    );
    assert_eq!(settled.unwrap(), 1);
}

#[test]
fn test_job_list_is_not_read_again_after_other_changes() {
    use std::io;
    use std::time::{Duration, Instant};
    let first = JobCounts {
        active: 2,
        total: 2,
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    // A new assignment, a growing job and a contradictory total.
    for (active, total) in [(2, 3), (3, 2), (1, 1)] {
        let mut lists = 0;
        let refused = first.until_settled(
            deadline,
            || Ok(JobCounts { active, total }),
            |counts| {
                lists += 1;
                counts.confirmed_len(2, 1, deadline, || panic!("incomplete list"))
            },
        );
        assert!(refused.is_err(), "{active}/{total}");
        assert_eq!(lists, 1, "{active}/{total}");
    }
    // More IDs than assigned processes is never a process on its way out.
    let contradiction = first.until_settled(
        deadline,
        || panic!("contradictory list"),
        |counts| counts.confirmed_len(1, 2, deadline, || panic!("contradictory list")),
    );
    assert!(contradiction.is_err());
    // A list that stays incomplete fails when the cleanup time is over.
    let short = Instant::now() + Duration::from_millis(50);
    let expired = first.until_settled(
        short,
        || Ok(first),
        |counts| counts.confirmed_len(2, 1, short, || panic!("incomplete list")),
    );
    let expired = expired.unwrap_err();
    assert_eq!(expired.kind(), io::ErrorKind::TimedOut);
    assert!(expired.to_string().contains("assigned 2, listed 1"));
    // A reading that arrives after the deadline comes too late, even if the
    // job is then empty.
    let short = Instant::now() + Duration::from_millis(50);
    let mut lists = 0;
    let late = first.until_settled(
        short,
        || {
            std::thread::sleep(short.saturating_duration_since(Instant::now()));
            Ok(JobCounts {
                active: 0,
                total: 2,
            })
        },
        |counts| {
            lists += 1;
            match counts.active {
                0 => Ok(0),
                _ => counts.confirmed_len(2, 1, short, || panic!("incomplete list")),
            }
        },
    );
    assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(lists, 1);
}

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

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn test_success_requires_the_receipt_and_failure_keeps_precedence() {
    assert!(!CapturedOutput::unverified(output(0)).left_no_process());
    let refused = CapturedOutput::unverified(output(0))
        .into_runner_output()
        .expect_err("zero exit without custody must be refused");
    assert!(refused.to_string().contains("did not prove"));

    let failed = CapturedOutput::unverified(output(7))
        .into_runner_output()
        .expect("nonzero status is not a success claim");
    assert_eq!(failed.status.code(), Some(7));
}

#[cfg(not(any(windows, target_os = "linux")))]
#[test]
fn test_portable_boundary_makes_no_descendant_claim() {
    let captured = CapturedOutput::unverified(output(0));
    assert!(captured.custody().is_none());
    assert!(!captured.left_no_process());
    assert!(captured.into_runner_output().unwrap().status.success());
}

#[cfg(target_os = "linux")]
#[test]
fn test_only_the_verified_warden_receipt_can_admit_a_success() {
    use runner_warden::{WardenPolicy, WardenRequest, capture_with_warden};
    use std::time::Duration;
    let request = WardenRequest {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            "sleep 5 </dev/null >/dev/null 2>&1 & printf done".into(),
        ],
        env: vec![],
        cwd: None,
    };
    let policy = WardenPolicy {
        stdout_bytes: 128,
        stderr_bytes: 128,
        total_timeout: Duration::from_secs(3),
        cleanup_timeout: Duration::from_secs(2),
    };
    let mut captured = capture_with_warden(
        &request,
        policy,
        std::path::Path::new(env!("CARGO_BIN_EXE_adze")),
    )
    .unwrap();
    assert!(captured.status.success() && captured.terminal.descendants_exhausted);
    assert!(
        captured
            .owned_cleanup_receipt()
            .unwrap()
            .reaped_descendants()
            >= 1
    );
    // A real terminal with the receipt removed cannot grant admission.
    captured.discard_receipt_for_test();
    let refused = CapturedOutput::from_warden(captured);
    assert!(refused.custody().is_none());
    assert!(
        refused
            .into_runner_output()
            .unwrap_err()
            .to_string()
            .contains("did not prove")
    );

    let captured = capture_with_warden(
        &request,
        policy,
        std::path::Path::new(env!("CARGO_BIN_EXE_adze")),
    )
    .unwrap();
    let admitted = CapturedOutput::from_warden(captured);
    assert!(
        matches!(admitted.custody(), Some(runner_custody::CustodyEvidence::ReapedExhausted { reaped }) if reaped >= 1)
    );
    let bytes = admitted.into_runner_output().unwrap();
    assert_eq!(bytes.stdout, b"done");
    let discarded = CapturedOutput::unverified(bytes).into_output_without_custody_claim();
    assert_eq!(discarded.stdout, b"done");
}

#[cfg(target_os = "linux")]
#[test]
fn test_capture_failure_keeps_natural_exit_and_only_a_bounded_stderr_excerpt() {
    let mut observation = runner_warden::WardenObservation {
        natural_status: Some(exit_status(37)),
        ..Default::default()
    };
    observation.stdout.bytes = b"incomplete projection".to_vec();
    observation.stderr.bytes = vec![b'x'; 4096];
    observation
        .stderr
        .bytes
        .extend_from_slice(b"private suffix");
    let text = observation.to_string();
    assert!(text.contains("exit status: 37"));
    assert!(text.contains(&"x".repeat(4096)));
    assert!(!text.contains("private suffix"));
    assert!(!text.contains("incomplete projection"));
    assert!(observation.stderr.bytes.ends_with(b"private suffix"));
}

#[cfg(target_os = "linux")]
#[test]
fn test_capture_failure_limits_stderr_by_bytes_before_lossy_decoding() {
    let mut observation = runner_warden::WardenObservation::default();
    let prefix = "static runner capture failed";
    assert_eq!(observation.to_string(), prefix);

    for (bytes, expected) in [
        (b"short".to_vec(), "short".to_owned()),
        (vec![0xff], "\u{fffd}".to_owned()),
        (vec![b'x'; 4096], "x".repeat(4096)),
        (
            format!("{}éprivate", "x".repeat(4095)).into_bytes(),
            format!("{}\u{fffd}", "x".repeat(4095)),
        ),
    ] {
        observation.stderr.bytes.clone_from(&bytes);
        assert_eq!(
            observation.to_string(),
            format!("{prefix}, captured stderr: {expected}")
        );
        assert_eq!(observation.stderr.bytes, bytes);
    }
}
