//! Executed proof selection (#1058, parent #998).
//!
//! Selection is proven against actual compiled test executables obtained
//! from Cargo (`cargo test --no-run --message-format=json`) and enumerated
//! with the harness's own `--list`, never by scanning source for `fn`
//! names. A receipt binds the command to source/tree, toolchain, profile,
//! features, executable identity, selected test IDs, counts, the terminal
//! child status, and the raw-output file. Zero, helper-only, wrong-module,
//! cfg-disabled, and ignored-only selections are rejected; a failing child
//! cannot be hidden behind a successful wrapper because this runner spawns
//! the test executable directly and checks both its exit status and the
//! retained harness outcomes.

// Shared `cargo test` flag table (#1058 unification). The accept set for
// the supported selectors in `parse` is read from `crate::cargo_flags`, the
// single source shared with the static validator (`xtask::cargo_flags`,
// landed by #1261). The explicit reject lists (`REJECTED_TARGET_SELECTORS`,
// `REJECTED_PROFILE_SHORTCUTS`, `is_rejected_flag`) are consumed by the
// validator-side agreement test: this runner rejects every non-supported
// `-`/`--*` token through one catch-all, so those lists stay exact subsets
// of its rejections without being named here. The `--flag=value` forms and
// the post-`--` handling stay runner-local: the runner accepts the `=`
// forms of the supported value flags (which the validator conservatively
// rejects). Post-`--`, both accept only `--exact` and the display-only
// `--nocapture` (forwarded to the child; it cannot change selection) and
// reject every other harness passthrough.
use crate::cargo_flags;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum ProofError {
    Malformed(String),
    UndeclaredFeature(String),
    BuildFailed(String),
    NoTestExecutable,
    UnsupportedHarness(String),
    UnsupportedFlag(String),
    ZeroSelection(String),
    IgnoredOnly(String),
    ChildFailed { code: Option<i32>, detail: String },
    InconsistentReceipt(String),
    Io(String),
}

impl std::fmt::Display for ProofError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(m) => write!(f, "malformed proof command: {m}"),
            Self::UndeclaredFeature(m) => write!(f, "undeclared feature: {m}"),
            Self::BuildFailed(m) => write!(f, "cargo build of test executables failed: {m}"),
            Self::NoTestExecutable => write!(f, "cargo produced no test executable"),
            Self::UnsupportedHarness(m) => write!(f, "unsupported test harness: {m}"),
            Self::UnsupportedFlag(m) => write!(
                f,
                "unsupported cargo test flag: {m} (supported: {}; harness: --exact/--nocapture after `--`)",
                cargo_flags::SUPPORTED_SUMMARY
            ),
            Self::ZeroSelection(m) => write!(f, "zero tests selected: {m}"),
            Self::IgnoredOnly(m) => write!(f, "ignored-only selection: {m}"),
            Self::ChildFailed { code, detail } => {
                write!(f, "test child failed (exit {code:?}): {detail}")
            }
            Self::InconsistentReceipt(m) => write!(f, "inconsistent receipt: {m}"),
            Self::Io(m) => write!(f, "io: {m}"),
        }
    }
}
impl std::error::Error for ProofError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Counts {
    pub selected: usize,
    pub executed: usize,
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutableIdentity {
    pub path: String,
    pub digest: String,
    pub len: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutableRun {
    /// Actual private libtest outcome file used for this invocation, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logfile: Option<String>,
    /// Selected IDs enumerated with libtest's --ignored --list before execution.
    /// An absent inventory denotes a historical receipt with unknown ignore intent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed_ignored_ids: Option<Vec<String>>,
    pub selected_test_ids: Vec<String>,
    /// Bytes written by the runner for this invocation, including its header.
    pub output_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofReceipt {
    pub command_argv: Vec<String>,
    pub source_tree: String,
    pub toolchain: String,
    pub profile: Option<String>,
    pub features: Vec<String>,
    pub executables: Vec<ExecutableIdentity>,
    /// In execution order, paired with `executables`.
    #[serde(default)]
    pub runs: Option<Vec<ExecutableRun>>,
    pub selected_test_ids: Vec<String>,
    pub counts: Counts,
    pub child_exit_code: Option<i32>,
    pub terminal_status: String,
    #[serde(default)]
    pub separate_process_streams: bool,
    pub raw_output_ref: String,
    /// SHA-256 of the exact retained log bytes, not just the terminal counts.
    pub raw_output_sha256: String,
    #[serde(default)]
    pub include_ignored: bool,
}

impl ProofReceipt {
    /// Re-validate the retained log's byte identity and terminal counts.
    /// The digest detects substituted logs; it is not a signature or a
    /// substitute for checking the candidate's source and build identity.
    pub fn validate_against_output(&self, raw_output: &str) -> Result<(), ProofError> {
        self.validate_output(raw_output, false)
    }

    /// Require the retained pre-run ignored listing and selected ignored IDs
    /// for every executable, including an empty listing where applicable.
    pub fn validate_ignore_intent(&self, raw_output: &str) -> Result<(), ProofError> {
        self.validate_output(raw_output, true)
    }

    fn validate_output(&self, raw_output: &str, require_listing: bool) -> Result<(), ProofError> {
        if self.raw_output_sha256 != raw_output_digest(raw_output) {
            return Err(ProofError::InconsistentReceipt(
                "raw output SHA-256 mismatch".into(),
            ));
        }
        if let Some(runs) = self
            .runs
            .as_ref()
            .filter(|runs| runs.iter().any(|run| run.logfile.is_some()))
        {
            if !self.separate_process_streams || runs.iter().any(|run| run.logfile.is_none()) {
                return Err(ProofError::InconsistentReceipt(
                    "inconsistent libtest logfile format".into(),
                ));
            }
            let rows = validate_executable_runs(self, raw_output, require_listing)?;
            validate_counts(self, &rows)
        } else {
            validate_counts(self, &parse_result_rows(raw_output)?)?;
            validate_executable_runs(self, raw_output, require_listing).map(|_| ())
        }
    }

    /// Proof for one identity (source/toolchain/profile/features/
    /// executables/command) must not be relabeled for another.
    pub fn matches_identity(&self, other: &ProofReceipt) -> bool {
        self.command_argv == other.command_argv
            && self.include_ignored == other.include_ignored
            && self.source_tree == other.source_tree
            && self.toolchain == other.toolchain
            && self.profile == other.profile
            && self.features == other.features
            && self.executables == other.executables
    }
}

fn raw_output_digest(raw_output: &str) -> String {
    format!("{:x}", Sha256::digest(raw_output.as_bytes()))
}

pub struct ProofSpec {
    pub root: PathBuf,
    pub command: String,
    /// Unused path where the attempt will retain its raw child output.
    pub raw_output_path: PathBuf,
    pub include_ignored: bool,
}

#[derive(Default, Debug)]
struct Parsed {
    package: Option<String>,
    manifest_path: Option<String>,
    features: Vec<String>,
    profile: Option<String>,
    test_target: Option<String>,
    lib: bool,
    doc: bool,
    filter: Option<String>,
    exact: bool,
    nocapture: bool,
}

impl Parsed {
    fn selects(&self, name: &str) -> bool {
        match self.filter.as_deref() {
            None => true,
            Some(filter) if self.exact => name == filter,
            Some(filter) => name.contains(filter),
        }
    }
}

pub(crate) fn tokenize(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in command.chars() {
        match ch {
            '"' => quoted = !quoted,
            ch if ch.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            ch => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn parse(tokens: &[String]) -> Result<Parsed, ProofError> {
    if tokens.len() < 2 || tokens[0] != "cargo" || tokens[1] != "test" {
        return Err(ProofError::Malformed(tokens.join(" ")));
    }
    let mut p = Parsed::default();
    let mut selectors = cargo_flags::SelectorUse::default();
    let mut record = |flag: &str| {
        selectors
            .record(flag)
            .map_err(|reason| ProofError::UnsupportedFlag(reason.into()))
    };
    let mut filters = Vec::new();
    let mut it = tokens.iter().skip(2).peekable();
    while let Some(tok) = it.next() {
        record(tok)?;
        match tok.as_str() {
            "--" => {
                for rest in it.by_ref() {
                    if rest == "--exact" {
                        p.exact = true;
                    } else if rest == "--nocapture" {
                        p.nocapture = true;
                    } else {
                        // Harness flags affect selection/output; never drop one.
                        return Err(ProofError::UnsupportedFlag(rest.clone()));
                    }
                    record(rest)?;
                }
            }
            // Supported selectors: the accept set is the shared `cargo_flags`
            // table (single source with the static validator). The value/bool
            // dispatch stays runner-local: `Parsed` fields exist only here.
            t if cargo_flags::is_supported_flag(t) => match t {
                "-p" | "--package" => {
                    p.package = Some(
                        it.next()
                            .ok_or_else(|| ProofError::Malformed("-p".into()))?
                            .clone(),
                    )
                }
                "--manifest-path" => {
                    p.manifest_path = Some(
                        it.next()
                            .ok_or_else(|| ProofError::Malformed("--manifest-path".into()))?
                            .clone(),
                    )
                }
                "--features" => {
                    let v = it
                        .next()
                        .ok_or_else(|| ProofError::Malformed("--features".into()))?;
                    p.features
                        .extend(v.split(',').map(|s| s.trim().trim_matches('"').to_string()));
                }
                "--test" => {
                    p.test_target = Some(
                        it.next()
                            .ok_or_else(|| ProofError::Malformed("--test".into()))?
                            .clone(),
                    )
                }
                "--profile" => {
                    p.profile = Some(
                        it.next()
                            .ok_or_else(|| ProofError::Malformed("--profile".into()))?
                            .clone(),
                    )
                }
                _ if cargo_flags::SUPPORTED_BOOL_FLAGS.contains(&t) => p.lib = true,
                _ => unreachable!(
                    "shared flag table lists {t} as supported but the runner maps no field to it"
                ),
            },
            t if t == cargo_flags::HARNESS_ONLY_FLAG => p.doc = true,
            t if t.starts_with("--features=") => {
                let v = t.strip_prefix("--features=").expect("prefix checked");
                if v.is_empty() {
                    return Err(ProofError::Malformed("--features=".into()));
                }
                p.features
                    .extend(v.split(',').map(|s| s.trim().to_string()));
            }
            t if t.starts_with('-') => {
                // `=` forms of the supported value flags above.
                if let Some(v) = t.strip_prefix("--profile=") {
                    if v.is_empty() {
                        return Err(ProofError::Malformed("--profile=".into()));
                    }
                    p.profile = Some(v.to_string());
                } else if let Some(v) = t.strip_prefix("--package=") {
                    if v.is_empty() {
                        return Err(ProofError::Malformed("--package=".into()));
                    }
                    p.package = Some(v.to_string());
                } else if let Some(v) = t.strip_prefix("--manifest-path=") {
                    if v.is_empty() {
                        return Err(ProofError::Malformed("--manifest-path=".into()));
                    }
                    p.manifest_path = Some(v.to_string());
                } else if let Some(v) = t.strip_prefix("--test=") {
                    if v.is_empty() {
                        return Err(ProofError::Malformed("--test=".into()));
                    }
                    p.test_target = Some(v.to_string());
                } else {
                    // Reject, never silently drop: target selectors
                    // (--bin/--bins/--tests/--examples/--example/--benches/
                    // --bench/--all-targets), profile/feature shortcuts
                    // (--release/--all-features/--no-default-features), and
                    // every other unknown `-`/`--*` token (including
                    // `--flag=value` forms) would otherwise change what
                    // Cargo builds/selects while the receipt still claimed
                    // the narrower supported selection above.
                    return Err(ProofError::UnsupportedFlag(t.to_string()));
                }
            }
            t => filters.push(t.trim_matches('"').to_string()),
        }
    }
    if filters.len() > 1 {
        return Err(ProofError::Malformed(format!(
            "cargo accepts one positional test filter, found {}",
            filters.len()
        )));
    }
    if p.exact && filters.is_empty() {
        return Err(ProofError::Malformed("--exact without a filter".into()));
    }
    if p.doc {
        return Err(ProofError::UnsupportedHarness(
            "doctests have no libtest executable; explicit adapter required".into(),
        ));
    }
    p.filter = filters.into_iter().next();
    Ok(p)
}

fn run_capture(
    program: &str,
    args: &[String],
    cwd: &Path,
) -> Result<(Option<i32>, String), ProofError> {
    let out = capture(program, args, cwd)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let text = if out.status.success() {
        stdout.into_owned()
    } else {
        format!(
            "{}\nstdout:\n{stdout}\nstderr:\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )
    };
    Ok((out.status.code(), text))
}

/// Git hooks can export the caller's repository and index even when a
/// command runs elsewhere. Let each child discover Git from its own cwd.
/// Keep user configuration, credentials and the parent environment intact.
pub fn proof_process(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut child = Command::new(program);
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_IMPLICIT_WORK_TREE",
        "GIT_PREFIX",
        "GIT_SHALLOW_FILE",
        "GIT_GRAFT_FILE",
        "GIT_REPLACE_REF_BASE",
    ] {
        child.env_remove(key);
    }
    child
}

fn capture(program: &str, args: &[String], cwd: &Path) -> Result<std::process::Output, ProofError> {
    proof_process(program)
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|e| ProofError::Io(format!("spawn {program}: {e}")))
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Diagnostic {
    Text(String),
    Bytes(Vec<u8>),
}

impl From<Vec<u8>> for Diagnostic {
    fn from(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) => Self::Text(text),
            Err(err) => Self::Bytes(err.into_bytes()),
        }
    }
}

// A single JSON line frames diagnostic data so its contents cannot be
// mistaken for libtest stdout. Preserve non-UTF-8 output even on failure.
#[derive(Serialize, Deserialize)]
struct ProcessRecord {
    exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    abnormal_status: Option<String>,
    stderr: Diagnostic,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome_log: Option<Diagnostic>,
    /// Stock libtest does not escape newlines in ignore reasons.
    #[serde(skip_serializing_if = "Option::is_none")]
    isolated_ignored_records: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    non_utf8_stdout: Option<Vec<u8>>,
}

const PROCESS_PREFIX: &str = "@process ";

fn cargo_metadata(root: &Path, parsed: &Parsed) -> Result<(PathBuf, Vec<String>), ProofError> {
    let mut args = vec![
        "metadata".to_string(),
        "--no-deps".to_string(),
        "--format-version".to_string(),
        "1".to_string(),
    ];
    if let Some(m) = &parsed.manifest_path {
        args.push("--manifest-path".into());
        args.push(root.join(m).display().to_string());
    }
    let (code, text) = run_capture("cargo", &args, root)?;
    if code != Some(0) {
        return Err(ProofError::BuildFailed(format!("cargo metadata: {text}")));
    }
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| ProofError::InconsistentReceipt(e.to_string()))?;
    let packages = value["packages"]
        .as_array()
        .ok_or_else(|| ProofError::InconsistentReceipt("metadata packages".into()))?;
    let chosen = match &parsed.package {
        Some(name) => packages
            .iter()
            .find(|p| p["name"].as_str() == Some(name.as_str())),
        None => {
            // Even a member's --manifest-path returns the whole workspace in
            // packages. Cargo resolves that path and any default-members for us.
            let defaults = value
                .get("workspace_default_members")
                .and_then(|members| members.as_array())
                .ok_or_else(|| {
                    ProofError::InconsistentReceipt("metadata workspace_default_members".into())
                })?;
            let [member] = defaults.as_slice() else {
                return Err(ProofError::Malformed(format!(
                    "specify one package with -p or --package (Cargo selected {} default members)",
                    defaults.len()
                )));
            };
            let id = member.as_str().ok_or_else(|| {
                ProofError::InconsistentReceipt("metadata default package ID".into())
            })?;
            packages
                .iter()
                .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id))
        }
    }
    .ok_or_else(|| ProofError::Malformed("package not found by cargo metadata".into()))?;
    let manifest = PathBuf::from(
        chosen["manifest_path"]
            .as_str()
            .ok_or_else(|| ProofError::InconsistentReceipt("manifest_path".into()))?,
    );
    let features = chosen["features"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    Ok((manifest, features))
}

/// Cargo reports a library's test harness with each declared crate type
/// (`rlib`, `cdylib`, `dylib`, `staticlib`, `proc-macro`) instead of the bare
/// `lib` kind, so every one of those denotes the library target.
fn is_library_kind(kind: &str) -> bool {
    matches!(
        kind,
        "lib" | "rlib" | "cdylib" | "dylib" | "staticlib" | "proc-macro"
    )
}

pub(crate) fn fnv_digest(path: &Path) -> Result<(String, u64), ProofError> {
    let bytes = std::fs::read(path).map_err(|e| ProofError::Io(e.to_string()))?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in &bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Ok((format!("fnv1a64:{hash:016x}"), bytes.len() as u64))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedTest {
    pub name: String,
    pub ignored: bool,
}

fn list_tests(exe: &Path) -> Result<(Vec<ListedTest>, String), ProofError> {
    let list = |extra: &[&str]| -> Result<(Vec<String>, String), ProofError> {
        let mut args: Vec<String> = extra.iter().map(|s| s.to_string()).collect();
        args.push("--list".into());
        let (code, text) = run_capture(&exe.display().to_string(), &args, Path::new("."))?;
        if code != Some(0) {
            return Err(ProofError::UnsupportedHarness(format!(
                "{exe:?} --list exit {code:?}"
            )));
        }
        let names: Vec<String> = text
            .lines()
            .filter_map(|l| l.strip_suffix(": test").map(|s| s.trim().to_string()))
            .collect();
        if names.is_empty() && !text.contains("0 tests") {
            return Err(ProofError::UnsupportedHarness(format!(
                "no libtest listing from {}",
                exe.display()
            )));
        }
        Ok((names, text))
    };
    let (all, _) = list(&[])?;
    let (ignored, transcript) = list(&["--ignored"])?;
    let ignored: BTreeSet<_> = ignored.into_iter().collect();
    Ok((
        all.into_iter()
            .map(|name| ListedTest {
                ignored: ignored.contains(&name),
                name,
            })
            .collect(),
        transcript,
    ))
}

fn parse_result_rows(raw: &str) -> Result<Vec<Counts>, ProofError> {
    raw.lines()
        .filter_map(|line| line.strip_prefix("test result:"))
        .map(|row| parse_result_row(row).map(|(counts, _)| counts))
        .collect()
}

/// Parse one libtest summary after the `test result:` prefix. Filtered tests
/// are separate from the selected tests and are never counted as executed.
pub(crate) fn parse_result_row(row: &str) -> Result<(Counts, usize), ProofError> {
    let invalid = || ProofError::InconsistentReceipt("malformed terminal test result".into());
    let (status, fields) = row.trim_start().split_once(". ").ok_or_else(invalid)?;
    let mut fields = fields.split("; ");
    let mut counter = |label: &str| -> Result<usize, ProofError> {
        let digits = fields
            .next()
            .and_then(|field| field.strip_suffix(label))
            .ok_or_else(invalid)?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        digits.parse().map_err(|_| invalid())
    };
    let passed = counter(" passed")?;
    let failed = counter(" failed")?;
    let ignored = counter(" ignored")?;
    let measured = counter(" measured")?;
    let filtered = counter(" filtered out")?;
    if let Some(timing) = fields.next() {
        let duration = timing
            .strip_prefix("finished in ")
            .and_then(|s| s.strip_suffix('s'))
            .ok_or_else(invalid)?;
        let mut parts = duration.split('.');
        if !parts
            .by_ref()
            .take(2)
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            || parts.next().is_some()
            || fields.next().is_some()
        {
            return Err(invalid());
        }
    }
    if measured != 0 {
        return Err(ProofError::UnsupportedHarness(
            "measured benchmarks in test result".into(),
        ));
    }
    if status != (if failed == 0 { "ok" } else { "FAILED" }) {
        return Err(ProofError::InconsistentReceipt(
            "terminal status disagrees with failed count".into(),
        ));
    }
    let counts = Counts {
        selected: 0,
        passed,
        failed,
        ignored,
        executed: passed.checked_add(failed).ok_or_else(invalid)?,
    };
    Ok((counts, filtered))
}

fn total_counts(rows: &[Counts]) -> Result<(usize, usize, usize), ProofError> {
    rows.iter()
        .try_fold((0usize, 0usize, 0usize), |(p, f, i), row| {
            Some((
                p.checked_add(row.passed)?,
                f.checked_add(row.failed)?,
                i.checked_add(row.ignored)?,
            ))
        })
        .ok_or_else(|| ProofError::InconsistentReceipt("terminal count overflow".into()))
}

fn harness_args(parsed: &Parsed, include_ignored: bool) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(f) = &parsed.filter {
        args.push(f.clone());
    }
    if parsed.exact {
        args.push("--exact".into());
    }
    if parsed.nocapture {
        args.push("--nocapture".into());
    }
    if include_ignored {
        args.push("--include-ignored".into());
    }
    args
}

// Stable libtest writes these records directly to --logfile, independently
// of stdout/stderr. Bound the grammar to ordinary single-token test IDs.
fn legacy_logfile_outcomes(log: &str) -> Result<Vec<(&str, bool)>, ProofError> {
    let invalid = || ProofError::InconsistentReceipt("malformed libtest outcome log".into());
    let rows = log.strip_suffix('\n').ok_or_else(invalid)?;
    rows.lines()
        .map(|line| {
            let (id, ignored) = if let Some(id) = line.strip_prefix("ok ") {
                (id, false)
            } else if let Some(id) = line.strip_prefix("ignored ") {
                (id, true)
            } else if let Some(rest) = line.strip_prefix("ignored: ") {
                let (_, id) = rest.rsplit_once(' ').ok_or_else(invalid)?;
                (id, true)
            } else {
                return Err(invalid());
            };
            if id.is_empty() || id.chars().any(char::is_whitespace) {
                return Err(invalid());
            }
            Ok((id, ignored))
        })
        .collect()
}

// Each probe selects exactly one already-listed ignored test with the default
// ignore policy. Its body stays skipped; the entire logfile is one record.
fn isolated_ignored_record(exe: &Path, id: &str, root: &Path) -> Result<String, ProofError> {
    let file = tempfile::NamedTempFile::new().map_err(|err| ProofError::Io(err.to_string()))?;
    let args = [
        id.into(),
        "--exact".into(),
        "--logfile".into(),
        file.path().display().to_string(),
    ];
    let out = capture(&exe.display().to_string(), &args, root)?;
    if !out.status.success() {
        return Err(ProofError::UnsupportedHarness(format!(
            "{} --exact {id} ignore record: {}: {}",
            exe.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    std::fs::read_to_string(file.path()).map_err(|err| ProofError::Io(err.to_string()))
}

fn logfile_outcomes<'a>(
    mut log: &'a str,
    isolated: Option<&'a BTreeMap<String, String>>,
) -> Result<Vec<(&'a str, bool)>, ProofError> {
    let Some(records) = isolated else {
        return legacy_logfile_outcomes(log);
    };
    let invalid = || ProofError::InconsistentReceipt("malformed libtest outcome log".into());
    for (id, record) in records {
        if id.is_empty()
            || id.chars().any(char::is_whitespace)
            || !(record == &format!("ignored {id}\n")
                || record
                    .strip_prefix("ignored: ")
                    .is_some_and(|reason_and_id| reason_and_id.ends_with(&format!(" {id}\n"))))
        {
            return Err(invalid());
        }
    }
    let mut rows = Vec::new();
    while !log.is_empty() {
        if let Some(rest) = log.strip_prefix("ok ") {
            let (id, rest) = rest.split_once('\n').ok_or_else(invalid)?;
            if id.is_empty() || id.chars().any(char::is_whitespace) {
                return Err(invalid());
            }
            rows.push((id, false));
            log = rest;
        } else {
            let mut matching = records
                .iter()
                .filter(|(_, record)| log.starts_with(record.as_str()));
            let (id, record) = matching.next().ok_or_else(invalid)?;
            if matching.next().is_some() {
                return Err(ProofError::InconsistentReceipt(
                    "ambiguous isolated ignored records".into(),
                ));
            }
            rows.push((id.as_str(), true));
            log = &log[record.len()..];
        }
    }
    Ok(rows)
}

fn validate_executable_runs(
    receipt: &ProofReceipt,
    mut raw: &str,
    require_listing: bool,
) -> Result<Vec<Counts>, ProofError> {
    let mut totals = Vec::new();
    let parsed = parse(&receipt.command_argv)?;
    // The writer copies the requested selectors verbatim, including feature
    // order and whether a profile was explicitly requested. Check these
    // redundant fields without consulting the current checkout or Cargo.
    if receipt.features != parsed.features {
        return Err(ProofError::InconsistentReceipt(
            "features disagree with command_argv".into(),
        ));
    }
    if receipt.profile != parsed.profile {
        return Err(ProofError::InconsistentReceipt(
            "profile disagrees with command_argv".into(),
        ));
    }
    if receipt
        .selected_test_ids
        .iter()
        .any(|id| !parsed.selects(id))
    {
        return Err(ProofError::InconsistentReceipt(
            "selected test ID disagrees with recorded filter".into(),
        ));
    }
    let legacy_run;
    let runs = match &receipt.runs {
        Some(runs) if runs.len() == receipt.executables.len() => runs.as_slice(),
        None if receipt.executables.len() == 1 => {
            legacy_run = ExecutableRun {
                logfile: None,
                listed_ignored_ids: None,
                selected_test_ids: receipt.selected_test_ids.clone(),
                output_bytes: raw.len(),
            };
            std::slice::from_ref(&legacy_run)
        }
        None => {
            return Err(ProofError::InconsistentReceipt(
                "missing executable run inventory: legacy receipt records aggregate selection only; regenerate for per-target proof".into(),
            ));
        }
        Some(_) => {
            return Err(ProofError::InconsistentReceipt(
                "executable run inventory length mismatch".into(),
            ));
        }
    };
    let mut per_executable: Vec<_> = runs.iter().flat_map(|run| &run.selected_test_ids).collect();
    let mut aggregate: Vec<_> = receipt.selected_test_ids.iter().collect();
    per_executable.sort_unstable();
    aggregate.sort_unstable();
    if per_executable != aggregate {
        return Err(ProofError::InconsistentReceipt(
            "executable selections disagree with receipt inventory".into(),
        ));
    }
    let mut paths = BTreeSet::new();
    for (exe, run) in receipt.executables.iter().zip(runs) {
        let invalid = |why: &str| ProofError::InconsistentReceipt(format!("{}: {why}", exe.path));
        if !paths.insert(&exe.path) || run.selected_test_ids.is_empty() {
            return Err(invalid("duplicate executable or empty selection"));
        }
        let (section, remainder) = raw
            .split_at_checked(run.output_bytes)
            .ok_or_else(|| invalid("invalid executable output length"))?;
        raw = remainder;
        let mut actual_args = harness_args(&parsed, receipt.include_ignored);
        if let Some(path) = &run.logfile {
            actual_args.extend(["--logfile".into(), path.clone()]);
        }
        let header = format!("$ {} {}\n", exe.path, actual_args.join(" "));
        let listing_header = format!("$ {} --ignored --list\n", exe.path);
        let (listing, body) = if let Some(remainder) = section.strip_prefix(&listing_header) {
            let (listing, body) = remainder
                .split_once(&header)
                .ok_or_else(|| invalid("run header mismatch"))?;
            (Some(listing), body)
        } else {
            (
                None,
                section
                    .strip_prefix(&header)
                    .ok_or_else(|| invalid("run header mismatch"))?,
            )
        };
        if run.logfile.is_some() && (listing.is_none() || run.listed_ignored_ids.is_none()) {
            return Err(invalid("missing ignore inventory for libtest logfile"));
        }
        if require_listing && (listing.is_none() || run.listed_ignored_ids.is_none()) {
            return Err(invalid(
                "legacy receipt lacks retained ignore inventory; regenerate for ignore-intent proof",
            ));
        }
        let separate = receipt.separate_process_streams;
        let process: ProcessRecord;
        let mut log = None;
        let mut isolated = None;
        let body = if separate {
            let record = body
                .strip_prefix(PROCESS_PREFIX)
                .ok_or_else(|| invalid("missing process record"))?;
            let (json, stdout) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing process stdout"))?;
            process = serde_json::from_str(json).map_err(|_| invalid("invalid process record"))?;
            if process.exit_code != Some(0)
                || process.abnormal_status.is_some()
                || process.exit_code != receipt.child_exit_code
            {
                return Err(invalid(
                    "recorded process exit disagrees with successful receipt",
                ));
            }
            isolated = process.isolated_ignored_records.as_ref();
            if let Some(records) = isolated {
                let expected: BTreeSet<_> = run
                    .listed_ignored_ids
                    .iter()
                    .flatten()
                    .filter(|_| !receipt.include_ignored)
                    .collect();
                if run.logfile.is_none() || records.keys().collect::<BTreeSet<_>>() != expected {
                    return Err(invalid("isolated ignore inventory mismatch"));
                }
            }
            match (&run.logfile, &process.outcome_log) {
                (Some(_), Some(Diagnostic::Text(text))) => log = Some(text.as_str()),
                (None, None) => {}
                _ => return Err(invalid("missing or invalid libtest outcome log")),
            }
            if log.is_none() && process.non_utf8_stdout.is_some() {
                return Err(invalid("unsupported non-UTF-8 libtest stdout"));
            }
            stdout
        } else {
            body
        };
        let mut observed = Vec::new();
        let mut observed_ignored = BTreeSet::new();
        let (mut passed, mut failed, mut ignored) = (0, 0, 0);
        let mut saw_summary = false;
        let mut running_line = None;
        let count = run.selected_test_ids.len();
        let running = format!(
            "running {count} {}",
            if count == 1 { "test" } else { "tests" }
        );
        let mixed = || {
            invalid(
                "unsupported mixed libtest stdout; see retained output, direct diagnostics to stderr or run with capture",
            )
        };
        if let Some(log) = log {
            for (id, is_ignored) in logfile_outcomes(log, isolated)? {
                observed.push(id);
                if is_ignored {
                    ignored += 1;
                    observed_ignored.insert(id);
                } else {
                    passed += 1;
                }
            }
        } else {
            for line in body.lines() {
                if separate && line.starts_with("running ") {
                    if running_line.is_some() || saw_summary {
                        return Err(mixed());
                    }
                    running_line = Some(line);
                    continue;
                }
                if line.starts_with("test result:") {
                    saw_summary = true;
                    continue;
                }
                if let Some((id, status)) = line
                    .strip_prefix("test ")
                    .and_then(|s| s.split_once(" ... "))
                {
                    // libtest annotates `#[should_panic]` tests on stdout as
                    // `test <id> - should panic ... ok`; the listing and the
                    // libtest logfile use the bare ID (#1058, found by
                    // executing the ledger rows).
                    let id = id.strip_suffix(" - should panic").unwrap_or(id);
                    if separate && running_line.is_none() {
                        return Err(mixed());
                    }
                    match status {
                        "ok" => passed += 1,
                        "FAILED" => failed += 1,
                        s if s == "ignored" || s.starts_with("ignored, ") => {
                            ignored += 1;
                            observed_ignored.insert(id);
                        }
                        _ if separate => return Err(mixed()),
                        _ => continue,
                    }
                    if saw_summary {
                        return Err(invalid("test outcome follows terminal summary"));
                    }
                    observed.push(id);
                } else if separate
                    && let Some(id) = line
                        .strip_prefix("test ")
                        .and_then(|rest| rest.strip_suffix(" has been running for over 60 seconds"))
                {
                    if running_line.is_none()
                        || saw_summary
                        || observed.contains(&id)
                        || !run.selected_test_ids.iter().any(|selected| selected == id)
                    {
                        return Err(invalid("unexpected libtest progress record"));
                    }
                } else if separate
                    && (line.starts_with("test ")
                        || line.contains(" ... ")
                        || matches!(line, "ok" | "ignored" | "FAILED")
                        || line.starts_with("ignored, "))
                {
                    return Err(mixed());
                }
            }
        }
        let mut expected: Vec<_> = run.selected_test_ids.iter().map(String::as_str).collect();
        observed.sort_unstable();
        expected.sort_unstable();
        if observed != expected
            || (log.is_some() && observed.windows(2).any(|pair| pair[0] == pair[1]))
        {
            return Err(invalid(
                "test IDs disagree with this executable's selection",
            ));
        }
        if log.is_none() && separate && running_line != Some(running.as_str()) {
            return Err(mixed());
        }
        if receipt.include_ignored && ignored != 0 {
            return Err(invalid("--include-ignored run reported ignored outcomes"));
        }
        let selected_from_listing = if let Some(text) = listing {
            let mut lines = text.lines().filter(|line| !line.is_empty()).rev();
            let summary = lines
                .next()
                .ok_or_else(|| invalid("missing ignored listing summary"))?;
            let mut names = BTreeSet::new();
            for line in lines {
                let id = line
                    .strip_suffix(": test")
                    .ok_or_else(|| invalid("malformed ignored listing"))?;
                if id.is_empty() || !names.insert(id) {
                    return Err(invalid("empty or duplicate ignored listing ID"));
                }
            }
            let noun = if names.len() == 1 { "test" } else { "tests" };
            if summary != format!("{} {noun}, 0 benchmarks", names.len()) {
                return Err(invalid("inconsistent ignored listing summary"));
            }
            names.retain(|id| expected.binary_search(id).is_ok());
            if !receipt.include_ignored && names != observed_ignored {
                return Err(invalid("ignored outcomes disagree with retained listing"));
            }
            Some(names)
        } else {
            None
        };
        if let Some(listed) = &run.listed_ignored_ids {
            let listed_set: BTreeSet<_> = listed.iter().map(String::as_str).collect();
            if listed_set.len() != listed.len()
                || listed_set
                    .iter()
                    .any(|id| expected.binary_search(id).is_err())
            {
                return Err(invalid("invalid listed ignored IDs for selected tests"));
            }
            if selected_from_listing
                .as_ref()
                .is_some_and(|names| names != &listed_set)
            {
                return Err(invalid("listed ignored IDs disagree with retained listing"));
            }
            let expected_ignored = if receipt.include_ignored {
                BTreeSet::new()
            } else {
                listed_set
            };
            if observed_ignored != expected_ignored {
                return Err(invalid(
                    "ignored outcomes disagree with listed ignore intent and run mode",
                ));
            }
        }
        if log.is_some() {
            totals.push(Counts {
                selected: count,
                executed: passed,
                passed,
                failed,
                ignored,
            });
            continue;
        }
        let rows = parse_result_rows(body)?;
        if !matches!(rows.as_slice(), [row] if (row.passed, row.failed, row.ignored) == (passed, failed, ignored))
        {
            return Err(invalid(
                "terminal counts disagree with this executable's outcomes",
            ));
        }
    }
    if !raw.is_empty() {
        return Err(ProofError::InconsistentReceipt(
            "unassigned executable output".into(),
        ));
    }
    Ok(totals)
}

fn validate_counts(receipt: &ProofReceipt, rows: &[Counts]) -> Result<(), ProofError> {
    if receipt.counts.selected == 0 {
        return Err(ProofError::ZeroSelection("receipt".into()));
    }
    // Selection is bound to the enumerated IDs, not just a bare count: a
    // receipt cannot claim tests it does not name (or vice versa).
    if receipt.selected_test_ids.len() != receipt.counts.selected {
        return Err(ProofError::InconsistentReceipt(format!(
            "selected_test_ids len {} != counts.selected {}",
            receipt.selected_test_ids.len(),
            receipt.counts.selected
        )));
    }
    match receipt.counts.executed.checked_add(receipt.counts.ignored) {
        Some(accounted) if accounted == receipt.counts.selected => {}
        _ => {
            return Err(ProofError::InconsistentReceipt(format!(
                "executed {} + ignored {} does not account for selected {}",
                receipt.counts.executed, receipt.counts.ignored, receipt.counts.selected
            )));
        }
    }
    if receipt.counts.passed.checked_add(receipt.counts.failed) != Some(receipt.counts.executed) {
        return Err(ProofError::InconsistentReceipt(format!(
            "executed {} != passed {} + failed {}",
            receipt.counts.executed, receipt.counts.passed, receipt.counts.failed
        )));
    }
    if rows.is_empty() {
        return Err(ProofError::InconsistentReceipt(
            "missing/truncated terminal test result".into(),
        ));
    }
    let expected_rows = receipt.executables.len();
    if rows.len() != expected_rows {
        return Err(ProofError::InconsistentReceipt(format!(
            "expected {expected_rows} terminal result rows, found {} (duplicate/inconsistent rows)",
            rows.len()
        )));
    }
    let (passed, failed, ignored) = total_counts(rows)?;
    if passed != receipt.counts.passed
        || failed != receipt.counts.failed
        || ignored != receipt.counts.ignored
    {
        return Err(ProofError::InconsistentReceipt(
            "receipt counts do not match raw output".into(),
        ));
    }
    if failed > 0 {
        return Err(ProofError::ChildFailed {
            code: receipt.child_exit_code,
            detail: format!("{failed} failed in raw output"),
        });
    }
    if receipt.counts.executed == 0 {
        if receipt.counts.ignored > 0 && !receipt.include_ignored {
            return Err(ProofError::IgnoredOnly("receipt".into()));
        }
        return Err(ProofError::ZeroSelection("executed 0".into()));
    }
    if receipt.terminal_status != format!("exit:{:?}", receipt.child_exit_code) {
        return Err(ProofError::InconsistentReceipt(
            "terminal_status disagrees with child_exit_code".into(),
        ));
    }
    if receipt.child_exit_code != Some(0) {
        return Err(ProofError::ChildFailed {
            code: receipt.child_exit_code,
            detail: "non-zero terminal status".into(),
        });
    }
    Ok(())
}

pub fn run_executed_proof(spec: &ProofSpec) -> Result<ProofReceipt, ProofError> {
    let command_argv = tokenize(&spec.command);
    let parsed = parse(&command_argv)?;
    // Feature validation applies to -p and --manifest-path alike (#1058).
    let (_manifest, declared) = cargo_metadata(&spec.root, &parsed)?;
    for feature in &parsed.features {
        let base = feature.split('/').next().unwrap_or(feature);
        if !feature.contains('/') && !declared.iter().any(|f| f == base) {
            return Err(ProofError::UndeclaredFeature(format!(
                "{feature} (declared: {})",
                declared.join(",")
            )));
        }
    }

    // Build actual test executables through Cargo itself.
    let mut build_args: Vec<String> = vec!["test".into()];
    if let Some(p) = &parsed.package {
        build_args.push("-p".into());
        build_args.push(p.clone());
    }
    if let Some(m) = &parsed.manifest_path {
        build_args.push("--manifest-path".into());
        build_args.push(spec.root.join(m).display().to_string());
    }
    if !parsed.features.is_empty() {
        build_args.push("--features".into());
        build_args.push(parsed.features.join(","));
    }
    if let Some(profile) = &parsed.profile {
        build_args.push("--profile".into());
        build_args.push(profile.clone());
    }
    if let Some(t) = &parsed.test_target {
        build_args.push("--test".into());
        build_args.push(t.clone());
    } else if parsed.lib {
        build_args.push("--lib".into());
    }
    build_args.push("--no-run".into());
    build_args.push("--message-format=json-render-diagnostics".into());
    let (build_code, build_out) = run_capture("cargo", &build_args, &spec.root)?;
    if build_code != Some(0) {
        return Err(ProofError::BuildFailed(build_out));
    }
    let mut executables: Vec<PathBuf> = Vec::new();
    for line in build_out.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v["reason"].as_str() != Some("compiler-artifact") {
            continue;
        }
        let Some(exe) = v["executable"].as_str() else {
            continue;
        };
        // An integration test can also build the ordinary application, even
        // under the same target name. Only Cargo's test-profile artifacts
        // belong in the harness list, including unit tests in binaries.
        let is_test = v
            .pointer("/profile/test")
            .and_then(|value| value.as_bool())
            .ok_or_else(|| {
                ProofError::BuildFailed(format!(
                    "Cargo did not identify whether {exe} is a test executable"
                ))
            })?;
        if !is_test {
            continue;
        }
        let kinds: Vec<&str> = v["target"]["kind"]
            .as_array()
            .map(|a| a.iter().filter_map(|k| k.as_str()).collect())
            .unwrap_or_default();
        let name = v["target"]["name"].as_str().unwrap_or_default();
        // A library's test harness is reported with its declared crate types,
        // not `"lib"`. `adze` declares `crate-type = ["cdylib", "rlib"]`, so a
        // `lib`-only test silently omitted every unit test in the library and
        // reported zero selection (#1058, found by executing the ledger rows).
        let library = kinds.iter().any(|kind| is_library_kind(kind));
        let wanted = if let Some(t) = &parsed.test_target {
            kinds.contains(&"test") && name == t
        } else if parsed.lib {
            library
        } else {
            // Package-wide selection includes every test executable that
            // Cargo selected, just like package_wide_enumeration.
            true
        };
        if wanted {
            executables.push(PathBuf::from(exe));
        }
    }
    executables.sort();
    executables.dedup();
    if executables.is_empty() {
        return Err(ProofError::NoTestExecutable);
    }

    // Enumerate with the harness's own listing and apply libtest rules.
    let mut selected: Vec<(PathBuf, ListedTest)> = Vec::new();
    let mut identities = Vec::new();
    let mut ignored_listings = BTreeMap::new();
    for exe in &executables {
        let (digest, len) = fnv_digest(exe)?;
        identities.push(ExecutableIdentity {
            path: exe.display().to_string(),
            digest,
            len,
        });
        let (tests, listing) = list_tests(exe)?;
        ignored_listings.insert(exe.clone(), listing);
        for test in tests {
            if parsed.selects(&test.name) {
                selected.push((exe.clone(), test));
            }
        }
    }
    if selected.is_empty() {
        return Err(ProofError::ZeroSelection(format!(
            "filter {:?} exact={} over {} executable(s)",
            parsed.filter,
            parsed.exact,
            executables.len()
        )));
    }
    if !spec.include_ignored && selected.iter().all(|(_, t)| t.ignored) {
        return Err(ProofError::IgnoredOnly(format!(
            "{} selected, all ignored",
            selected.len()
        )));
    }

    // Execute directly (no shell/tee wrapper) and retain raw output.
    let used_exes: BTreeSet<PathBuf> = selected.iter().map(|(e, _)| e.clone()).collect();
    let mut raw = String::new();
    let mut child_code = Some(0);
    let mut binary_stdout = false;
    let uncaptured =
        parsed.nocapture || std::env::var_os("RUST_TEST_NOCAPTURE").is_some_and(|v| v != "0");
    let mut logged_rows = Vec::new();
    let mut log_read_error = None;
    let args = harness_args(&parsed, spec.include_ignored);
    let mut runs = Vec::new();
    for exe in &used_exes {
        let start = raw.len();
        raw.push_str(&format!("$ {} --ignored --list\n", exe.display()));
        raw.push_str(&ignored_listings[exe]);
        let mut actual_args = args.clone();
        let logfile = if uncaptured {
            let file =
                tempfile::NamedTempFile::new().map_err(|err| ProofError::Io(err.to_string()))?;
            actual_args.extend(["--logfile".into(), file.path().display().to_string()]);
            Some(file)
        } else {
            None
        };
        let isolated = if uncaptured {
            let mut records = BTreeMap::new();
            for (_, test) in selected
                .iter()
                .filter(|(path, test)| path == exe && test.ignored && !spec.include_ignored)
            {
                let record = isolated_ignored_record(exe, &test.name, &spec.root)?;
                records.insert(test.name.clone(), record);
            }
            Some(records)
        } else {
            None
        };
        let output = capture(&exe.display().to_string(), &actual_args, &spec.root)?;
        let outcome_log = logfile
            .as_ref()
            .and_then(|file| match std::fs::read(file.path()) {
                Ok(bytes) => Some(Diagnostic::from(bytes)),
                Err(err) => {
                    log_read_error = Some(err);
                    None
                }
            });
        if let Some(Diagnostic::Text(text)) = &outcome_log {
            // Propagate invalid logs only after retaining the attempt's streams.
            logged_rows.push(logfile_outcomes(text, isolated.as_ref()).map(|rows| {
                let selected = rows.len();
                let ignored = rows.iter().filter(|(_, ignored)| *ignored).count();
                let passed = selected - ignored;
                Counts {
                    selected,
                    passed,
                    failed: 0,
                    ignored,
                    executed: passed,
                }
            }));
        }
        let code = output.status.code();
        let (stdout, non_utf8_stdout) = match String::from_utf8(output.stdout) {
            Ok(text) => (text, None),
            Err(err) => (String::new(), Some(err.into_bytes())),
        };
        binary_stdout |= non_utf8_stdout.is_some();
        let record = ProcessRecord {
            exit_code: code,
            abnormal_status: code.is_none().then(|| output.status.to_string()),
            stderr: output.stderr.into(),
            outcome_log,
            isolated_ignored_records: isolated,
            non_utf8_stdout,
        };
        let json = serde_json::to_string(&record).map_err(|err| ProofError::Io(err.to_string()))?;
        raw.push_str(&format!(
            "$ {} {}\n{PROCESS_PREFIX}{json}\n{stdout}",
            exe.display(),
            actual_args.join(" ")
        ));
        runs.push(ExecutableRun {
            logfile: logfile.map(|file| file.path().display().to_string()),
            listed_ignored_ids: Some(
                selected
                    .iter()
                    .filter(|(path, test)| path == exe && test.ignored)
                    .map(|(_, test)| test.name.clone())
                    .collect(),
            ),
            selected_test_ids: selected
                .iter()
                .filter(|(path, _)| path == exe)
                .map(|(_, test)| test.name.clone())
                .collect(),
            output_bytes: raw.len() - start,
        });
        if code != Some(0) {
            child_code = code;
        }
    }
    if let Some(parent) = spec.raw_output_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ProofError::Io(e.to_string()))?;
    }
    // Do not clobber another attempt's evidence even if its custom ledger
    // destination aliases this raw output path.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&spec.raw_output_path)
        .and_then(|mut file| file.write_all(raw.as_bytes()))
        .map_err(|err| {
            ProofError::Io(format!("writing {}: {err}", spec.raw_output_path.display()))
        })?;

    if child_code != Some(0) {
        return Err(ProofError::ChildFailed {
            code: child_code,
            detail: format!("raw output retained at {}", spec.raw_output_path.display()),
        });
    }
    if let Some(err) = log_read_error {
        return Err(ProofError::Io(format!(
            "reading libtest logfile: {err}; raw output retained at {}",
            spec.raw_output_path.display()
        )));
    }
    if !uncaptured && binary_stdout {
        return Err(ProofError::UnsupportedHarness(format!(
            "non-UTF-8 libtest stdout retained at {}",
            spec.raw_output_path.display()
        )));
    }
    let rows = if uncaptured {
        logged_rows.into_iter().collect::<Result<_, _>>()?
    } else {
        parse_result_rows(&raw)?
    };
    let (passed, failed, ignored) = total_counts(&rows)?;
    let (_, toolchain_out) =
        run_capture("rustc", &["--version".into()], &spec.root).unwrap_or((None, String::new()));
    let (_, head_out) = run_capture("git", &["rev-parse".into(), "HEAD".into()], &spec.root)
        .unwrap_or((None, String::new()));
    let (_, status_out) = run_capture("git", &["status".into(), "--porcelain".into()], &spec.root)
        .unwrap_or((None, String::new()));
    let source_tree = format!(
        "{}{}",
        head_out.trim(),
        if status_out.trim().is_empty() {
            " (clean)"
        } else {
            " (dirty)"
        }
    );
    let used_identities: Vec<_> = identities
        .into_iter()
        .filter(|id| used_exes.iter().any(|e| e.display().to_string() == id.path))
        .collect();
    let receipt = ProofReceipt {
        command_argv,
        source_tree,
        toolchain: toolchain_out.trim().to_string(),
        profile: parsed.profile.clone(),
        features: parsed.features.clone(),
        executables: used_identities,
        runs: Some(runs),
        selected_test_ids: selected.iter().map(|(_, t)| t.name.clone()).collect(),
        counts: Counts {
            selected: selected.len(),
            executed: passed
                .checked_add(failed)
                .ok_or_else(|| ProofError::InconsistentReceipt("terminal count overflow".into()))?,
            passed,
            failed,
            ignored,
        },
        child_exit_code: child_code,
        terminal_status: format!("exit:{child_code:?}"),
        separate_process_streams: true,
        raw_output_ref: spec.raw_output_path.display().to_string(),
        raw_output_sha256: raw_output_digest(&raw),
        include_ignored: spec.include_ignored,
    };
    if failed > 0 {
        return Err(ProofError::ChildFailed {
            code: child_code,
            detail: format!(
                "{failed} failed; raw output retained at {}",
                receipt.raw_output_ref
            ),
        });
    }
    receipt.validate_ignore_intent(&raw)?;
    Ok(receipt)
}
