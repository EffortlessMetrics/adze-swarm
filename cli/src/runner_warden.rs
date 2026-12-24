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
//! Probe `/proc`, `pidfd_open` and `pidfd_send_signal` against the helper
//! itself before starting the leader. A policy can still prohibit operations
//! on a specific descendant. Any such failure prevents verified exhaustion.
//! The helper never falls back to raw-PID signalling.
//!
//! Static runners use this backend by default on Linux. An explicit
//! `ADZE_RUNNER_CUSTODY=warden` remains valid. Process-group cleanup alone
//! cannot authorize success. Windows uses job objects and cache admission
//! remains disabled on every platform.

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
use std::os::fd::{AsFd, FromRawFd};
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::process::{CommandExt, ExitStatusExt};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "linux")]
use std::time::Instant;

/// Environment variable selecting the explicit warden custody path.
pub(crate) const CUSTODY_ENV: &str = "ADZE_RUNNER_CUSTODY";
/// Value of [`CUSTODY_ENV`] that selects warden custody.
pub(crate) const CUSTODY_WARDEN: &str = "warden";

/// Parse an explicit custody request. False means no override was supplied.
/// The caller always uses the warden on Linux, including in that case.
/// Unknown requests fail before the CLI starts Cargo.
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
const KIND_SPAWN_ERRNO: u32 = 5;
const REQUEST_WITH_ENV_CHANGES: u32 = 2;
const REQUEST_WITH_CONTROL: u32 = 3;
const LIVE_MODE: &str = "__adze_warden_v2";
const PIPES_DRAINED: u8 = 1;

/// A single stop decision, issued by the parent or the warden watching its deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum StopReason {
    StdoutLimit = 6,
    StderrLimit = 7,
    Requested = 8,
    DrainDeadline = 9,
    ReadFailure = 10,
    TotalDeadline = 11,
}

impl StopReason {
    fn decode(tag: u32) -> Option<Self> {
        [
            Self::StdoutLimit,
            Self::StderrLimit,
            Self::Requested,
            Self::DrainDeadline,
            Self::ReadFailure,
            Self::TotalDeadline,
        ]
        .into_iter()
        .find(|r| *r as u32 == tag)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WardenPolicy {
    pub(crate) stdout_bytes: usize,
    pub(crate) stderr_bytes: usize,
    pub(crate) total_timeout: Duration,
    pub(crate) cleanup_timeout: Duration,
}

/// Explicit leader request. `Command` cannot be introspected losslessly, so
/// the warden boundary owns this representation, mirroring the Windows
/// bootstrap request. Environment is inherited plus ordered changes; the
/// warden mode arguments and nonce never reach the leader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WardenRequest<V = OsString> {
    pub(crate) program: OsString,
    pub(crate) args: Vec<OsString>,
    pub(crate) env: Vec<(OsString, V)>,
    pub(crate) cwd: Option<PathBuf>,
}

/// The existing CLI uses only sets. Journal consumers can also remove a key.
#[cfg(target_os = "linux")]
pub(crate) trait EnvironmentValue {
    fn value(&self) -> Option<&OsStr>;
}

#[cfg(target_os = "linux")]
impl EnvironmentValue for OsString {
    fn value(&self) -> Option<&OsStr> {
        Some(self.as_os_str())
    }
}

#[cfg(target_os = "linux")]
impl EnvironmentValue for Option<OsString> {
    fn value(&self) -> Option<&OsStr> {
        self.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalKind {
    Natural,
    Deadline,
    Failed,
    SpawnFailed(Option<i32>),
    Stopped(StopReason),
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
    fn from_custody(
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
    receipt: Option<OwnedCleanupReceipt>,
}

impl WardenOutput {
    /// Positive cleanup receipt, present only under the custody facts
    /// documented on [`OwnedCleanupReceipt`].
    pub(crate) fn owned_cleanup_receipt(&self) -> Option<&OwnedCleanupReceipt> {
        self.receipt.as_ref()
    }

    /// Fault injection can discard real evidence but cannot create it.
    #[cfg(test)]
    pub(crate) fn discard_receipt_for_test(&mut self) {
        self.receipt = None;
    }
}

#[derive(Debug)]
pub(crate) enum WardenError {
    Unsupported,
    Setup(String),
    Spawn(io::Error),
    LeaderSpawn(io::Error),
    InvalidInput(io::Error),
    Read(&'static str, io::Error),
    Transport(&'static str, io::Error),
    DrainDeadline,
    Cancelled,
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
            Self::InvalidInput(error) => write!(f, "invalid warden request: {error}"),
            Self::LeaderSpawn(error) => write!(f, "warden could not start the leader: {error}"),
            Self::Transport(stage, error) => write!(f, "warden {stage} failed: {error}"),
            Self::Read(channel, error) => write!(f, "warden {channel} read failed: {error}"),
            Self::Cancelled => f.write_str("warden cancellation requested"),
            Self::DrainDeadline => {
                f.write_str("warden output pipes did not reach EOF within the drain budget")
            }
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

impl std::error::Error for WardenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn(error)
            | Self::InvalidInput(error)
            | Self::LeaderSpawn(error)
            | Self::Read(_, error)
            | Self::Transport(_, error) => Some(error),
            _ => None,
        }
    }
}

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
            TerminalKind::Stopped(reason) => reason as u32,
            TerminalKind::SpawnFailed(None) => KIND_SPAWN_FAILED,
            TerminalKind::SpawnFailed(Some(_)) => KIND_SPAWN_ERRNO,
        }
        .to_le_bytes(),
    );
    frame[16..32].copy_from_slice(&terminal.nonce);
    frame[32..36].copy_from_slice(&terminal.leader_raw_status.unwrap_or(0).to_le_bytes());
    frame[36..40].copy_from_slice(&u32::from(terminal.leader_raw_status.is_some()).to_le_bytes());
    frame[40..44].copy_from_slice(&u32::from(terminal.descendants_exhausted).to_le_bytes());
    frame[44..48].copy_from_slice(&terminal.reaped_descendants.to_le_bytes());
    if let TerminalKind::SpawnFailed(Some(errno)) = terminal.kind {
        frame[48..52].copy_from_slice(&errno.to_le_bytes());
    }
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
    if bytes[52..68].iter().any(|byte| *byte != 0) {
        return Err(invalid("terminal frame reserved bytes are nonzero"));
    }
    let nonce: [u8; 16] = bytes[16..32].try_into().expect("nonce");
    if &nonce != expected_nonce {
        return Err(invalid("terminal frame nonce mismatch"));
    }
    let tag = u32::from_le_bytes(bytes[12..16].try_into().expect("kind"));
    let errno = i32::from_le_bytes(bytes[48..52].try_into().expect("errno"));
    if (tag == KIND_SPAWN_ERRNO && errno <= 0) || (tag != KIND_SPAWN_ERRNO && errno != 0) {
        return Err(invalid("unexpected terminal spawn errno"));
    }
    let kind = match tag {
        KIND_NATURAL => TerminalKind::Natural,
        KIND_DEADLINE => TerminalKind::Deadline,
        KIND_FAILED => TerminalKind::Failed,
        KIND_SPAWN_FAILED => TerminalKind::SpawnFailed(None),
        KIND_SPAWN_ERRNO => TerminalKind::SpawnFailed(Some(errno)),
        tag => TerminalKind::Stopped(
            StopReason::decode(tag).ok_or_else(|| invalid("terminal frame kind is unknown"))?,
        ),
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
    if matches!(kind, TerminalKind::SpawnFailed(_))
        && (has_status || !exhausted || bytes[32..36] != [0; 4] || bytes[44..48] != [0; 4])
    {
        return Err(invalid("contradictory spawn failure terminal"));
    }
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
    request: WardenRequest<Option<OsString>>,
    nonce: [u8; 16],
    total_timeout: Duration,
    cleanup_timeout: Duration,
    drain_timeout: Option<Duration>,
}

#[cfg(target_os = "linux")]
fn encode_request(
    request: &WardenRequest<impl EnvironmentValue>,
    nonce: &[u8; 16],
    policy: WardenPolicy,
    drain_timeout: Duration,
) -> Result<Vec<u8>, WardenError> {
    fn put_string(out: &mut Vec<u8>, value: &OsStr) -> Result<(), WardenError> {
        let bytes = value.as_bytes();
        if bytes.contains(&0) {
            return Err(WardenError::InvalidInput(io::Error::new(
                io::ErrorKind::InvalidInput,
                "request strings cannot contain NUL",
            )));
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
    out.extend_from_slice(&REQUEST_WITH_CONTROL.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&policy.total_timeout.as_millis().to_le_bytes());
    out.extend_from_slice(&policy.cleanup_timeout.as_millis().to_le_bytes());
    let nanos =
        u64::try_from(drain_timeout.as_nanos()).map_err(|_| invalid("drain duration overflow"))?;
    out.extend_from_slice(&nanos.to_le_bytes());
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
        out.extend_from_slice(&u32::from(value.value().is_some()).to_le_bytes());
        if let Some(value) = value.value() {
            put_string(&mut out, value)?;
        }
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
    let version = u32::from_le_bytes(bytes[8..12].try_into().expect("version"));
    if !matches!(
        version,
        REQUEST_VERSION | REQUEST_WITH_ENV_CHANGES | REQUEST_WITH_CONTROL
    ) {
        return Err(invalid("request version mismatch"));
    }
    if u32::from_le_bytes(bytes[12..16].try_into().expect("length")) as usize != bytes.len() {
        return Err(invalid("request extent mismatch"));
    }
    let mut reader = Reader { bytes, offset: 16 };
    let nonce: [u8; 16] = reader.take(16)?.try_into().expect("nonce");
    let total_ms = u128::from_le_bytes(reader.take(16)?.try_into().expect("total"));
    let cleanup_ms = u128::from_le_bytes(reader.take(16)?.try_into().expect("cleanup"));
    let drain_timeout = if version == REQUEST_WITH_CONTROL {
        let nanos = u64::from_le_bytes(reader.take(8)?.try_into().expect("drain"));
        if nanos == 0 {
            return Err(invalid("zero drain budget"));
        }
        Some(Duration::from_nanos(nanos))
    } else {
        None
    };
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
        let key = reader.string()?;
        let value = if version == REQUEST_VERSION {
            Some(reader.string()?)
        } else {
            match reader.number()? {
                0 => None,
                1 => Some(reader.string()?),
                _ => return Err(invalid("unknown request environment operation")),
            }
        };
        env.push((key, value));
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
        drain_timeout,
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
    // Process scans only need fields 4, 5 and 22. Skip the state (3)
    // and fields 6 through 21 without allocating every process's tail.
    let mut fields = rest.split_ascii_whitespace();
    Some(ProcIdentity {
        pid,
        ppid: fields.nth(1)?.parse().ok()?,
        pgrp: fields.next()?.parse().ok()?,
        start_time: fields.nth(16)?.parse().ok()?,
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

    fn signal(&self, signal: std::ffi::c_int) -> Result<(), VerifiedKill> {
        // SAFETY: pidfd refers to the pinned incarnation; null info is valid.
        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0,
                signal,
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

/// Check the same capabilities needed by the cleanup loop while the helper
/// has no children. With signal 0 Linux only checks the target and permission.
/// A successful preflight cannot substitute for the actual exhaustion checks.
#[cfg(target_os = "linux")]
fn check_custody_support(pid: i32) -> Result<(), &'static str> {
    // A procfs mount from an outer PID namespace can describe unrelated
    // processes under our local PID numbers. Reject that mapping up front.
    if !std::fs::read_link("/proc/self").is_ok_and(|path| path == Path::new(&pid.to_string())) {
        return Err("Linux runner cleanup requires /proc mounted for this PID namespace");
    }
    if std::fs::read_dir("/proc").is_err() || proc_identity(pid).is_none() {
        return Err("Linux runner cleanup requires readable /proc process information");
    }
    let own = Pidfd::open(pid)
        .map_err(|_| "Linux runner cleanup requires pidfd_open on the helper process")?;
    own.signal(0)
        .map_err(|_| "Linux runner cleanup requires pidfd_send_signal on the helper process")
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
    match pidfd.signal(libc::SIGKILL) {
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

/// The helper owns the read end on stdin; the external leader gets null stdin.
/// Stop and EOF acknowledgement use the same private ordered pipe. Neither
/// elapsed time nor a control message attests to descendant exhaustion.
#[cfg(target_os = "linux")]
struct ControlReader {
    input: std::fs::File,
    drained: bool,
    stop: Option<StopReason>,
}

#[cfg(target_os = "linux")]
impl ControlReader {
    fn poll(&mut self) -> Result<(), WardenError> {
        let mut buf = [0u8; 4];
        match self.input.read(&mut buf) {
            Ok(0) => {
                self.stop.get_or_insert(StopReason::Requested);
            }
            Ok(n) => {
                for &tag in &buf[..n] {
                    if tag == PIPES_DRAINED && !self.drained {
                        self.drained = true;
                    } else if let Some(r) = StopReason::decode(tag.into())
                        && self.stop.is_none()
                        && r != StopReason::DrainDeadline
                    {
                        self.stop = Some(r);
                    } else {
                        return Err(invalid("invalid or duplicate warden control"));
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(WardenError::Read("control", e)),
        }
        Ok(())
    }
}

/// Give the leader the original output descriptors. The helper must release
/// its own copies, so the parent can positively observe both EOFs while the
/// helper is still alive and verifying cleanup.
#[cfg(target_os = "linux")]
fn transfer_output(command: &mut Command) -> io::Result<()> {
    let out = std::io::stdout().as_fd().try_clone_to_owned()?;
    let err = std::io::stderr().as_fd().try_clone_to_owned()?;
    let null = std::fs::OpenOptions::new().write(true).open("/dev/null")?;
    use std::os::fd::AsRawFd;
    for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        // SAFETY: only this fresh helper's standard output descriptors change.
        if unsafe { libc::dup2(null.as_raw_fd(), fd) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    command.stdout(out).stderr(err);
    Ok(())
}

#[cfg(target_os = "linux")]
fn warden_entry(request_fd: i32, terminal_fd: i32, live: bool) -> Result<i32, WardenError> {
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
    if live != codec.drain_timeout.is_some() {
        return Err(invalid("request/bootstrap control version mismatch"));
    }
    let mut control = if live {
        let input = std::fs::File::from(
            std::io::stdin()
                .as_fd()
                .try_clone_to_owned()
                .map_err(|e| WardenError::Read("control", e))?,
        );
        nonblocking(&input).map_err(|e| WardenError::Read("control", e))?;
        Some(ControlReader {
            input,
            drained: false,
            stop: None,
        })
    } else {
        None
    };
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
    let warden_pid = rustix::process::getpid().as_raw_pid();
    let support = if set != 0 || get != 0 || subreaper != 1 {
        Err("Linux runner cleanup requires child subreaper support")
    } else {
        check_custody_support(warden_pid)
    };
    if let Err(problem) = support {
        // This helper still owns stderr. Refuse before external code can run.
        // No leader exists, exactly as in the spawn-failure path below.
        let _ = writeln!(
            io::stderr().lock(),
            "{problem}. The runner was not started."
        );
        write_terminal(&mut terminal_file, &failed(TerminalKind::Failed, true))?;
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
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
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
    if let Some(c) = &mut control {
        c.poll()?;
        if let Some(stop) = c.stop {
            write_terminal(
                &mut terminal_file,
                &failed(TerminalKind::Stopped(stop), true),
            )?;
            return Ok(0);
        }
        transfer_output(&mut command).map_err(|e| WardenError::Setup(e.to_string()))?;
    }
    let mut leader = match command.spawn() {
        Ok(leader) => leader,
        Err(error) => {
            let kind = TerminalKind::SpawnFailed(error.raw_os_error());
            write_terminal(&mut terminal_file, &failed(kind, true))?;
            return Ok(0);
        }
    };
    drop(command);
    let leader_pid = leader.id() as i32;
    let leader_identity = proc_identity(leader_pid);
    let started = Instant::now();
    let total_deadline = started.checked_add(codec.total_timeout);
    let mut leader_raw: Option<i32> = None;
    let mut natural_status = None;
    let mut drain_deadline = None;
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
        for _ in 0..128 {
            let mut status: std::ffi::c_int = 0;
            // SAFETY: status is writable; -1 selects any child.
            let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG | libc::__WALL) };
            if pid > 0 {
                if !libc::WIFEXITED(status) && !libc::WIFSIGNALED(status) {
                    continue;
                }
                if pid == leader_pid {
                    leader_raw = Some(status);
                    if kind == TerminalKind::Natural {
                        natural_status = Some(status);
                        drain_deadline = codec
                            .drain_timeout
                            .and_then(|budget| Instant::now().checked_add(budget));
                    }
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
        if let Some(c) = &mut control {
            // A late EOF acknowledgement cannot restart an expired clock.
            if kind == TerminalKind::Natural
                && !c.drained
                && drain_deadline.is_some_and(|end| now >= end)
            {
                kind = TerminalKind::Stopped(StopReason::DrainDeadline);
            }
            if c.poll().is_err() {
                if kind == TerminalKind::Natural {
                    kind = TerminalKind::Failed;
                }
            } else if kind == TerminalKind::Natural
                && let Some(reason) = c.stop
            {
                kind = TerminalKind::Stopped(reason);
            }
        }
        if leader_raw.is_none()
            && kind == TerminalKind::Natural
            && total_deadline.is_some_and(|deadline| now >= deadline)
        {
            kind = TerminalKind::Deadline;
        }
        if leader_raw.is_some() || kind != TerminalKind::Natural {
            let childless = leader_raw.is_some() && reap_echild;
            // If the drain budget is shorter than cleanup, give the parent
            // one poll to acknowledge EOF before a potentially slow /proc scan.
            // Only defer on ECHILD. A live child needs immediate cleanup.
            let defer_scan = cleanup_deadline.is_none()
                && childless
                && kind == TerminalKind::Natural
                && control.as_ref().is_some_and(|c| !c.drained)
                && codec
                    .drain_timeout
                    .is_some_and(|d| d < codec.cleanup_timeout);
            if cleanup_deadline.is_none() {
                cleanup_deadline = now.checked_add(codec.cleanup_timeout);
            }
            if childless
                && !defer_scan
                && !custody_degraded
                && adopted_children(warden_pid).is_empty()
            {
                let since = empty_since.get_or_insert(now);
                if now.duration_since(*since) >= Duration::from_millis(25) {
                    exhausted = true;
                    if kind != TerminalKind::Natural || control.as_ref().is_none_or(|c| c.drained) {
                        break;
                    }
                }
            } else {
                if !defer_scan && !kill_custody_targets(warden_pid, leader_identity) {
                    custody_degraded = true;
                }
                exhausted = false;
                empty_since = None;
            }
            if !exhausted && cleanup_deadline.is_some_and(|deadline| now >= deadline) {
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
        leader_raw_status: if live { natural_status } else { leader_raw },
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
    let mode = args.next()?;
    let live = mode == LIVE_MODE;
    if !live && mode != WARDEN_MODE {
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
        warden_entry(request_fd, terminal_fd, live)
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

/// Bytes read before success or failure. EOF and overflow are independent:
/// a prefix is useful evidence even if the warden or terminal was lost.
#[derive(Debug, Default)]
pub(crate) struct CapturedChannel {
    pub(crate) bytes: Vec<u8>,
    pub(crate) overflow: bool,
    pub(crate) eof: bool,
    pub(crate) read_error: Option<io::Error>,
}

#[cfg(target_os = "linux")]
impl CapturedChannel {
    // One turn per pipe prevents a continuously writable pipe from delaying
    // the other pipe, the deadline check or observation of warden exit.
    fn read_turn(&mut self, pipe: &mut impl Read, limit: usize) -> bool {
        if self.eof || self.read_error.is_some() {
            return false;
        }
        let mut progress = false;
        let mut buffer = [0u8; 8192];
        for _ in 0..8 {
            match pipe.read(&mut buffer) {
                Ok(0) => {
                    self.eof = true;
                    return true;
                }
                Ok(n) => {
                    progress = true;
                    let keep = n.min(limit - self.bytes.len());
                    self.bytes.extend_from_slice(&buffer[..keep]);
                    self.overflow |= keep < n;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    self.read_error = Some(e);
                    return true;
                }
            }
        }
        progress
    }

    fn finished(&self) -> bool {
        self.eof || self.read_error.is_some()
    }
}

#[derive(Debug, Default)]
pub(crate) struct WardenObservation {
    pub(crate) terminal: Option<Terminal>,
    pub(crate) helper_reaped: bool,
    pub(crate) helper_cleanup_error: Option<io::Error>,
    pub(crate) cleanup_problem: Option<WardenError>,
    pub(crate) stop_requested: Option<StopReason>,
    pub(crate) natural_status: Option<ExitStatus>,
    pub(crate) stdout: CapturedChannel,
    pub(crate) stderr: CapturedChannel,
}

// A late cancellation or failed signal restoration can turn a completed
// capture into a refusal. Keep the bounded evidence and drop any receipt.
impl From<WardenOutput> for WardenObservation {
    fn from(output: WardenOutput) -> Self {
        let complete = |bytes| CapturedChannel {
            bytes,
            eof: true,
            ..Default::default()
        };
        Self {
            terminal: Some(output.terminal),
            helper_reaped: true,
            natural_status: Some(output.status),
            stdout: complete(output.stdout),
            stderr: complete(output.stderr),
            ..Default::default()
        }
    }
}

impl fmt::Display for WardenObservation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(status) = self.natural_status {
            write!(f, "static runner exited with {status}")?;
        } else {
            f.write_str("static runner capture failed")?;
        }
        if let Some(problem) = &self.cleanup_problem {
            write!(f, ", warden cleanup failed ({problem})")?;
        }
        if let Some(problem) = &self.helper_cleanup_error {
            write!(f, ", warden helper cleanup failed ({problem})")?;
        }
        // Retain the full bounded channels for callers. Only print the same
        // stderr prefix as the process-group capture, never partial stdout.
        let bytes = self.stderr.bytes.as_slice();
        if !bytes.is_empty() {
            let excerpt = bytes.get(..4096).unwrap_or(bytes);
            write!(f, ", captured stderr: {}", String::from_utf8_lossy(excerpt))?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct ObservedFailure {
    pub(crate) cause: WardenError,
    pub(crate) observation: WardenObservation,
}

#[cfg(target_os = "linux")]
fn nonblocking(pipe: &impl AsFd) -> io::Result<()> {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    Ok(fcntl_setfl(pipe, fcntl_getfl(pipe)? | OFlags::NONBLOCK)?)
}

/// Last resort for failed bootstrap or an unresponsive helper. Reaping this
/// direct child alone does not attest to cleanup of its descendants.
#[cfg(target_os = "linux")]
fn stop_helper(child: &mut std::process::Child, observation: &mut WardenObservation) {
    let end = Instant::now() + Duration::from_millis(100);
    observation.helper_cleanup_error = child.kill().err();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                observation.helper_reaped = true;
                break;
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(1)),
            Ok(None) => {
                observation.helper_cleanup_error.get_or_insert_with(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "warden reap not confirmed")
                });
                break;
            }
            Err(e) => {
                observation.helper_cleanup_error.get_or_insert(e);
                break;
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn stop_error(reason: StopReason, observation: &mut WardenObservation) -> WardenError {
    match reason {
        StopReason::StdoutLimit => WardenError::Limit("stdout".into()),
        StopReason::StderrLimit => WardenError::Limit("stderr".into()),
        StopReason::Requested => WardenError::Cancelled,
        StopReason::DrainDeadline => WardenError::DrainDeadline,
        StopReason::TotalDeadline => WardenError::Deadline {
            natural_status: observation.natural_status,
        },
        StopReason::ReadFailure => {
            if let Some(e) = observation.stdout.read_error.take() {
                WardenError::Read("stdout", e)
            } else if let Some(e) = observation.stderr.read_error.take() {
                WardenError::Read("stderr", e)
            } else {
                invalid("missing read failure")
            }
        }
    }
}

/// Keep the existing CLI caller and its typed primary error.
#[cfg(target_os = "linux")]
pub(crate) fn capture_with_warden(
    request: &WardenRequest,
    policy: WardenPolicy,
    warden_exe: &Path,
) -> Result<WardenOutput, WardenError> {
    capture_observed(request, policy, Duration::from_secs(2), warden_exe).map_err(|failure| {
        // The single-error CLI has always reported a missing terminal as a
        // protocol failure. Observed callers retain both the deadline and
        // the helper's failure to finish cleanup.
        match (failure.cause, failure.observation.cleanup_problem) {
            (WardenError::Deadline { .. }, Some(problem @ WardenError::Protocol(_))) => problem,
            (cause, _) => cause,
        }
    })
}

/// The helper starts the drain clock when it reaps the natural leader.
#[cfg(target_os = "linux")]
pub(crate) fn capture_observed(
    request: &WardenRequest<impl EnvironmentValue>,
    policy: WardenPolicy,
    drain_timeout: Duration,
    warden_exe: &Path,
) -> Result<WardenOutput, Box<ObservedFailure>> {
    capture_cancellable(
        request,
        policy,
        drain_timeout,
        warden_exe,
        &AtomicBool::new(false),
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn capture_cancellable(
    request: &WardenRequest<impl EnvironmentValue>,
    policy: WardenPolicy,
    drain_timeout: Duration,
    warden_exe: &Path,
    cancelled: &AtomicBool,
) -> Result<WardenOutput, Box<ObservedFailure>> {
    capture_polling(request, policy, drain_timeout, warden_exe, || {
        cancelled.load(Ordering::Acquire)
    })
}

/// Sample a caller-owned cancellation source on the parent thread. The
/// helper, deadline, stop channel and exhaustion protocol are unchanged.
#[cfg(target_os = "linux")]
pub(crate) fn capture_polling(
    request: &WardenRequest<impl EnvironmentValue>,
    policy: WardenPolicy,
    drain_timeout: Duration,
    warden_exe: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<WardenOutput, Box<ObservedFailure>> {
    let mut observation = WardenObservation::default();
    capture_inner(
        request,
        policy,
        drain_timeout,
        warden_exe,
        cancelled,
        &mut observation,
    )
    .map_err(|cause| observation.into_failure(cause))
}

#[cfg(target_os = "linux")]
impl WardenObservation {
    fn into_failure(mut self, mut cause: WardenError) -> Box<ObservedFailure> {
        // Once a stop has been requested, a subsequent transport or
        // exhaustion problem is a separate fact, not a new primary cause.
        if let Some(reason) = self.stop_requested
            && (self.terminal.is_none() || reason == StopReason::Requested)
            && !matches!(cause, WardenError::Cancelled)
        {
            self.cleanup_problem = Some(cause);
            cause = stop_error(reason, &mut self);
        }
        if self
            .terminal
            .as_ref()
            .is_some_and(|t| !t.descendants_exhausted)
            && !matches!(cause, WardenError::NotExhausted)
        {
            self.cleanup_problem
                .get_or_insert(WardenError::NotExhausted);
        }
        Box::new(ObservedFailure {
            cause,
            observation: self,
        })
    }
}

#[cfg(target_os = "linux")]
fn capture_inner(
    request: &WardenRequest<impl EnvironmentValue>,
    policy: WardenPolicy,
    drain_timeout: Duration,
    warden_exe: &Path,
    cancelled: impl Fn() -> bool,
    observation: &mut WardenObservation,
) -> Result<WardenOutput, WardenError> {
    if drain_timeout.is_zero() || Instant::now().checked_add(drain_timeout).is_none() {
        return Err(WardenError::Setup(
            "invalid post-warden drain budget".into(),
        ));
    }
    if policy.total_timeout.is_zero() || policy.cleanup_timeout.is_zero() {
        return Err(WardenError::Setup(
            "warden policy deadlines must be finite and nonzero".to_string(),
        ));
    }
    if cancelled() {
        observation.stop_requested = Some(StopReason::Requested);
        return Err(WardenError::Cancelled);
    }
    let start = Instant::now();
    let total_end = start
        .checked_add(policy.total_timeout)
        .ok_or_else(|| invalid("total deadline overflow"))?;
    let mut parent_deadline = start
        .checked_add(
            policy
                .total_timeout
                .saturating_add(policy.cleanup_timeout)
                .saturating_add(Duration::from_secs(5)),
        )
        .ok_or_else(|| WardenError::Setup("warden deadline overflow".to_string()))?;
    let nonce = nonce()?;
    let request_bytes = encode_request(request, &nonce, policy, drain_timeout)?;
    let (control_read, mut control_write) =
        std::io::pipe().map_err(|e| WardenError::Setup(e.to_string()))?;
    nonblocking(&control_write).map_err(|e| WardenError::Setup(e.to_string()))?;
    let (request_read, request_write) = pipe_cloexec()?;
    let (terminal_read, terminal_write) = pipe_cloexec()?;
    let mut command = Command::new(warden_exe);
    command
        .args([LIVE_MODE, "3", "4"])
        .stdin(control_read)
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
    // Own every parent endpoint before fallible setup. A setup failure closes
    // the request pipe before any leader request can have been delivered.
    let mut stdout_pipe = warden.stdout.take().expect("warden stdout is piped");
    let mut stderr_pipe = warden.stderr.take().expect("warden stderr is piped");
    // SAFETY: these are the parent's two remaining private pipe ends.
    let mut terminal_pipe = unsafe { std::fs::File::from_raw_fd(terminal_read) };
    let request_pipe = unsafe { std::fs::File::from_raw_fd(request_write) };
    if let Err(error) = nonblocking(&stdout_pipe)
        .and_then(|()| nonblocking(&stderr_pipe))
        .and_then(|()| nonblocking(&terminal_pipe))
        .and_then(|()| nonblocking(&request_pipe))
    {
        drop(request_pipe);
        stop_helper(&mut warden, observation);
        return Err(WardenError::Setup(error.to_string()));
    }
    let mut request_pipe = Some(request_pipe);
    let mut remaining = request_bytes.as_slice();
    let mut frame = CapturedChannel::default();
    let mut pump = |observation: &mut WardenObservation, frame: &mut CapturedChannel| {
        let out = observation
            .stdout
            .read_turn(&mut stdout_pipe, policy.stdout_bytes);
        let err = observation
            .stderr
            .read_turn(&mut stderr_pipe, policy.stderr_bytes);
        let terminal = frame.read_turn(&mut terminal_pipe, FRAME_BYTES);
        out || err || terminal
    };
    let mut drained_sent = false;
    let mut stop_sent = false;
    let warden_status = loop {
        let mut advanced = pump(observation, &mut frame);
        if let Some(pipe) = &mut request_pipe {
            match pipe.write(remaining) {
                Ok(0) => {
                    stop_helper(&mut warden, observation);
                    return Err(invalid("warden request write made no progress"));
                }
                Ok(n) => {
                    advanced = true;
                    remaining = &remaining[n..];
                    if remaining.is_empty() {
                        request_pipe = None;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => {
                    drop(request_pipe);
                    stop_helper(&mut warden, observation);
                    return Err(WardenError::Transport("request write", error));
                }
            }
        }
        let now = Instant::now();
        let reason = if observation.stdout.overflow {
            Some(StopReason::StdoutLimit)
        } else if observation.stderr.overflow {
            Some(StopReason::StderrLimit)
        } else if observation.stdout.read_error.is_some() || observation.stderr.read_error.is_some()
        {
            Some(StopReason::ReadFailure)
        } else if cancelled() {
            Some(StopReason::Requested)
        } else if now >= total_end {
            Some(StopReason::TotalDeadline)
        } else {
            None
        };
        if observation.stop_requested.is_none()
            && let Some(reason) = reason
        {
            observation.stop_requested = Some(reason);
            let grace = policy
                .cleanup_timeout
                .saturating_add(Duration::from_millis(500));
            if let Some(end) = now.checked_add(grace) {
                parent_deadline = parent_deadline.min(end);
            }
        }
        let message = if !stop_sent && let Some(reason) = observation.stop_requested {
            Some(reason as u8)
        } else if !drained_sent && observation.stdout.eof && observation.stderr.eof {
            Some(PIPES_DRAINED)
        } else {
            None
        };
        if let Some(byte) = message {
            match control_write.write(&[byte]) {
                Ok(1) => {
                    if byte == PIPES_DRAINED {
                        drained_sent = true;
                    } else {
                        stop_sent = true;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                            | io::ErrorKind::BrokenPipe
                    ) => {}
                Err(e) => {
                    stop_helper(&mut warden, observation);
                    return Err(WardenError::Transport("control write", e));
                }
                Ok(_) => {
                    stop_helper(&mut warden, observation);
                    return Err(invalid("warden control write made no progress"));
                }
            }
        }
        match warden.try_wait() {
            Ok(Some(status)) => {
                observation.helper_reaped = true;
                break status;
            }
            Ok(None) if Instant::now() < parent_deadline => {
                if !advanced {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Ok(None) => {
                stop_helper(&mut warden, observation);
                return Err(invalid("warden did not exit within its bounded window"));
            }
            Err(error) => {
                stop_helper(&mut warden, observation);
                return Err(WardenError::Transport("wait", error));
            }
        }
    };
    let drain_deadline = Instant::now()
        .checked_add(drain_timeout)
        .ok_or_else(|| WardenError::Setup("post-warden drain deadline overflow".into()))?;
    pump(observation, &mut frame);
    if !warden_status.success() {
        return Err(WardenError::WardenExit {
            code: warden_status.code(),
        });
    }
    if !remaining.is_empty() {
        return Err(invalid(
            "warden exited before the full request was delivered",
        ));
    }
    // Only an exact frame, EOF and a clean warden can attest to a status.
    let frame_deadline = drain_deadline.min(Instant::now() + Duration::from_secs(2));
    while !frame.finished() {
        if Instant::now() >= frame_deadline {
            return Err(invalid("warden terminal frame was not followed by EOF"));
        }
        if !pump(observation, &mut frame) {
            std::thread::sleep(
                Duration::from_millis(1)
                    .min(frame_deadline.saturating_duration_since(Instant::now())),
            );
        }
    }
    if let Some(error) = frame.read_error.take() {
        return Err(WardenError::Read("terminal", error));
    }
    if frame.overflow {
        return Err(invalid("oversize warden terminal frame"));
    }
    let terminal = decode_terminal(&frame.bytes, &nonce)?;
    let mut drain_expired = false;
    while !(observation.stdout.finished() && observation.stderr.finished()) {
        if Instant::now() >= drain_deadline {
            drain_expired = true;
            break;
        }
        if !pump(observation, &mut frame) {
            std::thread::sleep(
                Duration::from_millis(1)
                    .min(drain_deadline.saturating_duration_since(Instant::now())),
            );
        }
    }
    if let TerminalKind::Stopped(reason) = terminal.kind {
        if reason == StopReason::DrainDeadline && terminal.leader_raw_status.is_none() {
            return Err(invalid("drain deadline without leader exit"));
        }
        if reason != StopReason::DrainDeadline && observation.stop_requested != Some(reason) {
            return Err(invalid("unrequested stop in warden terminal"));
        }
    }
    if terminal
        .leader_raw_status
        .is_some_and(|s| !libc::WIFEXITED(s) && !libc::WIFSIGNALED(s))
    {
        return Err(invalid("terminal did not contain an exited leader status"));
    }
    observation.terminal = Some(terminal.clone());
    if !terminal.descendants_exhausted
        && let Some(reason) = observation.stop_requested
    {
        observation.natural_status = terminal.leader_raw_status.map(ExitStatus::from_raw);
        return Err(stop_error(reason, observation));
    }
    let primary = match terminal.kind {
        TerminalKind::Natural => {
            observation.natural_status = terminal.leader_raw_status.map(ExitStatus::from_raw);
            if !terminal.descendants_exhausted {
                Some(WardenError::NotExhausted)
            } else if observation.natural_status.is_none() {
                Some(invalid("natural terminal has no leader status"))
            } else {
                None
            }
        }
        TerminalKind::Stopped(reason) => {
            observation.natural_status = terminal.leader_raw_status.map(ExitStatus::from_raw);
            Some(stop_error(reason, observation))
        }
        TerminalKind::Deadline => Some(WardenError::Deadline {
            natural_status: None,
        }),
        TerminalKind::SpawnFailed(errno) => Some(WardenError::LeaderSpawn(match errno {
            Some(code) => io::Error::from_raw_os_error(code),
            None => io::Error::other("leader spawn failed without a recorded OS error"),
        })),
        TerminalKind::Failed => {
            observation.natural_status = terminal.leader_raw_status.map(ExitStatus::from_raw);
            Some(WardenError::Setup(
                "warden reported a custody failure".into(),
            ))
        }
    };
    if let Some(error) = primary {
        return Err(error);
    }
    if let Some(reason) = observation.stop_requested {
        // The helper may already have finalized a true natural status when
        // the caller observed the stop. Keep both facts and refuse success.
        return Err(stop_error(reason, observation));
    }
    if drain_expired {
        return Err(WardenError::DrainDeadline);
    }
    for (name, channel) in [
        ("stdout", &mut observation.stdout),
        ("stderr", &mut observation.stderr),
    ] {
        if let Some(error) = channel.read_error.take() {
            return Err(WardenError::Read(name, error));
        }
        if channel.overflow {
            return Err(WardenError::Limit(name.into()));
        }
    }
    let status = observation
        .natural_status
        .expect("validated natural terminal");
    let receipt = OwnedCleanupReceipt::from_custody(
        &terminal,
        true,
        warden_status.success(),
        status.success(),
    );
    Ok(WardenOutput {
        status,
        terminal,
        receipt,
        stdout: std::mem::take(&mut observation.stdout.bytes),
        stderr: std::mem::take(&mut observation.stderr.bytes),
    })
}

/// Same-executable convenience wrapper. The CLI uses `capture_polling`
/// to observe cancellation while the warden is running.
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

    #[cfg(target_os = "linux")]
    #[test]
    fn test_read_error_survives_cleanup_timeout() {
        let obs = WardenObservation {
            stop_requested: Some(StopReason::ReadFailure),
            stderr: CapturedChannel {
                read_error: Some(io::Error::from_raw_os_error(libc::EIO)),
                ..Default::default()
            },
            ..Default::default()
        };
        let failure = obs.into_failure(invalid("helper timeout"));
        assert!(matches!(
            failure.cause,
            WardenError::Read("stderr", ref e) if e.raw_os_error() == Some(libc::EIO)
        ));
        assert!(matches!(
            failure.observation.cleanup_problem,
            Some(WardenError::Protocol(ref message)) if message == "helper timeout"
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_deadline_reports_unverified_cleanup_separately() {
        let obs = WardenObservation {
            terminal: Some(Terminal {
                leader_raw_status: None,
                ..terminal(TerminalKind::Deadline, false)
            }),
            ..Default::default()
        };
        let failure = obs.into_failure(WardenError::Deadline {
            natural_status: None,
        });
        assert!(matches!(
            failure.cause,
            WardenError::Deadline {
                natural_status: None
            }
        ));
        assert!(matches!(
            failure.observation.cleanup_problem,
            Some(WardenError::NotExhausted)
        ));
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
