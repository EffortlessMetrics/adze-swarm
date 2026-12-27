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
    use std::io::Write;
    let path = temp.path().join("fake-warden.sh");
    // Another test can fork while this process has the script open for writing.
    // The script then can't start (ETXTBSY), so let a child write it instead.
    let mut writer = std::process::Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = writer.stdin.take().unwrap();
    stdin.write_all(script.as_bytes()).unwrap();
    drop(stdin);
    assert!(writer.wait().unwrap().success());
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

#[test]
fn test_observed_leader_spawn_preserves_os_error_and_source() {
    use std::error::Error;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain-data");
    std::fs::write(&plain, b"ordinary data").unwrap();
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o600)).unwrap();
    for (path, errno) in [
        (plain, libc::EACCES),
        (dir.path().join("missing"), libc::ENOENT),
    ] {
        let mut request = shell_request("unused");
        request.program = path.into_os_string();
        let failure = runner_warden::capture_observed(
            &request,
            policy(),
            Duration::from_secs(1),
            &warden_exe(),
        )
        .unwrap_err();
        assert!(
            matches!(&failure.cause, WardenError::LeaderSpawn(e) if e.raw_os_error() == Some(errno))
        );
        assert_eq!(
            failure
                .cause
                .source()
                .unwrap()
                .downcast_ref::<std::io::Error>()
                .unwrap()
                .raw_os_error(),
            Some(errno)
        );
        assert!(failure.observation.natural_status.is_none());
        assert!(failure.observation.stdout.eof && failure.observation.stderr.eof);
    }
}

#[test]
fn test_observed_overflow_retains_raw_prefixes_and_natural_status() {
    // The overflow stop races with the shell's own exit. A shell stopped first
    // has no natural status, so repeat until one run exits by itself.
    let request = shell_request(r"printf 'e\376' >&2; printf '\377ABC!'; exit 23");
    let policy = WardenPolicy {
        stdout_bytes: 4,
        ..policy()
    };
    for _ in 0..20 {
        let failure = runner_warden::capture_observed(
            &request,
            policy,
            Duration::from_secs(1),
            &warden_exe(),
        )
        .unwrap_err();
        assert!(matches!(&failure.cause, WardenError::Limit(s) if s == "stdout"));
        let observation = failure.observation;
        assert_eq!(observation.stdout.bytes, b"\xffABC");
        assert_eq!(observation.stderr.bytes, b"e\xfe");
        assert!(observation.stdout.overflow && !observation.stderr.overflow);
        assert!(observation.stdout.eof && observation.stderr.eof);
        if let Some(status) = observation.natural_status {
            assert_eq!(
                status.code(),
                Some(23),
                "a forced stop is not a natural exit"
            );
            return;
        }
    }
    panic!("no run exited before the overflow stop");
}

#[test]
fn test_observed_deadline_preserves_channels_and_does_not_report_forced_status() {
    let request = shell_request(r"printf '\377ABC!'; printf 'e\376' >&2; exec sleep 2");
    let policy = WardenPolicy {
        stdout_bytes: 5,
        total_timeout: Duration::from_millis(500),
        ..policy()
    };
    let failure =
        runner_warden::capture_observed(&request, policy, Duration::from_secs(1), &warden_exe())
            .unwrap_err();
    assert!(matches!(
        failure.cause,
        WardenError::Deadline {
            natural_status: None
        }
    ));
    let observation = failure.observation;
    assert!(observation.natural_status.is_none());
    assert_eq!(observation.stdout.bytes, b"\xffABC!");
    assert_eq!(observation.stderr.bytes, b"e\xfe");
    assert!(!observation.stdout.overflow && !observation.stderr.overflow);
}

#[test]
fn test_observed_request_executes_ordered_environment_removals() {
    let base = shell_request(
        r#"printf '%s/%s/%s' "${ADZE_WARDEN_A-unset}" "${ADZE_WARDEN_B-unset}" "${ADZE_WARDEN_C-unset}""#,
    );
    let request = WardenRequest {
        program: base.program,
        args: base.args,
        cwd: base.cwd,
        env: vec![
            ("ADZE_WARDEN_A".into(), Some("first".into())),
            ("ADZE_WARDEN_A".into(), None),
            ("ADZE_WARDEN_B".into(), None),
            ("ADZE_WARDEN_B".into(), Some("last".into())),
            ("ADZE_WARDEN_C".into(), Some("".into())),
        ],
    };
    let output =
        runner_warden::capture_observed(&request, policy(), Duration::from_secs(1), &warden_exe())
            .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"unset/last/");
    assert!(output.owned_cleanup_receipt().is_some());
}

#[test]
fn test_post_warden_drain_bounds_wait_for_terminal_eof() {
    // A finite fixture holds the terminal pipe after its parent exits. No
    // terminal or custody fact may be inferred from that parent's zero exit.
    let dir = tempfile::tempdir().unwrap();
    let helper = fake_warden(
        &dir,
        "#!/bin/sh\ncat <&3 >/dev/null\nprintf before\nsleep 2 &\nexit 0\n",
    );
    let start = Instant::now();
    let failure = runner_warden::capture_observed(
        &shell_request("unused"),
        policy(),
        Duration::from_millis(80),
        &helper,
    )
    .unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(matches!(failure.cause, WardenError::Protocol(_)));
    assert!(failure.observation.natural_status.is_none());
    assert_eq!(failure.observation.stdout.bytes, b"before");
    assert!(!failure.observation.stdout.eof);
}

#[test]
fn test_observed_request_larger_than_a_pipe_reaches_the_real_bootstrap() {
    let mut request = shell_request(r#"printf '%s' "${#1}""#);
    request
        .args
        .extend(["sh".into(), "x".repeat(96 * 1024).into()]);
    let output = capture(request, policy()).unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"98304");
}

#[test]
fn test_spawn_terminal_keeps_unknown_errno_and_refuses_contradictory_status() {
    let mut terminal = Terminal {
        kind: TerminalKind::SpawnFailed(None),
        nonce: [3; 16],
        leader_raw_status: None,
        descendants_exhausted: true,
        reaped_descendants: 0,
    };
    for errno in [None, Some(libc::EACCES), Some(libc::ENOENT)] {
        terminal.kind = TerminalKind::SpawnFailed(errno);
        let bytes = encode_terminal_for_test(&terminal);
        assert_eq!(decode_terminal(&bytes, &terminal.nonce).unwrap(), terminal);
    }
    terminal.leader_raw_status = Some(0);
    assert!(decode_terminal(&encode_terminal_for_test(&terminal), &terminal.nonce).is_err());
}

#[test]
fn test_both_capture_limits_stop_finite_writer_and_reap_descendant() {
    for channel in ["stdout", "stderr"] {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "sleep 3 & echo $! > child; printf 'e\\376' >&2; printf 'o\\377'; printf 'ABCDE' {}; sleep 3; touch finished",
            if channel == "stdout" { "" } else { ">&2" }
        );
        let mut request = shell_request(&script);
        request.cwd = Some(dir.path().into());
        let begin = Instant::now();
        let failure = runner_warden::capture_observed(
            &request,
            WardenPolicy {
                stdout_bytes: 4,
                stderr_bytes: 4,
                ..policy()
            },
            Duration::from_millis(150),
            &warden_exe(),
        )
        .unwrap_err();
        assert!(begin.elapsed() < Duration::from_secs(2));
        assert!(matches!(&failure.cause, WardenError::Limit(s) if s == channel));
        let obs = failure.observation;
        assert!(obs.natural_status.is_none());
        assert_eq!(
            obs.stdout.bytes,
            if channel == "stdout" {
                &b"o\xffAB"[..]
            } else {
                b"o\xff"
            }
        );
        assert_eq!(
            obs.stderr.bytes,
            if channel == "stderr" {
                &b"e\xfeAB"[..]
            } else {
                b"e\xfe"
            }
        );
        let terminal = obs.terminal.unwrap();
        assert!(terminal.descendants_exhausted && terminal.reaped_descendants >= 1);
        assert_eq!(
            terminal.kind,
            TerminalKind::Stopped(obs.stop_requested.unwrap())
        );
        assert_not_running(read_pid(&dir.path().join("child")));
        assert!(!dir.path().join("finished").exists());
    }
}

#[test]
fn test_requested_cancellation_before_and_after_launch_preserves_state() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let mut request = shell_request(
        "sleep 3 & echo $! > child; printf ready; touch started; wait; touch finished",
    );
    request.cwd = Some(dir.path().into());
    let flag = AtomicBool::new(true);
    let run = || {
        runner_warden::capture_cancellable(
            &request,
            policy(),
            Duration::from_millis(200),
            &warden_exe(),
            &flag,
        )
    };
    let unstarted = run().unwrap_err();
    assert!(matches!(unstarted.cause, WardenError::Cancelled));
    assert!(unstarted.observation.terminal.is_none());
    assert!(!dir.path().join("started").exists());
    flag.store(false, Ordering::Release);
    let begin = Instant::now();
    let failure = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !dir.path().join("started").exists() {
                assert!(begin.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(2));
            }
            flag.store(true, Ordering::Release);
        });
        run().unwrap_err()
    });
    assert!(begin.elapsed() < Duration::from_secs(2));
    assert!(matches!(failure.cause, WardenError::Cancelled));
    assert!(failure.observation.natural_status.is_none());
    assert_eq!(failure.observation.stdout.bytes, b"ready");
    let terminal = failure.observation.terminal.unwrap();
    assert!(terminal.descendants_exhausted && terminal.reaped_descendants >= 1);
    assert!(!dir.path().join("finished").exists());
    assert_not_running(read_pid(&dir.path().join("child")));
    assert!(
        capture(shell_request("exit 0"), policy())
            .unwrap()
            .owned_cleanup_receipt()
            .is_some()
    );
}

#[test]
fn test_drain_deadline_runs_from_leader_reap_while_warden_is_alive() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(warden_exe(), dir.path().join("real-adze")).unwrap();
    // This ordinary waiting shell keeps the two data pipes open until the real
    // warden returns. The warden must settle the leader deadline on its own.
    let relay = fake_warden(
        &dir,
        "#!/bin/sh\n\"$(dirname \"$0\")/real-adze\" \"$@\"\nexit $?\n",
    );
    let budget = Duration::from_millis(150);
    let begin = Instant::now();
    let failure = runner_warden::capture_observed(
        &shell_request("printf out; printf err >&2; exit 7"),
        policy(),
        budget,
        &relay,
    )
    .unwrap_err();
    let elapsed = begin.elapsed();
    assert!(
        elapsed >= budget && elapsed < Duration::from_secs(2),
        "{elapsed:?}"
    );
    assert!(
        matches!(failure.cause, WardenError::DrainDeadline),
        "{failure:?}"
    );
    let obs = failure.observation;
    assert_eq!(obs.natural_status.unwrap().code(), Some(7));
    assert_eq!(obs.stdout.bytes, b"out");
    assert_eq!(obs.stderr.bytes, b"err");
    let terminal = obs.terminal.unwrap();
    assert_eq!(
        terminal.kind,
        TerminalKind::Stopped(runner_warden::StopReason::DrainDeadline)
    );
    assert!(terminal.descendants_exhausted);
}

#[test]
fn test_observed_limit_survives_helper_cleanup_timeout() {
    let temp = tempfile::tempdir().unwrap();
    let helper = fake_warden(
        &temp,
        "#!/bin/sh\nprintf abcde\nprintf err >&2\nexec sleep 3\n",
    );
    let limits = WardenPolicy {
        stdout_bytes: 4,
        cleanup_timeout: Duration::from_millis(50),
        ..policy()
    };
    let failure = runner_warden::capture_observed(
        &shell_request("true"),
        limits,
        Duration::from_millis(200),
        &helper,
    )
    .unwrap_err();
    assert!(matches!(&failure.cause, WardenError::Limit(channel) if channel == "stdout"));
    let obs = failure.observation;
    assert!(matches!(
        obs.cleanup_problem,
        Some(WardenError::Protocol(_))
    ));
    assert!(obs.helper_reaped && obs.terminal.is_none() && obs.natural_status.is_none());
    assert_eq!(obs.stdout.bytes, b"abcd");
    assert_eq!(obs.stderr.bytes, b"err");
}

#[test]
fn test_observed_deadline_survives_helper_cleanup_timeout() {
    let temp = tempfile::tempdir().unwrap();
    // This helper ignores the deadline control byte and never sends a terminal.
    let helper = fake_warden(&temp, "#!/bin/sh\nprintf before\nexec sleep 5\n");
    let limits = WardenPolicy {
        total_timeout: Duration::from_millis(200),
        cleanup_timeout: Duration::from_millis(50),
        ..policy()
    };
    let failure = runner_warden::capture_observed(
        &shell_request("true"),
        limits,
        Duration::from_millis(200),
        &helper,
    )
    .unwrap_err();
    assert!(
        matches!(
            failure.cause,
            WardenError::Deadline {
                natural_status: None
            }
        ),
        "{failure:?}"
    );
    let obs = failure.observation;
    assert_eq!(
        obs.stop_requested,
        Some(runner_warden::StopReason::TotalDeadline)
    );
    assert!(matches!(
        obs.cleanup_problem,
        Some(WardenError::Protocol(_))
    ));
    assert!(obs.helper_reaped && obs.terminal.is_none() && obs.natural_status.is_none());
    assert_eq!(obs.stdout.bytes, b"before");
}

#[test]
fn test_observed_limit_survives_unsuccessful_warden_exit_after_stop() {
    let temp = tempfile::tempdir().unwrap();
    // Wait for the explicit stop request before failing cleanup.
    let helper = fake_warden(
        &temp,
        "#!/bin/sh\nprintf abcde\ndd bs=1 count=1 >/dev/null 2>/dev/null\nexit 47\n",
    );
    let failure = runner_warden::capture_observed(
        &shell_request("true"),
        WardenPolicy {
            stdout_bytes: 4,
            ..policy()
        },
        Duration::from_millis(200),
        &helper,
    )
    .unwrap_err();
    assert!(
        matches!(&failure.cause, WardenError::Limit(c) if c == "stdout"),
        "{failure:?}"
    );
    let obs = failure.observation;
    assert!(matches!(
        obs.cleanup_problem,
        Some(WardenError::WardenExit { code: Some(47) })
    ));
    assert!(obs.helper_reaped && obs.terminal.is_none());
    assert_eq!(obs.stdout.bytes, b"abcd");
}
