//! Request-owned command evidence for the local release harness (#1065).
//!
//! Starter, install and init observations use this journal through
//! `execute_pending`. Individual records do not prove process custody
//! or whole-journey qualification.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Strip a Windows verbatim prefix from a canonicalized path when the
/// plain spelling resolves to the same location.
///
/// `fs::canonicalize` on Windows returns `\\?\C:\...` (or
/// `\\?\UNC\server\share\...`). External tools such as Git for Windows
/// translate that spelling when passed a path argument. Verbatim paths can
/// preserve names plain Win32 parsing normalizes (trailing dots/spaces),
/// so strip only when the plain form canonicalizes back to the same path.
pub(crate) fn plain_canonical_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let Some(candidate) = path.to_str().and_then(plain_windows_candidate) else {
            return path;
        };
        if fs::canonicalize(&candidate).ok().as_deref() == Some(path.as_path()) {
            return candidate;
        }
    }
    path
}

/// Also used by the packet reader when inspecting a Windows report on another host.
pub(crate) fn plain_windows_candidate(verbatim: &str) -> Option<PathBuf> {
    let plain = if let Some(unc) = verbatim.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        verbatim.strip_prefix(r"\\?\")?.to_owned()
    };
    // Rust can canonicalize a long path even if an external tool cannot
    // open its plain spelling. MAX_PATH includes the terminating NUL.
    const MAX_PATH: usize = 260;
    (plain.encode_utf16().count() < MAX_PATH).then(|| PathBuf::from(plain))
}

#[test]
fn plain_windows_path_reserves_the_terminator_within_max_path() {
    for (base, prefix) in [
        (r"\\?\C:\stage\", r"C:\stage\"),
        (r"\\?\UNC\server\share\", r"\\server\share\"),
    ] {
        // The non-BMP character takes two UTF-16 code units.
        let tail = "x".repeat(259 - prefix.len() - 2);
        let short = format!("{base}{tail}🌳");
        assert_eq!(
            plain_windows_candidate(&short),
            Some(PathBuf::from(format!("{prefix}{tail}🌳")))
        );
        assert_eq!(plain_windows_candidate(&format!("{short}x")), None);
    }
}

#[derive(Clone)]
pub(crate) enum EnvironmentChange {
    Set {
        name: OsString,
        value: OsString,
        record_value: bool,
    },
    // Part of the persisted protocol; the current starter only adds overrides.
    #[allow(dead_code)]
    Remove(OsString),
}

/// Requested limits only. Recording these numbers does not prove enforcement.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct CapturePolicy {
    pub(crate) stdout_bytes: usize,
    pub(crate) stderr_bytes: usize,
    pub(crate) total_millis: u64,
    pub(crate) drain_millis: u64,
    pub(crate) cleanup_millis: u64,
}

#[derive(Clone)]
pub(crate) struct ReleaseCommand {
    name: String,
    program: OsString,
    arguments: Vec<OsString>,
    cwd: PathBuf,
    environment: Vec<EnvironmentChange>,
    policy: CapturePolicy,
}

impl ReleaseCommand {
    pub(crate) fn new(
        name: String,
        program: OsString,
        arguments: Vec<OsString>,
        cwd: PathBuf,
        environment: Vec<EnvironmentChange>,
        policy: CapturePolicy,
    ) -> Result<Self> {
        if name.is_empty() || name.len() > 128 || program.is_empty() {
            bail!("release command requires a bounded name and a nonempty program");
        }
        if !cwd.is_absolute() {
            bail!("release command cwd must be an explicit absolute path");
        }
        if policy.total_millis == 0 || policy.drain_millis == 0 || policy.cleanup_millis == 0 {
            bail!("release command deadlines must be nonzero");
        }
        Ok(Self {
            name,
            program,
            arguments,
            cwd,
            environment,
            policy,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn program(&self) -> &OsStr {
        &self.program
    }

    pub(crate) fn arguments(&self) -> &[OsString] {
        &self.arguments
    }

    pub(crate) fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub(crate) fn environment(&self) -> &[EnvironmentChange] {
        &self.environment
    }

    pub(crate) fn policy(&self) -> CapturePolicy {
        self.policy
    }

    fn check_record_budget(&self, limit: usize) -> Result<()> {
        // Bound construction of the lossless recorded view before allocating
        // its hex/display strings. The later JSON writer enforces exact bytes.
        let mut size = self.name.len();
        let mut account = |value: &OsStr| -> Result<()> {
            size = size
                .checked_add(value.as_encoded_bytes().len())
                .and_then(|value| value.checked_add(32))
                .context("release command request size overflow")?;
            if size > limit {
                bail!("release command request exceeds its journal input budget");
            }
            Ok(())
        };
        account(&self.program)?;
        account(self.cwd.as_os_str())?;
        for value in &self.arguments {
            account(value)?;
        }
        for change in &self.environment {
            match change {
                EnvironmentChange::Set { name, value, .. } => {
                    account(name)?;
                    account(value)?;
                }
                EnvironmentChange::Remove(name) => account(name)?,
            }
        }
        Ok(())
    }

    fn recorded(&self) -> RecordedRequest {
        RecordedRequest {
            name: self.name().to_owned(),
            program: NativeString::from_os(&self.program),
            arguments: self
                .arguments
                .iter()
                .map(|v| NativeString::from_os(v))
                .collect(),
            cwd: NativeString::from_os(self.cwd.as_os_str()),
            environment_policy: "inherit_with_ordered_changes",
            inherited_environment_values: "not_recorded",
            inherited_environment_identity: "unknown",
            environment: self
                .environment
                .iter()
                .map(RecordedEnvironmentChange::from)
                .collect(),
            requested_policy: self.policy(),
        }
    }
}

/// Lossless native units are authority; display is optional and never lossy.
#[derive(Debug, Serialize)]
pub(crate) struct NativeString {
    encoding: &'static str,
    units_hex: String,
    display: Option<String>,
}

impl NativeString {
    pub(crate) fn from_os(value: &OsStr) -> Self {
        #[cfg(unix)]
        let (encoding, units_hex) = {
            use std::os::unix::ffi::OsStrExt;
            ("unix_bytes", hex(value.as_bytes()))
        };
        #[cfg(windows)]
        let (encoding, units_hex) = {
            use std::os::windows::ffi::OsStrExt;
            let bytes: Vec<_> = value.encode_wide().flat_map(u16::to_le_bytes).collect();
            ("windows_utf16_le", hex(&bytes))
        };
        #[cfg(not(any(unix, windows)))]
        compile_error!("release command native-string evidence supports Unix and Windows");
        Self {
            encoding,
            units_hex,
            display: value.to_str().map(str::to_owned),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum RecordedEnvironmentChange {
    Set {
        name: NativeString,
        value: Option<NativeString>,
        value_redacted: bool,
    },
    Remove {
        name: NativeString,
    },
}

impl From<&EnvironmentChange> for RecordedEnvironmentChange {
    fn from(change: &EnvironmentChange) -> Self {
        match change {
            EnvironmentChange::Set {
                name,
                value,
                record_value,
            } => Self::Set {
                name: NativeString::from_os(name),
                value: (*record_value).then(|| NativeString::from_os(value)),
                value_redacted: !*record_value,
            },
            EnvironmentChange::Remove(name) => Self::Remove {
                name: NativeString::from_os(name),
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct RecordedRequest {
    name: String,
    program: NativeString,
    arguments: Vec<NativeString>,
    cwd: NativeString,
    environment_policy: &'static str,
    inherited_environment_values: &'static str,
    inherited_environment_identity: &'static str,
    environment: Vec<RecordedEnvironmentChange>,
    requested_policy: CapturePolicy,
}

/// Supplied by the existing source owner; this journal does not re-prove Git.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SourceBinding {
    pub(crate) source_commit: String,
    pub(crate) source_tree: String,
    pub(crate) selected_version: String,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct JournalLimits {
    pub(crate) commands: u32,
    pub(crate) request_bytes: usize,
    pub(crate) completion_bytes: usize,
}

#[derive(Debug, Serialize)]
struct Timestamp {
    unix_seconds: u64,
    subsecond_nanoseconds: u32,
}

impl Timestamp {
    fn now() -> Result<Self> {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("recording release command time")?;
        Ok(Self {
            unix_seconds: elapsed.as_secs(),
            subsecond_nanoseconds: elapsed.subsec_nanos(),
        })
    }
}

#[derive(Debug, Serialize)]
struct IntentRecord<'a> {
    schema_version: u32,
    kind: &'static str,
    state: &'static str,
    id: u32,
    recorded_at: Timestamp,
    source: &'a SourceBinding,
    request: RecordedRequest,
    launch_evidence: &'static str,
    custody_evidence: &'static str,
    package_first_qualified: bool,
}

pub(crate) struct CommandJournal {
    root: PathBuf,
    source: SourceBinding,
    limits: JournalLimits,
    next_id: u32,
    failed_recording: bool,
}

impl CommandJournal {
    /// `artifact_root` must already be the provenance owner's retained root.
    /// A new namespace prevents accidental append/reuse of another execution.
    pub(crate) fn create(
        artifact_root: &Path,
        source: SourceBinding,
        limits: JournalLimits,
    ) -> Result<Self> {
        if limits.commands == 0 || limits.request_bytes == 0 || limits.completion_bytes == 0 {
            bail!("release command journal limits must be nonzero");
        }
        for identity in [&source.source_commit, &source.source_tree] {
            if identity.len() != 40 || !identity.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("release command source binding requires full Git identities");
            }
        }
        if source.selected_version.len() > 256 {
            bail!("selected release version exceeds the journal input budget");
        }
        semver::Version::parse(&source.selected_version)
            .context("release command source binding requires an exact selected version")?;
        let artifact_root = plain_canonical_path(
            fs::canonicalize(artifact_root)
                .context("canonicalizing retained release artifact root")?,
        );
        let root = artifact_root.join("commands");
        fs::create_dir(&root).context("release command journal must be newly owned")?;
        Ok(Self {
            root,
            source,
            limits,
            next_id: 1,
            failed_recording: false,
        })
    }

    pub(crate) fn begin(&mut self, request: ReleaseCommand) -> Result<PendingCommand> {
        if self.failed_recording {
            bail!("release command journal has an incomplete recording failure");
        }
        if self.next_id > self.limits.commands {
            bail!("release command journal reached its command limit");
        }
        request.check_record_budget(self.limits.request_bytes)?;
        let id = self.next_id;
        let intent = IntentRecord {
            schema_version: 1,
            kind: "local-release-command",
            state: "intent_recorded",
            id,
            recorded_at: Timestamp::now()?,
            source: &self.source,
            request: request.recorded(),
            launch_evidence: "unknown",
            custody_evidence: "unknown",
            package_first_qualified: false,
        };
        let raw = json_bytes(&intent, self.limits.request_bytes)?;
        let directory = self.root.join(format!("{id:08}"));
        self.failed_recording = true;
        fs::create_dir(&directory).context("creating release command entry")?;
        write_atomic_new(&directory.join("intent.json"), &raw)?;
        self.next_id = self
            .next_id
            .checked_add(1)
            .context("release command id overflow")?;
        self.failed_recording = false;
        Ok(PendingCommand {
            id,
            directory,
            request,
            intent_sha256: sha256(&raw),
            intent_bytes: raw.len(),
            completion_limit: self.limits.completion_bytes,
            intent_time: Instant::now(),
        })
    }
}

/// Owns the exact request supplied to `begin`; adapters receive only a borrow.
/// Dropping this value leaves intent, with no affirmative launch/completion fact.
pub(crate) struct PendingCommand {
    id: u32,
    directory: PathBuf,
    request: ReleaseCommand,
    intent_sha256: String,
    intent_bytes: usize,
    completion_limit: usize,
    intent_time: Instant,
}

pub(crate) struct CommandObservation {
    pub(crate) stdout_limit_exceeded: bool,
    pub(crate) stderr_limit_exceeded: bool,
    pub(crate) natural_status: Option<ExitStatus>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    failure: Option<anyhow::Error>,
    pub(crate) capture_enforcement_evidence: &'static str,
}

impl CommandObservation {
    pub(crate) fn natural(status: ExitStatus, stdout: Vec<u8>, stderr: Vec<u8>) -> Self {
        Self {
            natural_status: Some(status),
            stdout,
            stderr,
            failure: None,
            stdout_limit_exceeded: false,
            stderr_limit_exceeded: false,
            capture_enforcement_evidence: "unknown_pending_backend_report",
        }
    }

    pub(crate) fn failed(
        error: anyhow::Error,
        natural_status: Option<ExitStatus>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    ) -> Self {
        Self {
            natural_status,
            stdout,
            stderr,
            failure: Some(error),
            stdout_limit_exceeded: false,
            stderr_limit_exceeded: false,
            capture_enforcement_evidence: "unknown_pending_backend_report",
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "platform", rename_all = "snake_case")]
enum NativeStatus {
    #[cfg(unix)]
    Unix {
        code: Option<i32>,
        signal: Option<i32>,
        core_dumped: bool,
    },
    #[cfg(windows)]
    Windows { code: u32 },
}

impl NativeStatus {
    fn from_status(status: ExitStatus) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            Self::Unix {
                code: status.code(),
                signal: status.signal(),
                core_dumped: status.core_dumped(),
            }
        }
        #[cfg(windows)]
        {
            // Windows always has an exit code. Preserve its unsigned bit pattern.
            Self::Windows {
                code: status.code().expect("Windows exit status has a code") as u32,
            }
        }
    }
}

#[derive(Debug, Serialize)]
struct OutputArtifact {
    path: String,
    observed_bytes: usize,
    retained_bytes: usize,
    sha256: String,
    capture_limit_exceeded: bool,
    truncated_by_journal: bool,
}

#[derive(Debug, Serialize)]
struct CompletionRecord {
    schema_version: u32,
    kind: &'static str,
    state: &'static str,
    id: u32,
    // Integrity of the public/redacted intent file, not an execution-custody key.
    intent_sha256: String,
    recorded_at: Timestamp,
    elapsed_since_intent_millis: u128,
    natural_status: Option<NativeStatus>,
    observed_failure: Option<String>,
    observed_failure_text_truncated: bool,
    stdout: OutputArtifact,
    stderr: OutputArtifact,
    launch_evidence: &'static str,
    custody_evidence: &'static str,
    capture_enforcement_evidence: &'static str,
    package_first_qualified: bool,
}

pub(crate) struct RecordedObservation {
    request: ReleaseCommand,
    completion_path: PathBuf,
    intent_sha256: String,
    natural_status: Option<ExitStatus>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    artifacts: Vec<RetainedArtifact>,
}

impl RecordedObservation {
    pub(crate) fn request(&self) -> &ReleaseCommand {
        &self.request
    }
    pub(crate) fn completion_path(&self) -> &Path {
        &self.completion_path
    }
    pub(crate) fn intent_sha256(&self) -> &str {
        &self.intent_sha256
    }
    pub(crate) fn natural_status(&self) -> Option<ExitStatus> {
        self.natural_status
    }
    pub(crate) fn stdout(&self) -> &[u8] {
        &self.stdout
    }
    pub(crate) fn stderr(&self) -> &[u8] {
        &self.stderr
    }

    pub(crate) fn verify_artifacts(&self) -> Result<()> {
        for artifact in &self.artifacts {
            artifact.verify()?;
        }
        Ok(())
    }
}

/// Reconcile an entire ordered plan against its existing journal and verify
/// the retained artifacts before projecting each slot. This does not infer
/// process or release qualification and grants no new path or byte authority.
pub(crate) fn reconcile_observations<T>(
    root: &Path,
    journal_name: &str,
    ordered_names: &[&str],
    observations: &[RecordedObservation],
    project: impl Fn(&RecordedObservation) -> Result<T>,
) -> Result<Vec<T>> {
    if !observations
        .iter()
        .map(|obs| obs.request().name())
        .eq(ordered_names.iter().copied())
    {
        bail!("{journal_name} observations do not match the complete ordered plan");
    }
    let commands = plain_canonical_path(fs::canonicalize(root)?).join("commands");
    // begin() owns a fresh namespace. Reconcile disk, not only the returned
    // handles: an orphan intent or an unrelated entry must not disappear.
    if !fs::symlink_metadata(&commands)?.is_dir() {
        bail!("{journal_name} journal is not an owned directory");
    }
    let mut seen = 0;
    for entry in fs::read_dir(&commands)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir()
            || !observations
                .iter()
                .any(|o| o.completion_path().parent() == Some(entry.path().as_path()))
        {
            bail!(
                "unexpected entry in {journal_name} journal: {}",
                entry.path().display()
            );
        }
        seen += 1;
    }
    if seen != ordered_names.len() {
        bail!("missing {journal_name} journal entry");
    }
    for (index, observed) in observations.iter().enumerate() {
        if observed.completion_path()
            != commands
                .join(format!("{:08}", index + 1))
                .join("completion.json")
        {
            bail!("{journal_name} completion does not belong to its planned journal slot");
        }
    }
    observations
        .iter()
        .map(|obs| {
            let result = || {
                obs.verify_artifacts()
                    .with_context(|| format!("verifying {}", obs.completion_path().display()))?;
                project(obs)
            };
            result().with_context(|| {
                format!(
                    "projecting {journal_name} command {} from retained evidence {}",
                    obs.request().name(),
                    obs.completion_path().display()
                )
            })
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub(crate) struct ChannelDigest {
    bytes: usize,
    sha256: String,
    utf8: bool,
}

/// One journal's ordered slice of a multi-journal whole run. The receipt
/// binds slices in the given journey order under a single file.
#[derive(Clone, Copy)]
pub(crate) struct JournalSlice<'a> {
    pub(crate) name: &'a str,
    pub(crate) root: &'a Path,
    pub(crate) ordered_names: &'a [&'a str],
    pub(crate) observations: &'a [RecordedObservation],
}

#[derive(Debug, Serialize)]
pub(crate) struct WholeRunOperation {
    pub(crate) journal: String,
    pub(crate) name: String,
    pub(crate) intent_sha256: String,
    pub(crate) completion_sha256: String,
    pub(crate) exit_code: Option<i32>,
    pub(crate) success: bool,
    pub(crate) stdout: ChannelDigest,
    pub(crate) stderr: ChannelDigest,
}

#[derive(Debug, Serialize)]
struct WholeRunReceipt {
    schema_version: u32,
    kind: &'static str,
    state: &'static str,
    operation_count: usize,
    operations: Vec<WholeRunOperation>,
    whole_run_sha256: String,
    launch_evidence: &'static str,
    custody_evidence: &'static str,
    package_first_qualified: bool,
}

pub(crate) fn channel_digest(raw: &[u8]) -> ChannelDigest {
    ChannelDigest {
        bytes: raw.len(),
        sha256: sha256(raw),
        utf8: std::str::from_utf8(raw).is_ok(),
    }
}

fn reconcile_journals(journals: &[JournalSlice<'_>]) -> Result<Vec<WholeRunOperation>> {
    if journals.is_empty() {
        bail!("whole-run receipt requires at least one journal");
    }
    let mut labels = std::collections::BTreeSet::new();
    let mut roots = std::collections::BTreeSet::new();
    for journal in journals {
        if journal.name.is_empty() || journal.ordered_names.is_empty() {
            bail!(
                "{} whole-run receipt requires a nonempty ordered plan",
                journal.name
            );
        }
        if !labels.insert(journal.name) {
            bail!("duplicate journal {} in whole-run receipt", journal.name);
        }
        let root = fs::canonicalize(journal.root)
            .with_context(|| format!("resolving {} journal root", journal.name))?;
        if !roots.insert(root) {
            bail!(
                "duplicate journal root for {} in whole-run receipt",
                journal.name
            );
        }
    }
    let mut operations = Vec::new();
    for journal in journals {
        let journal_name = journal.name;
        let mut ops = reconcile_observations(
            journal.root,
            journal_name,
            journal.ordered_names,
            journal.observations,
            |obs| {
                let status = obs.natural_status().with_context(|| {
                    format!(
                        "{journal_name} command {} has no natural status; whole-run receipt refused",
                        obs.request().name()
                    )
                })?;
                let completion = fs::read(obs.completion_path()).with_context(|| {
                    format!(
                        "reading completion for whole-run receipt {}",
                        obs.completion_path().display()
                    )
                })?;
                Ok(WholeRunOperation {
                    journal: journal_name.to_owned(),
                    name: obs.request().name().to_owned(),
                    intent_sha256: obs.intent_sha256().to_owned(),
                    completion_sha256: sha256(&completion),
                    exit_code: status.code(),
                    success: status.success(),
                    stdout: channel_digest(obs.stdout()),
                    stderr: channel_digest(obs.stderr()),
                })
            },
        )?;
        operations.append(&mut ops);
    }
    Ok(operations)
}

fn whole_run_receipt(operations: Vec<WholeRunOperation>) -> WholeRunReceipt {
    let mut whole = String::new();
    for op in &operations {
        whole.push_str(&format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{:?}\n",
            op.journal,
            op.name,
            op.intent_sha256,
            op.completion_sha256,
            op.stdout.sha256,
            op.stderr.sha256,
            op.exit_code
        ));
    }
    WholeRunReceipt {
        schema_version: 1,
        kind: "local-release-whole-run",
        state: "reconciled",
        operation_count: operations.len(),
        whole_run_sha256: sha256(whole.as_bytes()),
        operations,
        launch_evidence: "unknown_pending_backend_report",
        custody_evidence: "unknown_pending_backend_report",
        package_first_qualified: false,
    }
}

/// Cross-operation receipt binding every reconciled operation's intent,
/// completion and raw (possibly non-UTF8) channels. Written once; a second
/// write or any tampered retained channel refuses verification.
pub(crate) fn write_whole_run_receipt(
    root: &Path,
    journal_name: &str,
    ordered_names: &[&str],
    observations: &[RecordedObservation],
) -> Result<PathBuf> {
    write_multi_journal_whole_run_receipt(
        root,
        &[JournalSlice {
            name: journal_name,
            root,
            ordered_names,
            observations,
        }],
    )
}

pub(crate) fn verify_whole_run_receipt(
    root: &Path,
    journal_name: &str,
    ordered_names: &[&str],
    observations: &[RecordedObservation],
) -> Result<()> {
    verify_multi_journal_whole_run_receipt(
        root,
        &[JournalSlice {
            name: journal_name,
            root,
            ordered_names,
            observations,
        }],
    )
}

/// Single receipt for a whole run spanning several journals (for example
/// install, init and starter under one provenance root). One file is written
/// at `receipt_root`; no per-journal receipt is produced. Written once; a
/// second write or any tampered retained channel in any journal refuses
/// verification. `package_first_qualified` stays false.
pub(crate) fn write_multi_journal_whole_run_receipt(
    receipt_root: &Path,
    journals: &[JournalSlice<'_>],
) -> Result<PathBuf> {
    let receipt = whole_run_receipt(reconcile_journals(journals)?);
    let limit = 65_536 + receipt.operations.len() * 8192;
    let raw = json_bytes(&receipt, limit)?;
    let path = receipt_root.join("whole-run-receipt.json");
    write_atomic_new(&path, &raw)?;
    Ok(path)
}

pub(crate) fn verify_multi_journal_whole_run_receipt(
    receipt_root: &Path,
    journals: &[JournalSlice<'_>],
) -> Result<()> {
    verify_whole_run_operations(receipt_root, reconcile_journals(journals)?)
}

/// Both the live journal and the qualification reader supply their own
/// reconciled operations. Neither trusts digests declared by the receipt.
pub(crate) fn verify_whole_run_operations(
    receipt_root: &Path,
    operations: Vec<WholeRunOperation>,
) -> Result<()> {
    let receipt = whole_run_receipt(operations);
    let path = receipt_root.join("whole-run-receipt.json");
    let actual: serde_json::Value = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("reading {}", path.display()))?,
    )
    .with_context(|| format!("parsing {}", path.display()))?;
    let expected =
        serde_json::to_value(&receipt).context("serializing expected whole-run receipt")?;
    if actual != expected {
        for (slot, operation) in receipt.operations.iter().enumerate() {
            let path = format!("/operations/{slot}");
            if actual.pointer(&path) != expected.pointer(&path) {
                bail!(
                    "whole-run receipt does not bind {} command `{}` at slot {}",
                    operation.journal,
                    operation.name,
                    slot + 1
                );
            }
        }
        bail!("whole-run receipt does not match reconciled operations");
    }
    Ok(())
}

#[derive(Clone)]
struct RetainedArtifact {
    path: PathBuf,
    bytes: usize,
    sha256: String,
}

impl RetainedArtifact {
    fn verify(&self) -> Result<()> {
        let metadata = fs::symlink_metadata(&self.path)
            .with_context(|| format!("reading release command artifact {}", self.path.display()))?;
        let expected_bytes =
            u64::try_from(self.bytes).context("command artifact byte count overflow")?;
        if !metadata.file_type().is_file() || metadata.len() != expected_bytes {
            bail!(
                "release command artifact type/length changed: {}",
                self.path.display()
            );
        }
        let limit = expected_bytes
            .checked_add(1)
            .context("command artifact read bound overflow")?;
        let mut input = File::open(&self.path)?.take(limit);
        let mut digest = Sha256::new();
        let mut bytes = 0_u64;
        let mut buffer = [0_u8; 8192];
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            bytes += count as u64;
            digest.update(&buffer[..count]);
        }
        if bytes != expected_bytes || hex(&digest.finalize()) != self.sha256 {
            bail!(
                "release command artifact bytes changed: {}",
                self.path.display()
            );
        }
        Ok(())
    }
}

impl PendingCommand {
    pub(crate) fn request(&self) -> &ReleaseCommand {
        &self.request
    }

    /// Individual records are not a custody report. Even a natural zero
    /// status cannot attest to complete descendant cleanup.
    pub(crate) fn complete(
        self,
        mut observation: CommandObservation,
    ) -> Result<RecordedObservation> {
        let persisted = self.persist(&observation);
        if let Some(original) = observation.failure.take() {
            return match persisted {
                Ok(_) => Err(original),
                Err(recording) => Err(original.context(format!(
                    "also failed to retain release command observation: {recording:#}"
                ))),
            };
        }
        let artifacts = persisted?;
        Ok(RecordedObservation {
            request: self.request,
            completion_path: self.directory.join("completion.json"),
            intent_sha256: self.intent_sha256.clone(),
            natural_status: observation.natural_status,
            stdout: observation.stdout,
            stderr: observation.stderr,
            artifacts,
        })
    }

    fn persist(&self, observation: &CommandObservation) -> Result<Vec<RetainedArtifact>> {
        let intent = RetainedArtifact {
            path: self.directory.join("intent.json"),
            bytes: self.intent_bytes,
            sha256: self.intent_sha256.clone(),
        };
        intent.verify()?;
        let stdout = self.write_output(
            "stdout.bin",
            &observation.stdout,
            self.request.policy.stdout_bytes,
            observation.stdout_limit_exceeded,
        )?;
        let stderr = self.write_output(
            "stderr.bin",
            &observation.stderr,
            self.request.policy.stderr_bytes,
            observation.stderr_limit_exceeded,
        )?;
        let exceeds_policy = stdout.truncated_by_journal || stderr.truncated_by_journal;
        let mut artifacts = vec![
            intent,
            RetainedArtifact {
                path: self.directory.join("stdout.bin"),
                bytes: stdout.retained_bytes,
                sha256: stdout.sha256.clone(),
            },
            RetainedArtifact {
                path: self.directory.join("stderr.bin"),
                bytes: stderr.retained_bytes,
                sha256: stderr.sha256.clone(),
            },
        ];
        let failure_text = observation.failure.as_ref().map(bounded_error_text);
        let record = CompletionRecord {
            schema_version: 1,
            kind: "local-release-command",
            state: "observation_recorded",
            id: self.id,
            intent_sha256: self.intent_sha256.clone(),
            recorded_at: Timestamp::now()?,
            elapsed_since_intent_millis: self.intent_time.elapsed().as_millis(),
            natural_status: observation.natural_status.map(NativeStatus::from_status),
            observed_failure: failure_text.as_ref().map(|(text, _)| text.clone()),
            observed_failure_text_truncated: failure_text
                .as_ref()
                .is_some_and(|(_, truncated)| *truncated),
            stdout,
            stderr,
            launch_evidence: "unknown_pending_backend_report",
            custody_evidence: "unknown_pending_backend_report",
            capture_enforcement_evidence: observation.capture_enforcement_evidence,
            package_first_qualified: false,
        };
        let raw = json_bytes(&record, self.completion_limit)?;
        write_atomic_new(&self.directory.join("completion.json"), &raw)?;
        artifacts.push(RetainedArtifact {
            path: self.directory.join("completion.json"),
            bytes: raw.len(),
            sha256: sha256(&raw),
        });
        if exceeds_policy {
            bail!(
                "release command observation exceeded its recorded capture policy; bounded raw evidence retained"
            );
        }
        Ok(artifacts)
    }

    fn write_output(
        &self,
        name: &str,
        raw: &[u8],
        limit: usize,
        capture_limit_exceeded: bool,
    ) -> Result<OutputArtifact> {
        let retained = &raw[..raw.len().min(limit)];
        write_exclusive(&self.directory.join(name), retained)?;
        Ok(OutputArtifact {
            path: format!("commands/{:08}/{name}", self.id),
            // Both backends request at most one byte beyond the remaining
            // budget. That probe byte was read and discarded before journaling.
            // This counts bytes actually read, never the total child output.
            observed_bytes: raw.len() + usize::from(capture_limit_exceeded),
            capture_limit_exceeded,
            retained_bytes: retained.len(),
            sha256: sha256(retained),
            truncated_by_journal: retained.len() != raw.len(),
        })
    }
}

fn json_bytes(value: &impl Serialize, limit: usize) -> Result<Vec<u8>> {
    struct BoundedBytes {
        bytes: Vec<u8>,
        limit: usize,
    }
    impl Write for BoundedBytes {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > self.limit.saturating_sub(self.bytes.len()) {
                return Err(io::Error::other(
                    "release command record exceeds its journal byte limit",
                ));
            }
            self.bytes.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = BoundedBytes {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer_pretty(&mut output, value)
        .context("serializing release command record")?;
    output
        .write_all(b"\n")
        .context("terminating release command record")?;
    Ok(output.bytes)
}

fn bounded_error_text(error: &anyhow::Error) -> (String, bool) {
    struct BoundedText {
        text: String,
        truncated: bool,
    }
    impl fmt::Write for BoundedText {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            let capacity = 8192_usize.saturating_sub(self.text.len());
            if text.len() <= capacity {
                self.text.push_str(text);
                return Ok(());
            }
            let mut end = capacity;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            self.text.push_str(&text[..end]);
            self.truncated = true;
            Err(fmt::Error)
        }
    }
    let mut output = BoundedText {
        text: String::new(),
        truncated: false,
    };
    let _ = fmt::write(&mut output, format_args!("{error:#}"));
    (output.text, output.truncated)
}

pub(crate) fn write_atomic_new(path: &Path, raw: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .context("release command artifact has no parent")?;
    let mut pending = tempfile::NamedTempFile::new_in(parent)
        .context("creating pending release command record")?;
    pending
        .write_all(raw)
        .context("writing pending release command record")?;
    pending
        .as_file()
        .sync_all()
        .context("flushing pending release command record")?;
    pending
        .persist_noclobber(path)
        .with_context(|| format!("publishing new release command record {}", path.display()))?;
    Ok(())
}

fn write_exclusive(path: &Path, raw: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating new release command artifact {}", path.display()))?;
    file.write_all(raw)
        .with_context(|| format!("writing release command artifact {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("flushing release command artifact {}", path.display()))?;
    Ok(())
}

pub(crate) fn sha256(raw: &[u8]) -> String {
    hex(&Sha256::digest(raw))
}

fn hex(raw: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(raw.len() * 2);
    for &byte in raw {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}
