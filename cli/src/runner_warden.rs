//! Dedicated Linux descendant warden for #1066 (bounded slice).
//!
//! A fresh `adze` process is re-executed through [`bootstrap_if_requested`]
//! before clap parsing. That warden becomes a child subreaper
//! (`PR_SET_CHILD_SUBREAPER`), spawns exactly one leader in its own process
//! group, and after the leader exits it kills the leader's group plus every
//! descendant adopted through subreaping, reaps with `__WALL` until `ECHILD`,
//! and verifies exhaustion by two consecutive empty checks. Positive custody
//! requires all of: exactly one valid terminal frame on the dedicated
//! terminal FD, EOF after that frame, and a clean (zero) warden exit. Any
//! missing, truncated, contradictory or non-exhausted evidence is an error,
//! never a success and never a positive cache-cleanup receipt.
//!
//! PID-reuse hardening: a bare PID is never signalled. Every custody kill
//! binds to a `(pid, start_time)` identity read from `/proc/<pid>/stat`,
//! opens a `pidfd` for that incarnation, re-verifies the start time, and
//! only then sends `SIGKILL` through `pidfd_send_signal`. A PID recycled
//! between scan and kill therefore names a different start time, and a
//! pidfd for a dead incarnation yields `ESRCH` instead of signalling the
//! new occupant. There is no `kill(pid)`/`kill(-pgid)` fallback.
//!
//! Fallback (fail-closed): where `pidfd_open`/`pidfd_send_signal` is
//! unavailable (`ENOSYS`/`EINVAL`, pre-5.3 kernel or seccomp), the warden
//! marks custody degraded, never claims descendant exhaustion, and the
//! parent returns an error (`NotExhausted`/`Failed`). It does not fall
//! back to raw-PID signalling.
//!
//! This backend is wired into the production static-runner capture path
//! only behind the explicit `ADZE_RUNNER_CUSTODY=warden` custody path in
//! `run_static_parse_runner`; the default Linux path keeps
//! `runner_process` custody and cache admission stays disabled. On
//! non-Linux platforms the same entry points return
//! [`WardenError::Unsupported`]; Windows keeps its own
//! job-object custody in `runner_windows`.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

#[cfg(target_os = "linux")]
use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::FromRawFd;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::process::{CommandExt, ExitStatusExt};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::time::Instant;

/// Environment variable selecting the explicit warden custody path.
pub(crate) const CUSTODY_ENV: &str = "ADZE_RUNNER_CUSTODY";
/// Value of [`CUSTODY_ENV`] that selects warden custody.
pub(crate) const CUSTODY_WARDEN: &str = "warden";

/// Resolve the explicit custody path. Unset keeps the default custody;
/// only `warden` selects this backend; any other value fails closed
/// instead of silently falling back to weaker custody.
pub(crate) fn custody_path(value: Option<&str>) -> Result<bool, WardenError> {
    match value {
        None => Ok(false),
        Some(CUSTODY_WARDEN) => Ok(true),
        Some(other) => Err(WardenError::Setup(format!(
            "unknown {CUSTODY_ENV} custody path `{other}`"
        ))),
    }
}

/// First argument selecting warden mode in a fresh `adze` process.
pub(crate) const WARDEN_MODE: &str = "__adze_warden_v1";
/// Exit code used when no trustworthy terminal frame can be produced.
pub(crate) const WARDEN_SETUP_EXIT: i32 = 70;

const FRAME_BYTES: usize = 72;
const FRAME_MAGIC: &[u8; 8] = b"ADZWT001";
const FRAME_VERSION: u32 = 1;
const REQUEST_MAGIC: &[u8; 8] = b"ADZWL001";
const REQUEST_VERSION: u32 = 1;
const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const KIND_NATURAL: u32 = 1;
const KIND_DEADLINE: u32 = 2;
const KIND_FAILED: u32 = 3;
const KIND_SPAWN_FAILED: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WardenPolicy {
    pub(crate) stdout_bytes: usize,
    pub(crate) stderr_bytes: usize,
    pub(crate) total_timeout: Duration,
    pub(crate) cleanup_timeout: Duration,
}

/// Explicit leader request. `Command` cannot be introspected losslessly, so
/// the warden boundary owns this representation, mirroring the Windows
/// bootstrap request. Environment is inherited plus these ordered sets; the
/// warden mode arguments and nonce never reach the leader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WardenRequest {
    pub(crate) program: OsString,
    pub(crate) args: Vec<OsString>,
    pub(crate) env: Vec<(OsString, OsString)>,
    pub(crate) cwd: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalKind {
    Natural,
    Deadline,
    Failed,
    SpawnFailed,
}

/// The single terminal fact a warden may report. `leader_raw_status` is the
/// raw wait status of the leader only; a status produced by our own kill
/// after the total deadline is reported under `Deadline`, not `Natural`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Terminal {
    pub(crate) kind: TerminalKind,
    pub(crate) nonce: [u8; 16],
    pub(crate) leader_raw_status: Option<i32>,
    pub(crate) descendants_exhausted: bool,
    pub(crate) reaped_descendants: u32,
}

/// Positive custody receipt for owned descendant cleanup.
///
/// Constructed only by the warden capture path when every custody fact
/// holds at once; there is no other constructor. A deadline, a failed or
/// spawn-failed terminal, missing EOF, a non-clean warden or leader exit,
/// or unverified descendant exhaustion never yields a receipt, so callers
/// must not treat those outcomes as a success/cleanup receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnedCleanupReceipt {
    nonce: [u8; 16],
    reaped_descendants: u32,
}

impl OwnedCleanupReceipt {
    /// Mint a receipt iff `terminal` is natural with a present leader
    /// status, the terminal frame was followed by EOF (`frame_eof`), both
    /// the warden and the leader exited cleanly, and descendants are
    /// verified exhausted. Any other combination returns `None`.
    pub(crate) fn from_custody(
        terminal: &Terminal,
        frame_eof: bool,
        warden_clean: bool,
        leader_clean: bool,
    ) -> Option<Self> {
        if terminal.kind != TerminalKind::Natural
            || !terminal.descendants_exhausted
            || terminal.leader_raw_status.is_none()
            || !frame_eof
            || !warden_clean
            || !leader_clean
        {
            return None;
        }
        Some(Self {
            nonce: terminal.nonce,
            reaped_descendants: terminal.reaped_descendants,
        })
    }

    pub(crate) fn reaped_descendants(&self) -> u32 {
        self.reaped_descendants
    }
}

#[derive(Debug)]
pub(crate) struct WardenOutput {
    pub(crate) status: ExitStatus,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) terminal: Terminal,
    pub(crate) receipt: Option<OwnedCleanupReceipt>,
}

impl WardenOutput {
    /// Positive cleanup receipt, present only under the custody facts
    /// documented on [`OwnedCleanupReceipt`].
    pub(crate) fn owned_cleanup_receipt(&self) -> Option<&OwnedCleanupReceipt> {
        self.receipt.as_ref()
    }
}

#[derive(Debug)]
pub(crate) enum WardenError {
    Unsupported,
    Setup(String),
    Spawn(io::Error),
    Protocol(String),
    Limit(String),
    Deadline { natural_status: Option<ExitStatus> },
    NotExhausted,
    WardenExit { code: Option<i32> },
}

impl fmt::Display for WardenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => {
                f.write_str("descendant warden custody is only available on Linux")
            }
            Self::Setup(message) => write!(f, "warden setup failed: {message}"),
            Self::Spawn(error) => write!(f, "warden could not start: {error}"),
            Self::Protocol(message) => write!(f, "warden terminal protocol failed: {message}"),
            Self::Limit(channel) => write!(f, "warden {channel} exceeded its capture limit"),
            Self::Deadline { .. } => {
                f.write_str("leader exceeded its absolute deadline under warden custody")
            }
            Self::NotExhausted => f.write_str("warden could not verify descendant exhaustion"),
            Self::WardenExit { code } => {
                write!(f, "warden did not exit cleanly (code {code:?})")
            }
        }
    }
}

impl std::error::Error for WardenError {}

fn invalid(message: &str) -> WardenError {
    WardenError::Protocol(message.to_string())
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn encode_terminal(terminal: &Terminal) -> [u8; FRAME_BYTES] {
    let mut frame = [0u8; FRAME_BYTES];
    frame[0..8].copy_from_slice(FRAME_MAGIC);
    frame[8..12].copy_from_slice(&FRAME_VERSION.to_le_bytes());
    frame[12..16].copy_from_slice(
        &match terminal.kind {
            TerminalKind::Natural => KIND_NATURAL,
            TerminalKind::Deadline => KIND_DEADLINE,
            TerminalKind::Failed => KIND_FAILED,
            TerminalKind::SpawnFailed => KIND_SPAWN_FAILED,
        }
        .to_le_bytes(),
    );
    frame[16..32].copy_from_slice(&terminal.nonce);
    frame[32..36].copy_from_slice(&terminal.leader_raw_status.unwrap_or(0).to_le_bytes());
    frame[36..40].copy_from_slice(&u32::from(terminal.leader_raw_status.is_some()).to_le_bytes());
    frame[40..44].copy_from_slice(&u32::from(terminal.descendants_exhausted).to_le_bytes());
    frame[44..48].copy_from_slice(&terminal.reaped_descendants.to_le_bytes());
    let sum = checksum(&frame[..68]);
    frame[68..72].copy_from_slice(&sum.to_le_bytes());
    frame
}

/// Test-visible alias so integration contracts exercise the exact codec.
pub(crate) fn encode_terminal_for_test(terminal: &Terminal) -> Vec<u8> {
    encode_terminal(terminal).to_vec()
}

/// Decode exactly one terminal frame. Truncation, trailing bytes, an unknown
/// kind, a nonce mismatch or a checksum mismatch are all protocol failures.
pub(crate) fn decode_terminal(
    bytes: &[u8],
    expected_nonce: &[u8; 16],
) -> Result<Terminal, WardenError> {
    if bytes.len() != FRAME_BYTES {
        return Err(invalid(
            "terminal frame must be exactly one fixed-size frame",
        ));
    }
    if &bytes[0..8] != FRAME_MAGIC {
        return Err(invalid("terminal frame magic mismatch"));
    }
    if u32::from_le_bytes(bytes[8..12].try_into().expect("version")) != FRAME_VERSION {
        return Err(invalid("terminal frame version mismatch"));
    }
    if checksum(&bytes[..68]) != u32::from_le_bytes(bytes[68..72].try_into().expect("checksum")) {
        return Err(invalid("terminal frame checksum mismatch"));
    }
    if bytes[48..68].iter().any(|byte| *byte != 0) {
        return Err(invalid("terminal frame reserved bytes are nonzero"));
    }
    let nonce: [u8; 16] = bytes[16..32].try_into().expect("nonce");
    if &nonce != expected_nonce {
        return Err(invalid("terminal frame nonce mismatch"));
    }
    let kind = match u32::from_le_bytes(bytes[12..16].try_into().expect("kind")) {
        KIND_NATURAL => TerminalKind::Natural,
        KIND_DEADLINE => TerminalKind::Deadline,
        KIND_FAILED => TerminalKind::Failed,
        KIND_SPAWN_FAILED => TerminalKind::SpawnFailed,
        _ => return Err(invalid("terminal frame kind is unknown")),
    };
    let has_status = match u32::from_le_bytes(bytes[36..40].try_into().expect("has status")) {
        0 => false,
        1 => true,
        _ => return Err(invalid("terminal frame status flag is invalid")),
    };
    let exhausted = match u32::from_le_bytes(bytes[40..44].try_into().expect("exhausted")) {
        0 => false,
        1 => true,
        _ => return Err(invalid("terminal frame exhaustion flag is invalid")),
    };
    Ok(Terminal {
        kind,
        nonce,
        leader_raw_status: has_status
            .then(|| i32::from_le_bytes(bytes[32..36].try_into().expect("leader status"))),
        descendants_exhausted: exhausted,
        reaped_descendants: u32::from_le_bytes(bytes[44..48].try_into().expect("reaped count")),
    })
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn capture_with_warden(
    _request: &WardenRequest,
    _policy: WardenPolicy,
    _warden_exe: &Path,
) -> Result<WardenOutput, WardenError> {
    Err(WardenError::Unsupported)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn bootstrap_if_requested() -> Option<Result<i32, WardenError>> {
    None
}

#[cfg(target_os = "linux")]
struct RequestCodec {
    request: WardenRequest,
    nonce: [u8; 16],
    total_timeout: Duration,
    cleanup_timeout: Duration,
}

#[cfg(target_os = "linux")]
fn encode_request(
    request: &WardenRequest,
    nonce: &[u8; 16],
    policy: WardenPolicy,
) -> Result<Vec<u8>, WardenError> {
    fn put_string(out: &mut Vec<u8>, value: &OsStr) -> Result<(), WardenError> {
        let bytes = value.as_bytes();
        if bytes.contains(&0) {
            return Err(invalid("request strings cannot contain NUL"));
        }
        let len = u32::try_from(bytes.len()).map_err(|_| invalid("request string overflow"))?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(bytes);
        if out.len() > MAX_REQUEST_BYTES {
            return Err(invalid("request exceeds its byte limit"));
        }
        Ok(())
    }
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(REQUEST_MAGIC);
    out.extend_from_slice(&REQUEST_VERSION.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&policy.total_timeout.as_millis().to_le_bytes());
    out.extend_from_slice(&policy.cleanup_timeout.as_millis().to_le_bytes());
    put_string(&mut out, request.program.as_os_str())?;
    out.extend_from_slice(
        &u32::try_from(request.args.len())
            .map_err(|_| invalid("request count overflow"))?
            .to_le_bytes(),
    );
    for arg in &request.args {
        put_string(&mut out, arg)?;
    }
    out.extend_from_slice(
        &u32::try_from(request.env.len())
            .map_err(|_| invalid("request count overflow"))?
            .to_le_bytes(),
    );
    for (key, value) in &request.env {
        put_string(&mut out, key)?;
        put_string(&mut out, value)?;
    }
    out.extend_from_slice(&u32::from(request.cwd.is_some()).to_le_bytes());
    if let Some(cwd) = &request.cwd {
        put_string(&mut out, cwd.as_os_str())?;
    }
    let len = u32::try_from(out.len()).map_err(|_| invalid("request size overflow"))?;
    out[12..16].copy_from_slice(&len.to_le_bytes());
    Ok(out)
}

#[cfg(target_os = "linux")]
fn decode_request(bytes: &[u8]) -> Result<RequestCodec, WardenError> {
    struct Reader<'a> {
        bytes: &'a [u8],
        offset: usize,
    }
    impl Reader<'_> {
        fn take(&mut self, count: usize) -> Result<&[u8], WardenError> {
            let end = self
                .offset
                .checked_add(count)
                .ok_or_else(|| invalid("request extent overflow"))?;
            let value = self
                .bytes
                .get(self.offset..end)
                .ok_or_else(|| invalid("truncated request"))?;
            self.offset = end;
            Ok(value)
        }
        fn number(&mut self) -> Result<u32, WardenError> {
            Ok(u32::from_le_bytes(
                self.take(4)?.try_into().expect("number"),
            ))
        }
        fn string(&mut self) -> Result<OsString, WardenError> {
            let len = self.number()? as usize;
            let data = self.take(len)?;
            if data.contains(&0) {
                return Err(invalid("request strings cannot contain NUL"));
            }
            Ok(OsStr::from_bytes(data).to_os_string())
        }
    }
    if bytes.len() < 16 || &bytes[0..8] != REQUEST_MAGIC {
        return Err(invalid("request magic mismatch"));
    }
    if u32::from_le_bytes(bytes[8..12].try_into().expect("version")) != REQUEST_VERSION {
        return Err(invalid("request version mismatch"));
    }
    if u32::from_le_bytes(bytes[12..16].try_into().expect("length")) as usize != bytes.len() {
        return Err(invalid("request extent mismatch"));
    }
    let mut reader = Reader { bytes, offset: 16 };
    let nonce: [u8; 16] = reader.take(16)?.try_into().expect("nonce");
    let total_ms = u128::from_le_bytes(reader.take(16)?.try_into().expect("total"));
    let cleanup_ms = u128::from_le_bytes(reader.take(16)?.try_into().expect("cleanup"));
    let program = reader.string()?;
    let argc = reader.number()? as usize;
    if argc > (bytes.len() - reader.offset) / 4 {
        return Err(invalid("request argument count exceeds extent"));
    }
    let mut args = Vec::new();
    for _ in 0..argc {
        args.push(reader.string()?);
    }
    let envc = reader.number()? as usize;
    if envc > (bytes.len() - reader.offset) / 8 {
        return Err(invalid("request environment count exceeds extent"));
    }
    let mut env = Vec::new();
    for _ in 0..envc {
        env.push((reader.string()?, reader.string()?));
    }
    let cwd = match reader.number()? {
        0 => None,
        1 => Some(PathBuf::from(reader.string()?)),
        _ => return Err(invalid("request cwd flag is invalid")),
    };
    if reader.offset != bytes.len() {
        return Err(invalid("trailing request bytes"));
    }
    Ok(RequestCodec {
        request: WardenRequest {
            program,
            args,
            env,
            cwd,
        },
        nonce,
        total_timeout: Duration::from_millis(
            u64::try_from(total_ms).map_err(|_| invalid("request deadline overflow"))?,
        ),
        cleanup_timeout: Duration::from_millis(
            u64::try_from(cleanup_ms).map_err(|_| invalid("request deadline overflow"))?,
        ),
    })
}

/// One process incarnation. `start_time` is field 22 of
/// `/proc/<pid>/stat` (clock ticks since boot); `(pid, start_time)` is
/// unique for the boot lifetime even when the PID number is recycled.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProcIdentity {
    pub(crate) pid: i32,
    pub(crate) ppid: i32,
    pub(crate) pgrp: i32,
    pub(crate) start_time: u64,
}

#[cfg(target_os = "linux")]
fn parse_proc_stat(pid: i32, stat: &str) -> Option<ProcIdentity> {
    let (_, rest) = stat.rsplit_once(") ")?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // fields[0]=state(3), [1]=ppid(4), [2]=pgrp(5), [19]=starttime(22).
    Some(ProcIdentity {
        pid,
        ppid: fields.get(1)?.parse().ok()?,
        pgrp: fields.get(2)?.parse().ok()?,
        start_time: fields.get(19)?.parse().ok()?,
    })
}

#[cfg(target_os = "linux")]
fn proc_identity(pid: i32) -> Option<ProcIdentity> {
    parse_proc_stat(
        pid,
        &std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?,
    )
}

/// Start time of the current occupant of `pid`, for identity binding.
#[cfg(target_os = "linux")]
pub(crate) fn process_start_time(pid: i32) -> Option<u64> {
    proc_identity(pid).map(|identity| identity.start_time)
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VerifiedKill {
    Signalled,
    AlreadyGone,
    IdentityMismatch,
    Unsupported,
    Failed,
}

#[cfg(target_os = "linux")]
struct Pidfd(std::ffi::c_int);

#[cfg(target_os = "linux")]
impl Pidfd {
    fn open(pid: i32) -> Result<Self, VerifiedKill> {
        // SAFETY: scalar syscall; a negative return reports errno.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if fd < 0 {
            return Err(match io::Error::last_os_error().raw_os_error() {
                Some(code) if code == libc::ENOSYS || code == libc::EINVAL => {
                    VerifiedKill::Unsupported
                }
                Some(code) if code == libc::ESRCH => VerifiedKill::AlreadyGone,
                _ => VerifiedKill::Failed,
            });
        }
        Ok(Self(fd as std::ffi::c_int))
    }

    fn kill(&self) -> Result<(), VerifiedKill> {
        // SAFETY: pidfd refers to the pinned incarnation; null info is valid.
        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0,
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0u32,
            )
        };
        if result == 0 {
            return Ok(());
        }
        Err(match io::Error::last_os_error().raw_os_error() {
            Some(code) if code == libc::ESRCH => VerifiedKill::AlreadyGone,
            Some(code) if code == libc::ENOSYS || code == libc::EINVAL => VerifiedKill::Unsupported,
            _ => VerifiedKill::Failed,
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for Pidfd {
    fn drop(&mut self) {
        // SAFETY: this pidfd is owned exactly once.
        unsafe { libc::close(self.0) };
    }
}

/// Signal exactly the incarnation named by `(pid, expected_start_time)`.
/// Never signals by bare PID: the identity is checked, a pidfd is opened
/// for that incarnation, the identity is re-checked after the open (the
/// PID may have been recycled in between), and only the pidfd is used.
#[cfg(target_os = "linux")]
pub(crate) fn kill_verified_process(pid: i32, expected_start_time: u64) -> VerifiedKill {
    let Some(identity) = proc_identity(pid) else {
        return VerifiedKill::AlreadyGone;
    };
    if identity.start_time != expected_start_time {
        return VerifiedKill::IdentityMismatch;
    }
    let pidfd = match Pidfd::open(pid) {
        Ok(pidfd) => pidfd,
        Err(outcome) => return outcome,
    };
    match proc_identity(pid) {
        Some(current) if current.start_time == expected_start_time => {}
        Some(_) => return VerifiedKill::IdentityMismatch,
        None => return VerifiedKill::AlreadyGone,
    }
    match pidfd.kill() {
        Ok(()) => VerifiedKill::Signalled,
        Err(outcome) => outcome,
    }
}

#[cfg(target_os = "linux")]
fn adopted_children(warden_pid: i32) -> Vec<i32> {
    scan_identities(Some(warden_pid), None)
        .into_iter()
        .map(|identity| identity.pid)
        .collect()
}

/// All custody targets: adopted children of the warden plus any process
/// still in the leader's process group, each with its verified identity.
#[cfg(target_os = "linux")]
fn scan_identities(warden_pid: Option<i32>, leader_pgrp: Option<i32>) -> Vec<ProcIdentity> {
    let mut targets = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return targets;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|text| text.parse::<i32>().ok())
        else {
            continue;
        };
        if Some(pid) == warden_pid {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(identity) = parse_proc_stat(pid, &stat) else {
            continue;
        };
        let adopted = warden_pid == Some(identity.ppid);
        let in_leader_group = leader_pgrp == Some(identity.pgrp);
        if adopted || in_leader_group {
            targets.push(identity);
        }
    }
    targets
}

/// Custody scan targets for `leader`. Process-group membership is only
/// trusted while the leader incarnation that created the group is still
/// the current occupant of its PID: after that leader is reaped, its PID
/// (and therefore its pgrp number) can be recycled by an unrelated group,
/// and a bare-pgrp scan would classify that group's members — with fresh,
/// individually valid identities — as custody targets. Once the leader is
/// gone, genuine former group members are reached through the adopted
/// (ppid == warden) cascade as their parents are killed and they are
/// reparented to the subreaper warden.
#[cfg(target_os = "linux")]
pub(crate) fn custody_targets(warden_pid: i32, leader: Option<ProcIdentity>) -> Vec<ProcIdentity> {
    let leader_alive = leader.is_some_and(|identity| {
        proc_identity(identity.pid).is_some_and(|current| current.start_time == identity.start_time)
    });
    let leader_pgrp = if leader_alive {
        leader.map(|identity| identity.pid)
    } else {
        None
    };
    scan_identities(Some(warden_pid), leader_pgrp)
}

/// Kill every custody target through its verified pidfd identity.
/// Returns `false` when pidfd custody is degraded (unavailable/failed),
/// in which case callers must not claim exhaustion (fail-closed).
#[cfg(target_os = "linux")]
fn kill_custody_targets(warden_pid: i32, leader: Option<ProcIdentity>) -> bool {
    let mut healthy = true;
    let leader_pid = leader.map(|identity| identity.pid);
    if let Some(leader) = leader {
        match kill_verified_process(leader.pid, leader.start_time) {
            VerifiedKill::Signalled
            | VerifiedKill::AlreadyGone
            | VerifiedKill::IdentityMismatch => {}
            VerifiedKill::Unsupported | VerifiedKill::Failed => healthy = false,
        }
    }
    for identity in custody_targets(warden_pid, leader) {
        if Some(identity.pid) == leader_pid {
            continue;
        }
        match kill_verified_process(identity.pid, identity.start_time) {
            VerifiedKill::Signalled
            | VerifiedKill::AlreadyGone
            | VerifiedKill::IdentityMismatch => {}
            VerifiedKill::Unsupported | VerifiedKill::Failed => healthy = false,
        }
    }
    healthy
}

#[cfg(target_os = "linux")]
fn warden_entry(request_fd: i32, terminal_fd: i32) -> Result<i32, WardenError> {
    // Reject unopened FDs without taking ownership of them: wrapping an
    // invalid FD in File would abort on drop instead of reporting setup.
    // SAFETY: fcntl only queries the descriptor flags.
    for fd in [request_fd, terminal_fd] {
        if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
            return Err(WardenError::Setup(format!(
                "warden fd {fd} is not open: {}",
                io::Error::last_os_error()
            )));
        }
    }
    // If the parent dies, the warden must not outlive its custody contract.
    // SAFETY: prctl with a scalar argument; failure is reported, not ignored.
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as usize) } != 0 {
        return Err(WardenError::Setup(io::Error::last_os_error().to_string()));
    }
    // SAFETY: request_fd was inherited exactly as declared and is owned here.
    let mut request_file = unsafe { std::fs::File::from_raw_fd(request_fd) };
    let mut bytes = Vec::new();
    Read::by_ref(&mut request_file)
        .take((MAX_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| WardenError::Setup(error.to_string()))?;
    drop(request_file);
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(invalid("request exceeds its byte limit"));
    }
    let codec = decode_request(&bytes)?;
    // SAFETY: terminal_fd was inherited exactly as declared and is owned here.
    let mut terminal_file = unsafe { std::fs::File::from_raw_fd(terminal_fd) };
    // The leader must not inherit the terminal write end: it could hold the
    // custody pipe open past exhaustion or inject bytes into it. The warden
    // itself never execs after this point, so close-on-exec costs nothing.
    // SAFETY: fcntl only sets descriptor flags on our owned terminal FD.
    if unsafe { libc::fcntl(terminal_fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(WardenError::Setup(format!(
            "cannot set terminal fd close-on-exec: {}",
            io::Error::last_os_error()
        )));
    }
    let write_terminal = |terminal_file: &mut std::fs::File, terminal: &Terminal| {
        terminal_file
            .write_all(&encode_terminal(terminal))
            .map_err(|error| WardenError::Setup(error.to_string()))
    };
    let failed = |kind: TerminalKind, exhausted: bool| Terminal {
        kind,
        nonce: codec.nonce,
        leader_raw_status: None,
        descendants_exhausted: exhausted,
        reaped_descendants: 0,
    };
    // SAFETY: scalar prctl calls. A warden that is not a verified subreaper
    // cannot claim descendant custody, so this is a hard setup failure.
    let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1usize) };
    let mut subreaper: std::ffi::c_int = 0;
    let get = if set == 0 {
        unsafe {
            libc::prctl(
                libc::PR_GET_CHILD_SUBREAPER,
                &mut subreaper as *mut std::ffi::c_int as usize,
            )
        }
    } else {
        -1
    };
    if set != 0 || get != 0 || subreaper != 1 {
        write_terminal(&mut terminal_file, &failed(TerminalKind::Failed, false))?;
        return Ok(0);
    }
    let request = &codec.request;
    let mut command = Command::new(&request.program);
    command
        .args(&request.args)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .process_group(0);
    for (key, value) in &request.env {
        command.env(key, value);
    }
    if let Some(cwd) = &request.cwd {
        command.current_dir(cwd);
    }
    // SAFETY: the pre-exec hook only calls async-signal-safe prctl.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as usize) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut leader = match command.spawn() {
        Ok(leader) => leader,
        Err(error) => {
            let _ = error;
            write_terminal(&mut terminal_file, &failed(TerminalKind::SpawnFailed, true))?;
            return Ok(0);
        }
    };
    let leader_pid = leader.id() as i32;
    let leader_identity = proc_identity(leader_pid);
    // Fail closed when pidfd custody is unavailable for a live leader:
    // report Failed (the leader still receives PDEATHSIG when this warden
    // exits) rather than ever signalling by raw PID.
    if let Some(identity) = leader_identity
        && matches!(Pidfd::open(identity.pid), Err(VerifiedKill::Unsupported))
    {
        write_terminal(&mut terminal_file, &failed(TerminalKind::Failed, false))?;
        return Ok(0);
    }
    let warden_pid = unsafe { libc::getpid() };
    let started = Instant::now();
    let total_deadline = started.checked_add(codec.total_timeout);
    let mut leader_raw: Option<i32> = None;
    let mut reaped: u32 = 0;
    let mut kind = TerminalKind::Natural;
    let mut cleanup_deadline: Option<Instant> = None;
    let mut empty_since: Option<Instant> = None;
    let mut exhausted = false;
    let mut custody_degraded = false;
    loop {
        // Reap every available child, including cloned children (__WALL).
        // The reap loop itself is the exhaustion probe: a second wait call
        // could consume a descendant without counting it.
        let mut reap_echild = false;
        loop {
            let mut status: std::ffi::c_int = 0;
            // SAFETY: status is writable; -1 selects any child.
            let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG | libc::__WALL) };
            if pid > 0 {
                if pid == leader_pid {
                    leader_raw = Some(status);
                } else {
                    reaped = reaped.saturating_add(1);
                }
                continue;
            }
            if pid == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            reap_echild = error.raw_os_error() == Some(libc::ECHILD);
            break; // ECHILD: no children remain at this instant.
        }
        let now = Instant::now();
        if leader_raw.is_none()
            && kind == TerminalKind::Natural
            && total_deadline.is_some_and(|deadline| now >= deadline)
        {
            kind = TerminalKind::Deadline;
            if !kill_custody_targets(warden_pid, leader_identity) {
                custody_degraded = true;
            }
            cleanup_deadline = now.checked_add(codec.cleanup_timeout);
        }
        if leader_raw.is_some() && cleanup_deadline.is_none() {
            if !kill_custody_targets(warden_pid, leader_identity) {
                custody_degraded = true;
            }
            cleanup_deadline = now.checked_add(codec.cleanup_timeout);
        }
        if leader_raw.is_some() || kind == TerminalKind::Deadline {
            if !kill_custody_targets(warden_pid, leader_identity) {
                custody_degraded = true;
            }
            if leader_raw.is_some()
                && !custody_degraded
                && reap_echild
                && adopted_children(warden_pid).is_empty()
            {
                let since = empty_since.get_or_insert(now);
                if now.duration_since(*since) >= Duration::from_millis(25) {
                    exhausted = true;
                    break;
                }
            } else {
                empty_since = None;
            }
            if cleanup_deadline.is_some_and(|deadline| now >= deadline) {
                break;
            }
        }
        if leader_raw.is_none() && total_deadline.is_none() {
            kind = TerminalKind::Failed;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // Best-effort final kill so a non-exhausted report never leaves our
    // adopted children running merely because the report is being written.
    if !exhausted {
        let _ = kill_custody_targets(warden_pid, leader_identity);
    }
    let _ = leader.try_wait();
    let terminal = Terminal {
        kind,
        nonce: codec.nonce,
        leader_raw_status: leader_raw,
        descendants_exhausted: exhausted,
        reaped_descendants: reaped,
    };
    write_terminal(&mut terminal_file, &terminal)?;
    drop(terminal_file);
    Ok(0)
}

/// Private dispatch before clap parsing, mirroring the Windows bootstrap.
/// Returns `None` for ordinary CLI invocations.
#[cfg(target_os = "linux")]
pub(crate) fn bootstrap_if_requested() -> Option<Result<i32, WardenError>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(WARDEN_MODE)) {
        return None;
    }
    Some((|| {
        let parse_fd = |arg: Option<OsString>| -> Result<i32, WardenError> {
            arg.and_then(|value| value.to_str()?.parse::<i32>().ok())
                .filter(|fd| *fd >= 3)
                .ok_or_else(|| WardenError::Setup("invalid warden fd argument".to_string()))
        };
        let request_fd = parse_fd(args.next())?;
        let terminal_fd = parse_fd(args.next())?;
        if args.next().is_some() || request_fd == terminal_fd {
            return Err(WardenError::Setup(
                "unexpected or aliased warden arguments".to_string(),
            ));
        }
        warden_entry(request_fd, terminal_fd)
    })())
}

#[cfg(target_os = "linux")]
fn nonce() -> Result<[u8; 16], WardenError> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| WardenError::Setup(error.to_string()))?;
    Ok(bytes)
}

#[cfg(target_os = "linux")]
fn pipe_cloexec() -> Result<(i32, i32), WardenError> {
    let mut fds = [0; 2];
    // SAFETY: fds is a writable two-element array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(WardenError::Setup(io::Error::last_os_error().to_string()));
    }
    Ok((fds[0], fds[1]))
}

#[cfg(target_os = "linux")]
fn read_bounded<R: Read + Send + 'static>(
    reader: R,
    limit: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut stored = Vec::new();
        let mut overflow = false;
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let keep = (limit - stored.len().min(limit)).min(count);
                    stored.extend_from_slice(&buffer[..keep]);
                    if stored.len() + (count - keep) > limit && count > keep {
                        overflow = true;
                    }
                    if count > keep {
                        overflow = true;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        (stored, overflow)
    })
}

/// Capture one leader under a dedicated descendant warden. Success requires
/// a natural leader status, verified descendant exhaustion, exactly one
/// terminal frame followed by EOF, and a clean warden exit.
#[cfg(target_os = "linux")]
pub(crate) fn capture_with_warden(
    request: &WardenRequest,
    policy: WardenPolicy,
    warden_exe: &Path,
) -> Result<WardenOutput, WardenError> {
    if policy.total_timeout.is_zero() || policy.cleanup_timeout.is_zero() {
        return Err(WardenError::Setup(
            "warden policy deadlines must be finite and nonzero".to_string(),
        ));
    }
    let nonce = nonce()?;
    let request_bytes = encode_request(request, &nonce, policy)?;
    let (request_read, request_write) = pipe_cloexec()?;
    let (terminal_read, terminal_write) = pipe_cloexec()?;
    let mut command = Command::new(warden_exe);
    command
        .args([WARDEN_MODE, "3", "4"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    // SAFETY: the hook only dup2/closes the four declared pipe FDs.
    unsafe {
        command.pre_exec(move || {
            // Move sources clear of the 3/4 targets first, then land them.
            // A source already numbered 3 or 4 must not be clobbered or
            // keep its close-on-exec flag through a self-dup2.
            let mut req = request_read;
            let mut term = terminal_write;
            if term == 3 {
                if libc::dup2(term, 11) < 0 {
                    return Err(io::Error::last_os_error());
                }
                term = 11;
            }
            if req == 4 {
                if libc::dup2(req, 10) < 0 {
                    return Err(io::Error::last_os_error());
                }
                req = 10;
            }
            if req != 3 && libc::dup2(req, 3) < 0 {
                return Err(io::Error::last_os_error());
            }
            if term != 4 && libc::dup2(term, 4) < 0 {
                return Err(io::Error::last_os_error());
            }
            if req == 3 || term == 4 {
                // Self-targeted source: clear close-on-exec explicitly.
                if req == 3 && libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                if term == 4 && libc::fcntl(4, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for fd in [
                request_read,
                request_write,
                terminal_read,
                terminal_write,
                10,
                11,
            ] {
                if fd != 3 && fd != 4 {
                    libc::close(fd);
                }
            }
            Ok(())
        });
    }
    let mut warden = command.spawn().map_err(|error| {
        // SAFETY: parent copies of the pipe ends are closed on spawn failure.
        unsafe {
            libc::close(request_read);
            libc::close(request_write);
            libc::close(terminal_read);
            libc::close(terminal_write);
        }
        WardenError::Spawn(error)
    })?;
    // SAFETY: each parent pipe end is closed exactly once after spawn.
    unsafe {
        libc::close(request_read);
        libc::close(terminal_write);
    }
    let stdout_pipe = warden.stdout.take().expect("warden stdout is piped");
    let stderr_pipe = warden.stderr.take().expect("warden stderr is piped");
    // SAFETY: terminal_read becomes an owned file for the reader thread.
    let terminal_pipe = unsafe { std::fs::File::from_raw_fd(terminal_read) };
    let stdout_thread = read_bounded(stdout_pipe, policy.stdout_bytes);
    let stderr_thread = read_bounded(stderr_pipe, policy.stderr_bytes);
    let (terminal_sender, terminal_receiver) = std::sync::mpsc::channel::<Vec<u8>>();
    let terminal_thread = std::thread::spawn(move || {
        let mut pipe = terminal_pipe;
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        let _ = terminal_sender.send(bytes);
    });
    // SAFETY: request_write becomes an owned file and is closed by dropping.
    let mut request_pipe = unsafe { std::fs::File::from_raw_fd(request_write) };
    let write_result = request_pipe.write_all(&request_bytes);
    drop(request_pipe);
    if let Err(error) = write_result {
        let _ = warden.kill();
        let _ = warden.wait();
        // Do not join the reader threads: an escaped descendant may hold a
        // pipe write end open, so a reader may never see EOF. Dropping the
        // handles detaches them and returns the error promptly.
        drop(stdout_thread);
        drop(stderr_thread);
        drop(terminal_thread);
        return Err(WardenError::Setup(error.to_string()));
    }
    let parent_deadline = Instant::now()
        .checked_add(
            policy
                .total_timeout
                .saturating_add(policy.cleanup_timeout)
                .saturating_add(Duration::from_secs(5)),
        )
        .ok_or_else(|| WardenError::Setup("warden deadline overflow".to_string()))?;
    let warden_status = loop {
        match warden.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < parent_deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None) => {
                let _ = warden.kill();
                let _ = warden.wait();
                // See the write-error path: never join readers here, an
                // escaped descendant holding a pipe write end would hang
                // the caller past the bounded window.
                drop(stdout_thread);
                drop(stderr_thread);
                drop(terminal_thread);
                return Err(invalid("warden did not exit within its bounded window"));
            }
            Err(error) => return Err(WardenError::Setup(error.to_string())),
        }
    };
    if !warden_status.success() {
        // Check exit status before joining readers for the same reason:
        // a failed warden has not proven descendant exhaustion, so its
        // escapees may still hold the pipe write ends open.
        drop(stdout_thread);
        drop(stderr_thread);
        drop(terminal_thread);
        return Err(WardenError::WardenExit {
            code: warden_status.code(),
        });
    }
    // Validate custody before joining the output readers: a clean warden
    // exit proves nothing by itself, and an escapee holding a stdout/stderr
    // pipe write end would otherwise hang the parent on those joins before
    // the missing or non-natural terminal frame is ever reported. On any
    // custody failure the reader handles are dropped (detached), matching
    // the failed-warden and bounded-window paths above.
    // The frame is written before the warden exits, so after a clean exit
    // it must be followed promptly by EOF. A stray holder of the terminal
    // write end (which the real warden denies its leader via close-on-exec)
    // must not hang the parent: bound the wait and detach every reader.
    let frame = match terminal_receiver.recv_timeout(Duration::from_secs(2)) {
        Ok(frame) => frame,
        Err(_) => {
            drop(stdout_thread);
            drop(stderr_thread);
            drop(terminal_thread);
            return Err(invalid("warden terminal frame was not followed by EOF"));
        }
    };
    drop(terminal_thread);
    let terminal = match decode_terminal(&frame, &nonce) {
        Ok(terminal) => terminal,
        Err(error) => {
            drop(stdout_thread);
            drop(stderr_thread);
            return Err(error);
        }
    };
    match terminal.kind {
        TerminalKind::Natural => {
            if !terminal.descendants_exhausted {
                drop(stdout_thread);
                drop(stderr_thread);
                return Err(WardenError::NotExhausted);
            }
            let raw = match terminal.leader_raw_status {
                Some(raw) => raw,
                None => {
                    drop(stdout_thread);
                    drop(stderr_thread);
                    return Err(invalid("natural terminal has no leader status"));
                }
            };
            let status = ExitStatus::from_raw(raw);
            let (stdout, stdout_overflow) = stdout_thread
                .join()
                .map_err(|_| invalid("warden stdout reader panicked"))?;
            let (stderr, stderr_overflow) = stderr_thread
                .join()
                .map_err(|_| invalid("warden stderr reader panicked"))?;
            if stdout_overflow {
                return Err(WardenError::Limit("stdout".to_string()));
            }
            if stderr_overflow {
                return Err(WardenError::Limit("stderr".to_string()));
            }
            // The terminal reader joined after read_to_end, so the frame
            // was followed by EOF; the warden status above was verified
            // clean before any reader was joined.
            let receipt = OwnedCleanupReceipt::from_custody(
                &terminal,
                true,
                warden_status.success(),
                status.success(),
            );
            Ok(WardenOutput {
                status,
                stdout,
                stderr,
                terminal,
                receipt,
            })
        }
        TerminalKind::Deadline => Err(WardenError::Deadline {
            natural_status: None,
        }),
        TerminalKind::SpawnFailed => Err(WardenError::Spawn(io::Error::new(
            io::ErrorKind::NotFound,
            "leader could not be spawned under the warden",
        ))),
        TerminalKind::Failed => Err(WardenError::Setup(
            "warden reported a custody failure".to_string(),
        )),
    }
}

/// Production entry point: the warden is this same executable, wired into
/// the static-runner capture path behind `ADZE_RUNNER_CUSTODY=warden`.
#[cfg(target_os = "linux")]
pub(crate) fn capture(
    request: &WardenRequest,
    policy: WardenPolicy,
) -> Result<WardenOutput, WardenError> {
    let exe = std::env::current_exe().map_err(|error| WardenError::Setup(error.to_string()))?;
    capture_with_warden(request, policy, &exe)
}

#[cfg(test)]
mod receipt_tests {
    use super::*;

    fn terminal(kind: TerminalKind, exhausted: bool) -> Terminal {
        Terminal {
            kind,
            nonce: [7u8; 16],
            leader_raw_status: Some(0),
            descendants_exhausted: exhausted,
            reaped_descendants: 2,
        }
    }

    #[test]
    fn test_custody_path_only_explicit_warden_selects() {
        assert!(!custody_path(None).unwrap());
        assert!(custody_path(Some("warden")).unwrap());
        assert!(custody_path(Some("process")).is_err());
        assert!(custody_path(Some("")).is_err());
    }

    #[test]
    fn test_receipt_positive_only_on_natural_eof_clean_exhausted() {
        let receipt = OwnedCleanupReceipt::from_custody(
            &terminal(TerminalKind::Natural, true),
            true,
            true,
            true,
        );
        assert!(receipt.is_some());
        assert_eq!(receipt.unwrap().reaped_descendants(), 2);
    }

    #[test]
    fn test_receipt_negative_deadline_escapee_and_dirty_exits() {
        assert!(
            OwnedCleanupReceipt::from_custody(
                &terminal(TerminalKind::Deadline, true),
                true,
                true,
                true
            )
            .is_none()
        );
        assert!(
            OwnedCleanupReceipt::from_custody(
                &terminal(TerminalKind::Natural, false),
                true,
                true,
                true
            )
            .is_none()
        );
        assert!(
            OwnedCleanupReceipt::from_custody(
                &terminal(TerminalKind::Natural, true),
                false,
                true,
                true
            )
            .is_none()
        );
        assert!(
            OwnedCleanupReceipt::from_custody(
                &terminal(TerminalKind::Natural, true),
                true,
                false,
                true
            )
            .is_none()
        );
        assert!(
            OwnedCleanupReceipt::from_custody(
                &terminal(TerminalKind::Natural, true),
                true,
                true,
                false
            )
            .is_none()
        );
    }
}
