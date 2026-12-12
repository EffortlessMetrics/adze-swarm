//! Actual Linux descendant-warden contracts for #1066.
//!
//! The warden is the real `adze` binary re-executed through its pre-clap
//! bootstrap, so these controls prove the shipped entry point, not a
//! test-only helper. Production runner capture and cache admission are not
//! switched to this backend here.
#![cfg(target_os = "linux")]

#[path = "../src/runner_warden.rs"]
#[allow(dead_code)] // warden_entry is exercised through the real CLI binary
mod runner_warden;

use runner_warden::{
    Terminal, TerminalKind, WardenError, WardenPolicy, WardenRequest, decode_terminal,
    encode_terminal_for_test,
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

fn policy() -> WardenPolicy {
    WardenPolicy {
        stdout_bytes: 8192,
        stderr_bytes: 8192,
        total_timeout: Duration::from_secs(5),
        cleanup_timeout: Duration::from_secs(2),
    }
}

fn warden_exe() -> PathBuf {
    assert_cmd::cargo::cargo_bin!("adze").to_path_buf()
}

fn shell_request(script: &str) -> WardenRequest {
    WardenRequest {
        program: OsString::from("/bin/sh"),
        args: vec![OsString::from("-c"), OsString::from(script)],
        env: Vec::new(),
        cwd: None,
    }
}

fn capture(
    request: WardenRequest,
    policy: WardenPolicy,
) -> Result<runner_warden::WardenOutput, WardenError> {
    runner_warden::capture_with_warden(&request, policy, &warden_exe())
}

fn read_pid(path: &Path) -> u32 {
    std::fs::read_to_string(path)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn assert_not_running(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Ok(stat) => {
                let state = stat.rsplit_once(") ").unwrap().1.chars().next().unwrap();
                if matches!(state, 'Z' | 'X') {
                    return;
                }
            }
            other => panic!("cannot inspect descendant {pid}: {other:?}"),
        }
        assert!(
            Instant::now() < deadline,
            "descendant {pid} is still running"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_warden_preserves_bytes_and_natural_nonzero_status() {
    let output = capture(
        shell_request("printf 'out \\377'; printf 'err' >&2; exit 7"),
        policy(),
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"out \xff");
    assert_eq!(output.stderr, b"err");
    assert!(output.terminal.descendants_exhausted);
    assert_eq!(output.terminal.kind, TerminalKind::Natural);
    // A natural but non-clean leader exit is not a success receipt.
    assert!(output.owned_cleanup_receipt().is_none());
}

#[test]
fn test_warden_exhausts_setsid_escapee_after_leader_exit() {
    let temp = tempfile::tempdir().unwrap();
    let pid_file = temp.path().join("escapee.pid");
    let mut request = shell_request(
        "setsid sleep 30 >/dev/null 2>&1 & printf '%s' \"$!\" > \"$PID_FILE\"; printf done; exit 0",
    );
    request.env.push((
        OsString::from("PID_FILE"),
        pid_file.clone().into_os_string(),
    ));
    let started = Instant::now();
    let output = capture(request, policy()).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "warden waited for the escapee's lifetime"
    );
    assert!(output.status.success());
    assert_eq!(output.stdout, b"done");
    assert!(output.terminal.descendants_exhausted);
    assert!(
        output.terminal.reaped_descendants >= 1,
        "{:?}",
        output.terminal
    );
    // Clean leader exit + exhausted escapee yields the positive receipt.
    let receipt = output
        .owned_cleanup_receipt()
        .expect("clean exhausted custody must yield a receipt");
    assert!(receipt.reaped_descendants() >= 1);
    assert_not_running(read_pid(&pid_file));
}

#[test]
fn test_warden_exhausts_double_forked_daemon_holding_stdout() {
    let temp = tempfile::tempdir().unwrap();
    let pid_file = temp.path().join("daemon.pid");
    let mut request = shell_request(
        "setsid sh -c 'sleep 30 & printf \"%s\" \"$!\" > \"$PID_FILE\"' & while [ ! -s \"$PID_FILE\" ]; do sleep 0.01; done; printf ready; exit 0",
    );
    request.env.push((
        OsString::from("PID_FILE"),
        pid_file.clone().into_os_string(),
    ));
    let started = Instant::now();
    let output = capture(request, policy()).unwrap();
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(output.status.success());
    assert!(output.terminal.descendants_exhausted);
    assert_not_running(read_pid(&pid_file));
}

#[test]
fn test_warden_deadline_is_not_a_natural_success() {
    let limits = WardenPolicy {
        total_timeout: Duration::from_millis(600),
        cleanup_timeout: Duration::from_secs(2),
        ..policy()
    };
    let started = Instant::now();
    let error = capture(shell_request("exec sleep 30"), limits).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        matches!(
            error,
            WardenError::Deadline {
                natural_status: None
            }
        ),
        "{error:?}"
    );
}

#[test]
fn test_warden_leaves_unrelated_child_running() {
    struct ReapOnDrop(Child);
    impl Drop for ReapOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut outsider = ReapOnDrop(Command::new("sleep").arg("30").spawn().unwrap());
    let output = capture(shell_request("printf ok"), policy()).unwrap();
    assert_eq!(output.stdout, b"ok");
    assert!(
        outsider.0.try_wait().unwrap().is_none(),
        "unrelated child was terminated"
    );
}

#[test]
fn test_warden_leader_does_not_inherit_terminal_fd() {
    // Warden terminal FD is 4 in the warden process; if it leaks, the
    // leader can hold or write the custody pipe. It must be close-on-exec.
    let output = capture(
        shell_request("if [ -e /proc/self/fd/4 ]; then printf leaked; else printf clean; fi"),
        policy(),
    )
    .unwrap();
    assert_eq!(output.stdout, b"clean");
}

#[test]
fn test_terminal_frame_rejects_truncation_bad_checksum_and_wrong_nonce() {
    let terminal = Terminal {
        kind: TerminalKind::Natural,
        nonce: [7u8; 16],
        leader_raw_status: Some(7 << 8),
        descendants_exhausted: true,
        reaped_descendants: 2,
    };
    let frame = encode_terminal_for_test(&terminal);
    assert_eq!(decode_terminal(&frame, &[7u8; 16]).unwrap(), terminal);
    assert!(decode_terminal(&frame[..frame.len() - 1], &[7u8; 16]).is_err());
    let mut corrupted = frame.clone();
    corrupted[40] ^= 0xff;
    assert!(decode_terminal(&corrupted, &[7u8; 16]).is_err());
    assert!(decode_terminal(&frame, &[8u8; 16]).is_err());
    let mut trailing = frame.clone();
    trailing.push(0);
    assert!(decode_terminal(&trailing, &[7u8; 16]).is_err());
}

#[test]
fn test_pid_reuse_stale_identity_does_not_signal_current_occupant() {
    // Race window: a PID captured before exit may name a different process
    // after reuse. Signalling must bind to (pid, start_time) via pidfd, so a
    // stale start_time (the previous incarnation) must never signal the
    // process now occupying that PID, while the exact identity must.
    let mut occupant = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = occupant.id() as i32;
    let start = runner_warden::process_start_time(pid).expect("occupant start_time");
    let stale = start.wrapping_add(1);
    assert_eq!(
        runner_warden::kill_verified_process(pid, stale),
        runner_warden::VerifiedKill::IdentityMismatch,
        "stale (pre-reuse) identity must not signal current occupant"
    );
    assert!(
        occupant.try_wait().unwrap().is_none(),
        "current occupant was killed through a stale PID identity"
    );
    assert_eq!(
        runner_warden::kill_verified_process(pid, start),
        runner_warden::VerifiedKill::Signalled
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if occupant.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "pidfd-signalled occupant lived");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_recycled_leader_pgrp_does_not_classify_unrelated_group_members() {
    // A pgrp number is a bare PID: once the leader incarnation is gone it
    // can be recycled as an unrelated group's number. Custody targets must
    // therefore trust group membership only while the exact leader
    // incarnation is still alive; a stale leader identity must not pull
    // the current group members into the target set.
    use std::os::unix::process::CommandExt;
    let temp = tempfile::tempdir().unwrap();
    let pid_file = temp.path().join("sleep.pid");
    let script = format!("sleep 30 & echo $! > {}; wait", pid_file.display());
    let mut leader = Command::new("/bin/sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .unwrap();
    let leader_pid = leader.id() as i32;
    let deadline = Instant::now() + Duration::from_secs(2);
    let member_pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<i32>()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "group member did not start");
        std::thread::sleep(Duration::from_millis(10));
    };
    let real_start = runner_warden::process_start_time(leader_pid).expect("leader start_time");
    let warden_pid = std::process::id() as i32;
    let stale_leader = runner_warden::ProcIdentity {
        pid: leader_pid,
        ppid: warden_pid,
        pgrp: leader_pid,
        start_time: real_start.wrapping_add(1),
    };
    let stale_targets = runner_warden::custody_targets(warden_pid, Some(stale_leader));
    assert!(
        !stale_targets.iter().any(|t| t.pid == member_pid),
        "stale (recycled) leader identity classified unrelated group member {member_pid}: {stale_targets:?}"
    );
    let live_leader = runner_warden::ProcIdentity {
        start_time: real_start,
        ..stale_leader
    };
    let live_targets = runner_warden::custody_targets(warden_pid, Some(live_leader));
    assert!(
        live_targets.iter().any(|t| t.pid == member_pid),
        "live leader's group member {member_pid} missing from custody targets: {live_targets:?}"
    );
    // Cleanup through exact identities only.
    if let Some(start) = runner_warden::process_start_time(member_pid) {
        let _ = runner_warden::kill_verified_process(member_pid, start);
    }
    if let Some(start) = runner_warden::process_start_time(leader_pid) {
        let _ = runner_warden::kill_verified_process(leader_pid, start);
    }
    let _ = leader.wait();
}

fn fake_warden(temp: &tempfile::TempDir, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = temp.path().join("fake-warden.sh");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn test_parent_returns_promptly_when_failed_warden_escapee_holds_stdout() {
    let temp = tempfile::tempdir().unwrap();
    // The escapee inherits (and holds) the stdout pipe write end after the
    // fake warden exits non-zero, so joining the reader thread would block
    // for its whole lifetime instead of reporting the warden failure.
    let fake = fake_warden(&temp, "#!/bin/sh\nsetsid sleep 10 &\nexit 3\n");
    let started = Instant::now();
    let error =
        runner_warden::capture_with_warden(&shell_request("printf unused"), policy(), &fake)
            .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "parent blocked on a reader join after warden failure: {error:?}"
    );
    assert!(
        matches!(error, WardenError::WardenExit { code: Some(3) }),
        "{error:?}"
    );
}

#[test]
fn test_parent_bounded_window_returns_despite_escapee_holding_stdout() {
    let temp = tempfile::tempdir().unwrap();
    let fake = fake_warden(&temp, "#!/bin/sh\nsetsid sleep 10 &\nexec sleep 10\n");
    let limits = WardenPolicy {
        total_timeout: Duration::from_millis(100),
        cleanup_timeout: Duration::from_millis(100),
        ..policy()
    };
    let started = Instant::now();
    let error = runner_warden::capture_with_warden(&shell_request("printf unused"), limits, &fake)
        .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "parent exceeded its bounded window: {error:?}"
    );
    assert!(matches!(error, WardenError::Protocol(_)), "{error:?}");
}

#[test]
fn test_parent_returns_promptly_when_clean_exit_warden_escapee_holds_stdout() {
    let temp = tempfile::tempdir().unwrap();
    // A warden that exits 0 without any terminal frame has proven nothing;
    // an escapee holding its stdout pipe must not hang the parent on a
    // reader join before the missing frame is reported.
    let fake = fake_warden(&temp, "#!/bin/sh\nsetsid sleep 10 &\nexit 0\n");
    let started = Instant::now();
    let error =
        runner_warden::capture_with_warden(&shell_request("printf unused"), policy(), &fake)
            .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "parent blocked on a reader join for a clean-exit warden with no frame: {error:?}"
    );
    assert!(matches!(error, WardenError::Protocol(_)), "{error:?}");
}

#[test]
fn test_real_cli_warden_bootstrap_rejects_missing_request_fd() {
    let output = Command::new(warden_exe())
        .args(["__adze_warden_v1", "3", "4"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(
        output.status.code(),
        Some(runner_warden::WARDEN_SETUP_EXIT),
        "{output:?}"
    );
}
