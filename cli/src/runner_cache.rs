//! Content-addressed cache for compiled static parse runners (issue #1067).
//!
//! Implements candidate-key and publication machinery; production reuse is
//! refused until complete build-input custody exists. Only compiled runners
//! are eligible for future caching, never parse results. Input parses fresh.
//!
//! # Admission boundary
//!
//! Direct executable reuse is currently refused for production runners. The
//! generated runner uses mutable Adze path dependencies or floating registry
//! requirements, and this cache does not hold the complete resolved dependency,
//! lock, Cargo configuration and build-script/environment identity. A source
//! tree walk or a time-to-live cannot establish that identity. Every production
//! parse therefore uses the existing Cargo checked temporary-project path.
//!
//! The grammar candidate key and atomic entry machinery are retained for a
//! future fully owned build envelope and exercised with isolated fixtures.
//! Candidate keys alone never authorize execution. #1067 remains open for the
//! complete build-input custody and zero-Cargo warm-hit acceptance.
//!
//! # Artifact ownership and concurrency
//!
//! The private fixed-slot store reserves artifact bytes before writing them.
//! Durable store/generation/owner tokens and independently opened nonblocking
//! file locks protect publication, execution leases and retirement. Namespace
//! changes atomically publish complete bounded records; Drop, PID and age never
//! clear ownership. Old cache directories and pathname locks are not imported.
//! Compiler scratch remains separate and unqualified, and is retained whenever
//! process cleanup is unproved. No Cargo child receives an artifact-store path.
//!
//! # Protocol dependency (#1066)
//!
//! Both execution paths use the shared private version-2 frame and bounded
//! Linux/Windows process boundary. Cargo and rustc output remain raw process
//! output. Capture/setup/cancellation refusals are hard errors, never misses.
//! This transport repair does not authorize reuse or prove the compiled-input
//! envelope. [`RUNNER_PROTOCOL_VERSION`] is the shared protocol authority.

use crate::runner_cache_io;
use crate::runner_cache_store::{self, ActiveLease, Artifact, Limits, Store, UnstartedLease};
use crate::runner_invocation::{
    OwnedCleanupReceipt, ProcessFailure, ProcessRunner, RunnerInvocation,
};
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, TryLockError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Reuse the private transport authority; old unframed entries fail validation.
pub(crate) const RUNNER_PROTOCOL_VERSION: u32 = crate::runner_protocol::PROTOCOL_VERSION;

/// Fixed store policy; larger environment requests refuse this cache.
const MAX_ENTRIES_DEFAULT: usize = 32;
/// Closure walk budgets; exceeding them refuses caching (fail safe).
const MAX_CLOSURE_FILES: usize = 256;
const MAX_CLOSURE_BYTES: u64 = 64 << 20;
/// Byte caps for dormant entry IO; exceeding one refuses this cache entry.
/// These do not reserve disk space or bound Cargo's build scratch directory.
const MAX_MANIFEST_BYTES: u64 = 1 << 20;
const MAX_EXECUTABLE_BYTES: u64 = 256 << 20;
/// Bounded tail kept in `build.log` for post-mortem diagnosis.
const BUILD_LOG_TAIL: usize = 8192;

/// Fully rendered inputs for one runner compilation.
pub(crate) struct RunnerSpec<'a> {
    /// Absolute original grammar path (embedded in the runner templates).
    pub grammar: &'a Path,
    /// Top-level `#[adze::grammar]` module name.
    pub module: &'a str,
    /// Rendered runner `Cargo.toml`.
    pub cargo_toml: String,
    /// Rendered runner `build.rs`.
    pub build_rs: String,
    /// Rendered runner `src/main.rs`.
    pub main_rs: String,
}

/// Outcome of [`build_cached`] when no error occurred.
pub(crate) enum CachedBuild {
    /// A verified artifact with a durable, not-yet-started execution lease.
    Ready(UnstartedLease),
    /// Cache disabled or unavailable before any process: use the fresh path.
    Unavailable,
}

/// A Cargo build owned by this cache failed; the caller renders it with the
/// existing root-cause formatter so diagnostics stay identical to uncached.
#[derive(Debug)]
pub(crate) struct CargoFailed {
    /// Runner project build exit status.
    pub status: std::process::ExitStatus,
    /// Captured build stdout.
    pub stdout: Vec<u8>,
    /// Captured build stderr.
    pub stderr: Vec<u8>,
}

impl std::fmt::Display for CargoFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cached runner build failed ({})", self.status)
    }
}

impl std::error::Error for CargoFailed {}

/// Only marked cache-local storage/serialization failures permit fallback.
#[derive(Debug)]
struct CacheStorageFailure;

impl std::fmt::Display for CacheStorageFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("runner cache storage is unavailable")
    }
}

/// A process was attempted; subsequent store finalization cannot cause retry.
#[derive(Debug)]
struct CacheExecutionAttempted;

impl std::fmt::Display for CacheExecutionAttempted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("runner cache process was attempted; no fresh retry")
    }
}

/// Reason candidate hashing was refused before any process.
#[derive(Debug)]
struct CacheSkip(String);

/// Resolved cache configuration, or `None` when caching is disabled or the
/// root is unusable (callers then use the legacy temp-project path).
pub(crate) struct CacheConfig {
    pub(crate) root: PathBuf,
    pub(crate) max_entries: usize,
}

/// Look up a verified artifact and reserve its execution before exposing it.
/// Production admission still returns None before configuration or storage.
pub(crate) fn lookup(spec: &RunnerSpec<'_>) -> Option<UnstartedLease> {
    let key = build_key(spec)?;
    let config = cache_config()?;
    match validate_entry(&config, &key) {
        Ok(entry) => entry,
        Err(error) => {
            log::debug!("runner cache unavailable before execution: {error:#}");
            None
        }
    }
}

/// Build a stored artifact only after the separate admission gate permits it.
/// Process refusals and all failures after a process attempt remain hard errors.
pub(crate) fn build_cached(
    spec: &RunnerSpec<'_>,
    process: &ProcessRunner,
) -> anyhow::Result<CachedBuild> {
    let Some(key) = build_key(spec) else {
        return Ok(CachedBuild::Unavailable);
    };
    let Some(config) = cache_config() else {
        return Ok(CachedBuild::Unavailable);
    };
    let outcome = (|| {
        if let Some(lease) = validate_entry(&config, &key)? {
            return Ok(CachedBuild::Ready(lease));
        }
        let Some(staging) = claim_staging_dir(&config.root) else {
            return Ok(CachedBuild::Unavailable);
        };
        // The compiler receives only this separate scratch directory. Generic
        // Output does not prove its descendant owner empty, so never remove
        // scratch here. Its quota/input/lifetime gate is still unqualified.
        build_and_publish(spec, &config, &key, &staging, process)
    })();
    finish_cached_build(outcome)
}

/// Only explicitly marked cache-local failures before a process permit fallback.
pub(crate) fn finish_cached_build(
    outcome: anyhow::Result<CachedBuild>,
) -> anyhow::Result<CachedBuild> {
    match outcome {
        Err(error)
            if error.downcast_ref::<CacheStorageFailure>().is_some()
                && error.downcast_ref::<CargoFailed>().is_none()
                && error.downcast_ref::<ProcessFailure>().is_none()
                && error.downcast_ref::<CacheExecutionAttempted>().is_none() =>
        {
            log::debug!("runner cache unavailable: {error:#}");
            Ok(CachedBuild::Unavailable)
        }
        other => other,
    }
}

/// Resolve cache configuration from the environment.
fn cache_config() -> Option<CacheConfig> {
    if let Ok(flag) = std::env::var("ADZE_RUNNER_CACHE")
        && matches!(
            flag.trim().to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no" | "disabled"
        )
    {
        return None;
    }
    let root = std::env::var_os("ADZE_RUNNER_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("adze-cli-runner-cache"));
    if !prepare_private_root(&root) {
        log::debug!("runner cache skipped: cache root is not private and trusted");
        return None;
    }
    let max_entries = match std::env::var("ADZE_RUNNER_CACHE_MAX_ENTRIES") {
        Ok(raw) => raw.trim().parse::<usize>().ok()?,
        Err(std::env::VarError::NotPresent) => MAX_ENTRIES_DEFAULT,
        Err(std::env::VarError::NotUnicode(_)) => return None,
    };
    if !(1..=MAX_ENTRIES_DEFAULT).contains(&max_entries) {
        return None;
    }
    Some(CacheConfig { root, max_entries })
}

/// Cache contents are executable code. A self-consistent manifest is not
/// authentication: require a private root owned by this user, reached through
/// trusted ancestors. Unsupported ACL platforms refuse reuse until checked.
#[cfg(unix)]
fn prepare_private_root(root: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let Ok(probe) = tempfile::tempdir() else {
        return false;
    };
    let Ok(probe_meta) = std::fs::metadata(probe.path()) else {
        return false;
    };
    let owner = probe_meta.uid();
    if std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
        .is_err()
    {
        return false;
    }
    let absolute = if root.is_absolute() {
        root.to_path_buf()
    } else {
        let Ok(cwd) = std::env::current_dir() else {
            return false;
        };
        cwd.join(root)
    };
    for (index, ancestor) in absolute.ancestors().enumerate() {
        let Ok(meta) = std::fs::symlink_metadata(ancestor) else {
            return false;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return false;
        }
        if index == 0 {
            if meta.uid() != owner || meta.mode() & 0o077 != 0 {
                return false;
            }
        } else if (meta.uid() != owner && meta.uid() != 0)
            || (meta.mode() & 0o022 != 0 && !(meta.uid() == 0 && meta.mode() & 0o1000 != 0))
        {
            return false;
        }
    }
    true
}

#[cfg(not(unix))]
fn prepare_private_root(_root: &Path) -> bool {
    false
}

/// Compute the content-addressed key, or `None` outside the safe envelope.
fn build_key(spec: &RunnerSpec<'_>) -> Option<String> {
    // Do not promote a partial source hash to an executable identity. The
    // dormant staging build now holds an owned pre-build lock and compiles
    // grammar-custody copies, but path-dependency trees are still read from
    // their original locations during compilation, so complete custody is
    // unproved, including for published installs. This stays `None` and
    // warm reuse stays disabled.
    let _ = spec;
    log::debug!(
        "runner cache skipped: unresolved dependency/configuration custody; Cargo rebuild required"
    );
    None
}

/// Acquire process identity without consuming capture/refusal errors.
/// This remains a partial candidate, never production reuse authority.
pub(crate) fn grammar_candidate_key(
    spec: &RunnerSpec<'_>,
    process: &ProcessRunner,
) -> anyhow::Result<Option<String>> {
    // Preserve the prior closure preflight before acquiring any child process.
    let Some(hasher) = candidate_hasher(spec) else {
        return Ok(None);
    };
    let Some(toolchain) = rustc_fingerprint(process)? else {
        log::debug!("runner cache skipped: rustc fingerprint unavailable");
        return Ok(None);
    };
    // Admission precondition: a candidate key is not reuse authority until a
    // complete compiled-input envelope can be captured. Today the envelope
    // refuses (no pre-build lock custody), which is logged, not hidden.
    match capture_compiled_input_envelope(spec, process) {
        Ok(Some(envelope)) => {
            log::debug!("runner compiled-input envelope: {}", envelope.digest());
        }
        Ok(None) => {
            log::debug!("runner cache skipped: compiled-input envelope incomplete");
        }
        Err(error) => {
            log::debug!("runner compiled-input envelope unavailable: {error:#}");
        }
    }
    Ok(Some(finish_candidate_key(hasher, &toolchain)))
}

/// Collect candidate bytes without acquiring any subprocess.
fn candidate_hasher(spec: &RunnerSpec<'_>) -> Option<Sha256> {
    let grammar_abs = spec.grammar.canonicalize().ok()?;
    let grammar_base = grammar_abs.parent()?.to_path_buf();
    let mut closure = Vec::new();
    let mut seen = ClosureSeen::default();
    let mut budget = MAX_CLOSURE_BYTES;
    if let Err(skip) = collect_closure(
        &grammar_abs,
        &grammar_base,
        &grammar_base,
        &mut closure,
        &mut seen,
        0,
        &mut budget,
    ) {
        log::debug!("runner cache skipped: {}", skip.0);
        return None;
    }

    let mut hasher = Sha256::new();
    hasher.update(b"adze-runner-candidate-v2\0");
    hasher.update(RUNNER_PROTOCOL_VERSION.to_le_bytes());
    hasher.update(b"profile=debug\0features=serialization,glr\0");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hasher.update(b"\0module=");
    hasher.update(spec.module.as_bytes());
    hash_str(&mut hasher, &spec.cargo_toml);
    hash_str(&mut hasher, &spec.build_rs);
    hash_str(&mut hasher, &spec.main_rs);
    // Closure pairs are collected in deterministic (sorted) order; the
    // root-file bytes are always included, so same mtime with changed
    // content is a miss and root-only equality cannot collide across
    // different relative resolutions.
    for (relative, bytes) in &closure {
        hasher.update(b"\0file=");
        hasher.update(relative.as_bytes());
        hasher.update(b"\0sha256=");
        hasher.update(hash_bytes(bytes));
    }
    Some(hasher)
}

/// Immutable compiled-input envelope: owned digest snapshot of every input
/// dimension that can change the compiled runner (source closure, rendered
/// config/templates, resolved lock, dependency bytes, Cargo config files,
/// toolchain identity and build environment). Capture refuses (returns
/// `None`) when any dimension has no custody: no pre-build lock, empty or
/// floating dependency identity, or missing toolchain identity. Two envelopes
/// admit reuse only when byte-identical; any changed input changes the digest.
///
/// This is an admission precondition only. It does not enable warm reuse:
/// [`build_key`] still returns `None`. A pre/post envelope comparison cannot
/// exclude an A→B→A change; the dormant build therefore compiles owned
/// grammar-custody copies under an owned pre-build lock, while path
/// dependencies remain outside custody, so no envelope authorizes execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledInputEnvelope {
    digest: String,
    source_digest: String,
    config_digest: String,
    dependency_digest: String,
    toolchain_digest: String,
}

impl CompiledInputEnvelope {
    /// Combined digest over all input dimensions.
    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }
    /// True only when `later` is byte-identical in every dimension.
    pub(crate) fn admits_reuse_of(&self, later: &Self) -> bool {
        self.digest == later.digest
            && self.source_digest == later.source_digest
            && self.config_digest == later.config_digest
            && self.dependency_digest == later.dependency_digest
            && self.toolchain_digest == later.toolchain_digest
    }
}

fn digest_hex(bytes: &[u8]) -> String {
    hex_digest(hash_bytes(bytes))
}

/// Build an envelope from resolved parts, refusing any missing dimension.
/// `source` is the candidate hasher (grammar closure + rendered templates);
/// dependencies and cargo configs are hashed in sorted label order.
pub(crate) fn envelope_from_parts(
    source: Sha256,
    toolchain: &str,
    lockfile: Option<&[u8]>,
    dependencies: &[(String, Vec<u8>)],
    cargo_configs: &[(String, Option<Vec<u8>>)],
    build_env: &[(String, Option<String>)],
) -> Option<CompiledInputEnvelope> {
    if toolchain.trim().is_empty() {
        return None;
    }
    let lockfile = lockfile.filter(|bytes| !bytes.is_empty())?;
    if dependencies.is_empty()
        || dependencies
            .iter()
            .any(|(label, bytes)| label.is_empty() || bytes.is_empty())
    {
        return None;
    }
    let mut deps: Vec<&(String, Vec<u8>)> = dependencies.iter().collect();
    deps.sort_by(|a, b| a.0.cmp(&b.0));
    if deps.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return None;
    }
    let source_digest = hex_digest(source.finalize());
    let toolchain_digest = digest_hex(toolchain.trim().as_bytes());
    let mut dep_hasher = Sha256::new();
    dep_hasher.update(b"lock=");
    dep_hasher.update(hash_bytes(lockfile));
    for (label, bytes) in deps {
        dep_hasher.update(b"\0dep=");
        dep_hasher.update(label.as_bytes());
        dep_hasher.update(b"\0sha256=");
        dep_hasher.update(hash_bytes(bytes));
    }
    let dependency_digest = hex_digest(dep_hasher.finalize());
    let mut cfg: Vec<&(String, Option<Vec<u8>>)> = cargo_configs.iter().collect();
    cfg.sort_by(|a, b| a.0.cmp(&b.0));
    let mut config_hasher = Sha256::new();
    for (label, bytes) in cfg {
        config_hasher.update(b"\0cfg=");
        config_hasher.update(label.as_bytes());
        match bytes {
            Some(bytes) => {
                config_hasher.update(b"=present\0");
                config_hasher.update(hash_bytes(bytes));
            }
            None => config_hasher.update(b"=absent\0"),
        }
    }
    for (name, value) in build_env {
        config_hasher.update(b"\0env=");
        config_hasher.update(name.as_bytes());
        match value {
            Some(value) => {
                config_hasher.update(b"=1\0");
                config_hasher.update(value.as_bytes());
            }
            None => config_hasher.update(b"=0\0"),
        }
    }
    let config_digest = hex_digest(config_hasher.finalize());
    let mut combined = Sha256::new();
    combined.update(b"adze-compiled-input-envelope-v1\0");
    for part in [
        &source_digest,
        &config_digest,
        &dependency_digest,
        &toolchain_digest,
    ] {
        combined.update(part.as_bytes());
        combined.update(b"\0");
    }
    Some(CompiledInputEnvelope {
        digest: hex_digest(combined.finalize()),
        source_digest,
        config_digest,
        dependency_digest,
        toolchain_digest,
    })
}

/// Capture the production envelope, refusing when any dimension lacks custody.
/// The production capture passes no lock and always refuses; only the dormant
/// staging build supplies an [`OwnedPreBuildLock`] it generated itself.
pub(crate) fn capture_compiled_input_envelope(
    spec: &RunnerSpec<'_>,
    process: &ProcessRunner,
) -> anyhow::Result<Option<CompiledInputEnvelope>> {
    capture_compiled_input_envelope_with_lock(spec, process, None)
}

/// Capture with an owned pre-build lock (see [`OwnedPreBuildLock`]). The
/// production path passes `None` and still refuses; only the dormant
/// `build_and_publish` staging path supplies a lock it generated itself.
pub(crate) fn capture_compiled_input_envelope_with_lock(
    spec: &RunnerSpec<'_>,
    process: &ProcessRunner,
    lockfile: Option<&[u8]>,
) -> anyhow::Result<Option<CompiledInputEnvelope>> {
    let Some(source) = candidate_hasher(spec) else {
        return Ok(None);
    };
    let Some(toolchain) = rustc_full_identity(process)? else {
        return Ok(None);
    };
    let Some(dependencies) = collect_path_dependency_files(&spec.cargo_toml) else {
        return Ok(None);
    };
    let grammar_abs = spec
        .grammar
        .canonicalize()
        .unwrap_or_else(|_| spec.grammar.to_path_buf());
    let Some(cargo_configs) = collect_cargo_config_files(&grammar_abs) else {
        return Ok(None);
    };
    let build_env: Vec<(String, Option<String>)> = [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "CARGO_BUILD_PROFILE",
    ]
    .iter()
    .map(|name| (name.to_string(), std::env::var(name).ok()))
    .collect();
    // Without a caller-owned pre-build lock the envelope refuses rather
    // than borrowing a neighbouring workspace lock.
    Ok(envelope_from_parts(
        source,
        &toolchain,
        lockfile,
        &dependencies,
        &cargo_configs,
        &build_env,
    ))
}

/// A `Cargo.lock` generated in owned staging before any compilation, held as
/// bytes so a later staging lock can be compared against the exact pre-build
/// resolution. Empty locks refuse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnedPreBuildLock {
    bytes: Vec<u8>,
}

impl OwnedPreBuildLock {
    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        (!bytes.is_empty()).then_some(Self { bytes })
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// True only when the staging lock still equals the owned pre-build bytes.
    pub(crate) fn matches_staging(&self, staging: &Path) -> bool {
        runner_cache_io::read_regular(&staging.join("Cargo.lock"), MAX_MANIFEST_BYTES)
            .is_ok_and(|current| current == self.bytes)
    }
}

/// Generate the rendered runner's lock in owned staging, before compilation.
/// A failed generation is a Cargo failure, never a cache miss.
fn generate_owned_pre_build_lock(
    staging: &Path,
    process: &ProcessRunner,
) -> anyhow::Result<OwnedPreBuildLock> {
    let invocation = RunnerInvocation {
        program: "cargo".into(),
        args: vec![
            "generate-lockfile".into(),
            "--manifest-path".into(),
            staging.join("Cargo.toml").into_os_string(),
        ],
        environment: vec![("ADZE_USE_PURE_RUST".into(), "1".into())],
    };
    let output = process
        .capture(&invocation)
        .context("cached runner Cargo lock generation")?;
    if !output.status.success() {
        return Err(anyhow::Error::new(CargoFailed {
            status: output.status,
            stdout: output.stdout,
            stderr: output.stderr,
        }));
    }
    let bytes = runner_cache_io::read_regular(&staging.join("Cargo.lock"), MAX_MANIFEST_BYTES)
        .context(CacheStorageFailure)?;
    OwnedPreBuildLock::from_bytes(bytes)
        .ok_or_else(|| anyhow::anyhow!("generated runner Cargo.lock is empty"))
}

/// Grammar closure bytes copied into owned staging before compilation.
/// Rendered templates are redirected to these copies, so the compiler reads
/// owned bytes: an A→B→A change of the original during the build cannot be
/// compiled, which a pre/post envelope comparison alone could never prove.
/// Path-dependency trees are not copied here; that gap keeps reuse disabled.
#[derive(Clone, Debug)]
pub(crate) struct GrammarCustody {
    grammar: PathBuf,
    files: Vec<(PathBuf, [u8; 32])>,
}

impl GrammarCustody {
    pub(crate) fn grammar_path(&self) -> &Path {
        &self.grammar
    }
    /// Rewrite a rendered template from the original grammar path (plain or
    /// Rust-literal rendering) to the owned custody grammar path.
    pub(crate) fn redirect_template(&self, template: &str, spec: &RunnerSpec<'_>) -> String {
        let mut out = template.to_string();
        let mut originals = vec![spec.grammar.to_path_buf()];
        if let Ok(canonical) = spec.grammar.canonicalize()
            && canonical != spec.grammar
        {
            originals.push(canonical);
        }
        for original in originals {
            out = replace_path_renderings(&out, &original, &self.grammar);
        }
        out
    }
    /// True only when every owned custody copy still hashes to its snapshot.
    pub(crate) fn verify_intact(&self) -> bool {
        self.files.iter().all(|(path, digest)| {
            runner_cache_io::read_regular(path, MAX_CLOSURE_BYTES)
                .is_ok_and(|bytes| hash_bytes(&bytes) == *digest)
        })
    }
}

fn replace_path_renderings(template: &str, from: &Path, to: &Path) -> String {
    let from_text = from.display().to_string();
    let to_text = to.display().to_string();
    template
        .replace(&format!("{from_text:?}"), &format!("{to_text:?}"))
        .replace(&from_text, &to_text)
}

/// Grammar closure `(relative, bytes)` in deterministic order, or `None` on
/// the same refusals that refuse the candidate hasher.
fn grammar_closure_files(spec: &RunnerSpec<'_>) -> Option<Vec<(String, Vec<u8>)>> {
    let grammar_abs = spec.grammar.canonicalize().ok()?;
    let grammar_base = grammar_abs.parent()?.to_path_buf();
    let mut closure = Vec::new();
    let mut seen = ClosureSeen::default();
    let mut budget = MAX_CLOSURE_BYTES;
    collect_closure(
        &grammar_abs,
        &grammar_base,
        &grammar_base,
        &mut closure,
        &mut seen,
        0,
        &mut budget,
    )
    .ok()?;
    closure.sort_by(|a, b| a.0.cmp(&b.0));
    Some(closure)
}

/// Copy the grammar closure into `staging/input-custody`, preserving the
/// relative layout modules resolve against. Refuses absolute/`..` relatives.
pub(crate) fn take_grammar_custody(
    spec: &RunnerSpec<'_>,
    staging: &Path,
) -> Option<GrammarCustody> {
    let closure = grammar_closure_files(spec)?;
    let root = staging.join("input-custody");
    let mut files = Vec::new();
    for (relative, bytes) in &closure {
        let rel_path = Path::new(relative);
        if rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
        let dest = root.join(rel_path);
        std::fs::create_dir_all(dest.parent()?).ok()?;
        std::fs::write(&dest, bytes).ok()?;
        files.push((dest, hash_bytes(bytes)));
    }
    let grammar_name = spec.grammar.file_name()?;
    Some(GrammarCustody {
        grammar: root.join(grammar_name),
        files,
    })
}

/// Full `rustc -vV` identity (version, commit, host, LLVM), not just release/host.
fn rustc_full_identity(process: &ProcessRunner) -> anyhow::Result<Option<String>> {
    let invocation = RunnerInvocation {
        program: "rustc".into(),
        args: vec!["-vV".into()],
        environment: Vec::new(),
    };
    let output = process.capture(&invocation).context("rustc identity")?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((!text.is_empty()).then_some(text))
}

/// Extract `path = "..."` dependency roots from the rendered runner manifest.
fn rendered_path_dependencies(cargo_toml: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let bytes = cargo_toml.as_bytes();
    let mut index = 0;
    while let Some(pos) = cargo_toml[index..].find("path").map(|p| p + index) {
        let mut cursor = pos + 4;
        let skip_ws = |c: &mut usize| {
            while bytes.get(*c).is_some_and(|b| b.is_ascii_whitespace()) {
                *c += 1;
            }
        };
        skip_ws(&mut cursor);
        if bytes.get(cursor) != Some(&b'=') {
            index = pos + 4;
            continue;
        }
        cursor += 1;
        skip_ws(&mut cursor);
        if bytes.get(cursor) != Some(&b'"') {
            index = pos + 4;
            continue;
        }
        cursor += 1;
        let mut value = String::new();
        while let Some(&byte) = bytes.get(cursor) {
            cursor += 1;
            match byte {
                b'"' => break,
                b'\\' if bytes.get(cursor).is_some() => {
                    value.push(bytes[cursor] as char);
                    cursor += 1;
                }
                _ => value.push(byte as char),
            }
        }
        if !value.is_empty() {
            roots.push(PathBuf::from(value));
        }
        index = cursor.max(pos + 4);
    }
    roots
}

/// Hash each path-dependency tree (manifest, build script, `src/**/*.rs`).
/// Returns `None` on any unreadable/missing root; empty when there are no
/// path dependencies (floating/version-only), which the envelope then refuses.
fn collect_path_dependency_files(cargo_toml: &str) -> Option<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for root in rendered_path_dependencies(cargo_toml) {
        let canonical = root.canonicalize().ok()?;
        let mut tree = Vec::new();
        collect_dependency_tree(&canonical, &canonical, &mut tree)?;
        tree.sort_by(|a, b| a.0.cmp(&b.0));
        for (label, bytes) in tree {
            files.push((format!("{}:{label}", canonical.display()), bytes));
        }
    }
    Some(files)
}

fn collect_dependency_tree(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Option<()> {
    for entry in std::fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            collect_dependency_tree(root, &path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs")
            || path.file_name().is_some_and(|n| n == "Cargo.toml")
        {
            let bytes = runner_cache_io::read_regular(&path, MAX_CLOSURE_BYTES).ok()?;
            out.push((path_suffix(&path, root), bytes));
        }
        if out.len() > MAX_CLOSURE_FILES {
            return None;
        }
    }
    Some(())
}

/// Snapshot Cargo config and toolchain files that can affect the runner build:
/// `.cargo/config[.toml]` and `rust-toolchain[.toml]` on every grammar ancestor,
/// plus the `CARGO_HOME` config. Absence is recorded, not ignored.
fn collect_cargo_config_files(grammar_abs: &Path) -> Option<Vec<(String, Option<Vec<u8>>)>> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for ancestor in grammar_abs.ancestors() {
        for rel in [
            ".cargo/config.toml",
            ".cargo/config",
            "rust-toolchain.toml",
            "rust-toolchain",
        ] {
            candidates.push(ancestor.join(rel));
        }
    }
    if let Some(home) = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|h| PathBuf::from(h).join(".cargo"))
        })
    {
        candidates.push(home.join("config.toml"));
        candidates.push(home.join("config"));
    }
    candidates.sort();
    candidates.dedup();
    let mut out = Vec::new();
    for path in candidates {
        let label = format!("cfg:{}", path.display());
        if path.is_file() {
            let bytes = runner_cache_io::read_regular(&path, MAX_MANIFEST_BYTES).ok()?;
            out.push((label, Some(bytes)));
        } else {
            out.push((label, None));
        }
    }
    Some(out)
}

/// Finish the same partial key with an explicitly acquired fingerprint.
fn finish_candidate_key(mut hasher: Sha256, toolchain: &str) -> String {
    hasher.update(b"\0rustc=");
    hasher.update(toolchain.as_bytes());
    hash_opt_env(&mut hasher, "RUSTFLAGS");
    hash_opt_env(&mut hasher, "CARGO_BUILD_TARGET");
    hex_digest(hasher.finalize())
}

/// Parsed Rust sources and raw-hashed files are tracked separately so a
/// raw hash never blocks parsing the same file for module declarations.
#[derive(Default)]
struct ClosureSeen {
    parsed: HashSet<PathBuf>,
    raw: HashSet<PathBuf>,
}

/// Collect one grammar file plus every reachable sibling module/include.
fn collect_closure(
    file: &Path,
    root_base: &Path,
    module_dir: &Path,
    closure: &mut Vec<(String, Vec<u8>)>,
    seen: &mut ClosureSeen,
    depth: u8,
    budget: &mut u64,
) -> Result<(), CacheSkip> {
    if depth > 8 {
        return Err(CacheSkip("grammar module nesting too deep".to_string()));
    }
    if closure.len() >= MAX_CLOSURE_FILES {
        return Err(CacheSkip("grammar closure exceeds file budget".to_string()));
    }
    let canonical = file.canonicalize().map_err(|error| {
        CacheSkip(format!(
            "cannot resolve grammar file {}: {error}",
            file.display()
        ))
    })?;
    if !seen.parsed.insert(canonical.clone()) {
        return Ok(());
    }
    let bytes = runner_cache_io::read_regular(&canonical, *budget).map_err(|error| {
        CacheSkip(format!(
            "cannot read grammar file {}: {error}",
            canonical.display()
        ))
    })?;
    *budget = budget
        .checked_sub(bytes.len() as u64)
        .ok_or_else(|| CacheSkip("grammar closure exceeds byte budget".to_string()))?;
    let relative = canonical
        .strip_prefix(root_base)
        .map(path_suffix_rooted)
        .unwrap_or_else(|_| canonical.display().to_string());
    let parsed = syn::parse_file(&String::from_utf8_lossy(&bytes)).map_err(|error| {
        CacheSkip(format!(
            "cannot parse {} for module closure: {error}",
            canonical.display()
        ))
    })?;
    closure.push((relative, bytes));
    // Keep the scan order deterministic: sort before hashing at the end.
    let base_dir = canonical
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root_base.to_path_buf());
    let mut nested = Vec::new();
    collect_mods(&parsed.items, module_dir, &mut nested)?;
    nested.sort();
    nested.dedup();
    for (target, child_dir) in nested {
        collect_closure(
            &target,
            root_base,
            &child_dir,
            closure,
            seen,
            depth + 1,
            budget,
        )?;
    }
    scan_includes(&parsed, &base_dir, root_base, closure, seen, budget)?;
    closure.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(())
}

/// Resolve ordinary and inline modules using Rust's module directories.
/// Explicit and conditional path overrides are refused.
fn collect_mods(
    items: &[syn::Item],
    module_dir: &Path,
    nested: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), CacheSkip> {
    for item in items {
        let syn::Item::Mod(module) = item else {
            continue;
        };
        if module
            .attrs
            .iter()
            .any(|attr| attr.path().is_ident("cfg_attr"))
        {
            return Err(CacheSkip(
                "conditional module paths require Cargo validation".into(),
            ));
        }
        if module.attrs.iter().any(|attr| attr.path().is_ident("path")) {
            // Explicit paths may be relative to a different directory than
            // ordinary modules. Do not let a decoy supply a partial identity.
            return Err(CacheSkip(
                "explicit module paths require Cargo validation".into(),
            ));
        }
        if let Some(content) = &module.content {
            collect_mods(
                &content.1,
                &module_dir.join(module.ident.to_string()),
                nested,
            )?;
        } else {
            let name = module.ident.to_string();
            let child_dir = module_dir.join(&name);
            let candidates = [
                module_dir.join(format!("{name}.rs")),
                child_dir.join("mod.rs"),
            ];
            let found: Vec<_> = candidates
                .into_iter()
                .filter(|path| path.is_file())
                .collect();
            if found.len() != 1 {
                return Err(CacheSkip("missing or ambiguous external module".into()));
            }
            nested.push((found[0].clone(), child_dir));
        }
    }
    Ok(())
}

/// Hash literal raw-data includes. Rust include! fragments and dynamic
/// arguments require Cargo validation because their contexts are unresolved.
fn scan_includes(
    file: &syn::File,
    base_dir: &Path,
    root_base: &Path,
    closure: &mut Vec<(String, Vec<u8>)>,
    seen: &mut ClosureSeen,
    budget: &mut u64,
) -> Result<(), CacheSkip> {
    #[derive(Default)]
    struct Includes {
        literals: Vec<String>,
        rust_source: bool,
        dynamic: bool,
    }
    fn tokens_mention_include(tokens: &str) -> bool {
        // Token text is only used fail-closed: a word-boundary match for an
        // include builtin inside an unparsed macro body refuses the candidate.
        tokens
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .any(|word| matches!(word, "include" | "include_str" | "include_bytes"))
    }
    impl<'ast> syn::visit::Visit<'ast> for Includes {
        fn visit_macro(&mut self, node: &'ast syn::Macro) {
            let last = node
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string());
            match last.as_deref() {
                Some("include") => self.rust_source = true,
                Some("include_str" | "include_bytes") => {
                    // A qualified lookalike is not established as a raw-data builtin.
                    if node.path.is_ident("include_str") || node.path.is_ident("include_bytes") {
                        match node.parse_body::<syn::LitStr>() {
                            Ok(literal) => self.literals.push(literal.value()),
                            Err(_) => self.dynamic = true,
                        }
                    } else {
                        self.dynamic = true;
                    }
                }
                _ => {
                    // syn does not descend into other macro bodies; an include
                    // nested there still reaches rustc, so refuse the candidate.
                    if tokens_mention_include(&node.tokens.to_string()) {
                        self.dynamic = true;
                    }
                }
            }
            syn::visit::visit_macro(self, node);
        }
    }
    let mut found = Includes::default();
    syn::visit::Visit::visit_file(&mut found, file);
    if found.rust_source {
        // Rust fragments can expand in the invocation's module context.
        return Err(CacheSkip("Rust include! requires Cargo validation".into()));
    }
    if found.dynamic {
        return Err(CacheSkip(
            "grammar uses dynamic or qualified raw includes that cannot be fingerprinted".into(),
        ));
    }
    for literal in found.literals {
        let target = base_dir.join(literal);
        let canonical = target
            .canonicalize()
            .map_err(|error| CacheSkip(error.to_string()))?;
        // Raw hashing must not block Rust traversal: a file first hashed via
        // include_bytes! is still parsed when reached as a module. Only skip
        // when its bytes are already in the closure (parsed or raw-hashed).
        if seen.parsed.contains(&canonical) || !seen.raw.insert(canonical.clone()) {
            continue;
        }
        if closure.len() >= MAX_CLOSURE_FILES {
            return Err(CacheSkip("grammar closure exceeds file budget".into()));
        }
        let bytes = runner_cache_io::read_regular(&canonical, *budget)
            .map_err(|error| CacheSkip(error.to_string()))?;
        *budget = budget
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| CacheSkip("grammar closure exceeds byte budget".into()))?;
        closure.push((path_suffix(&canonical, root_base), bytes));
    }
    Ok(())
}

/// Cache only successful release/host text, never errors or unavailable probes.
/// A concurrent first probe refuses immediately instead of waiting without a
/// deadline or starting a second capture owner in the same process.
pub(crate) fn rustc_fingerprint(process: &ProcessRunner) -> anyhow::Result<Option<String>> {
    static FINGERPRINT: Mutex<Option<String>> = Mutex::new(None);
    memoized_fingerprint(&FINGERPRINT, || {
        let invocation = RunnerInvocation {
            program: "rustc".into(),
            args: vec!["-vV".into()],
            environment: Vec::new(),
        };
        let output = process.capture(&invocation).context("rustc fingerprint")?;
        if !output.status.success() {
            // A completed natural nonzero means no candidate identity. This is
            // not a process refusal, and cannot enable production cache reuse.
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut selected = String::new();
        for line in text.lines() {
            if line.starts_with("release:") || line.starts_with("host:") {
                selected.push_str(line.trim());
                selected.push('\n');
            }
        }
        Ok((!selected.is_empty()).then_some(selected))
    })
}

fn memoized_fingerprint(
    cache: &Mutex<Option<String>>,
    probe: impl FnOnce() -> anyhow::Result<Option<String>>,
) -> anyhow::Result<Option<String>> {
    let mut fingerprint = cache
        .try_lock()
        .map_err(|error| match error {
            TryLockError::WouldBlock => {
                anyhow::anyhow!("rustc fingerprint is already being acquired")
            }
            TryLockError::Poisoned(_) => {
                anyhow::anyhow!("rustc fingerprint coordination is poisoned")
            }
        })
        .context(ProcessFailure)?;
    if let Some(value) = &*fingerprint {
        return Ok(Some(value.clone()));
    }
    let value = probe()?;
    if value.is_some() {
        *fingerprint = value.clone();
    }
    Ok(value)
}

fn open_store(config: &CacheConfig) -> anyhow::Result<Store> {
    Store::open(
        &config.root,
        Limits {
            slots: config.max_entries,
            artifact_bytes: runner_cache_store::TOTAL_ARTIFACT_LIMIT,
        },
    )
    .context(CacheStorageFailure)
}

/// Verify the storage artifact and its protocol/candidate metadata while an
/// unstarted durable lease prevents retirement. This is not envelope admission.
pub(crate) fn validate_entry(
    config: &CacheConfig,
    key: &str,
) -> anyhow::Result<Option<UnstartedLease>> {
    let store = open_store(config)?;
    let Some(lease) = store.acquire(key).context(CacheStorageFailure)? else {
        return Ok(None);
    };
    let manifest = lease.manifest().context(CacheStorageFailure);
    let identity = lease.executable_identity().context(CacheStorageFailure);
    let valid = manifest.as_ref().is_ok_and(|bytes| {
        identity
            .as_ref()
            .is_ok_and(|identity| valid_manifest(bytes, key, identity))
    });
    if !valid {
        lease.cancel().context(CacheStorageFailure)?;
        manifest?;
        identity?;
        return Ok(None);
    }
    Ok(Some(lease))
}

fn valid_manifest(bytes: &[u8], key: &str, identity: &runner_cache_io::FileDigest) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        protocol: u32,
        key: String,
        cli_version: String,
        built_unix: u64,
        exe: Executable,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Executable {
        file: String,
        sha256: String,
        len: u64,
    }
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return false;
    }
    let Ok(manifest) = serde_json::from_slice::<Manifest>(bytes) else {
        return false;
    };
    // The store independently validates the copied executable's exact digest
    // and length. These fields are bounded metadata, not compiler-input proof.
    manifest.protocol == RUNNER_PROTOCOL_VERSION
        && manifest.key == key
        && manifest.cli_version == env!("CARGO_PKG_VERSION")
        && manifest.built_unix > 0
        && manifest.exe.file == Artifact::Executable.name()
        && manifest.exe.len > 0
        && manifest.exe.len <= MAX_EXECUTABLE_BYTES
        && manifest.exe.len == identity.len
        && manifest.exe.sha256 == hex_digest(identity.sha256)
}

/// Preserve the semantic outcome and concrete process-error chain. A missing
/// or failed release is a hard error even after successful parsing: the caller
/// must never run a fresh parse to hide store finalization failure.
pub(crate) fn finalize_execution<T>(
    lease: ActiveLease,
    outcome: anyhow::Result<T>,
    receipt: Option<OwnedCleanupReceipt>,
) -> anyhow::Result<T> {
    let completion = lease.finish(receipt);
    match (outcome, completion) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(error)) => Err(anyhow::Error::new(error)).context(CacheExecutionAttempted),
        (Err(error), Ok(())) => Err(error).context(CacheExecutionAttempted),
        (Err(error), Err(completion)) => {
            Err(error.context(completion)).context(CacheExecutionAttempted)
        }
    }
}

/// Exclusively claim a staging directory owned by this process.
pub(crate) fn claim_staging_dir(root: &Path) -> Option<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    for _ in 0..100 {
        let candidate = root.join(format!(
            ".staging-{pid}-{}",
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        // `create_dir` fails when the path exists, so a colliding path is
        // never removed or reused.
        if std::fs::create_dir(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

/// Compile in separate scratch and assemble only bounded, store-owned copies.
/// The native fixture exercises this mechanism; build_key still prevents
/// production admission. Artifact publication is not immutable build custody.
pub(crate) fn build_and_publish(
    spec: &RunnerSpec<'_>,
    config: &CacheConfig,
    key: &str,
    staging: &Path,
    process: &ProcessRunner,
) -> anyhow::Result<CachedBuild> {
    let store = open_store(config)?;
    // A caller reaches here only after validation missed or refused the
    // existing entry for this key; retire that idle published entry so the
    // same key can be reserved instead of failing Busy("entry key").
    store.retire_published(key).context(CacheStorageFailure)?;
    let mut reservation = store
        .reserve(key, runner_cache_store::ENTRY_ALLOWANCE)
        .context(CacheStorageFailure)?;
    // Take owned copies of the grammar closure first; rendered templates
    // that reference the grammar are redirected to them below. When custody
    // is refused, templates keep their original paths and the envelope
    // still refuses, so no reuse authority is created either way.
    let custody = take_grammar_custody(spec, staging);
    if let Some(custody) = &custody {
        log::debug!(
            "runner grammar custody: {}",
            custody.grammar_path().display()
        );
    }
    let build_rs = custody.as_ref().map_or_else(
        || spec.build_rs.clone(),
        |c| c.redirect_template(&spec.build_rs, spec),
    );
    let main_rs = custody.as_ref().map_or_else(
        || spec.main_rs.clone(),
        |c| c.redirect_template(&spec.main_rs, spec),
    );
    let setup = (|| -> anyhow::Result<()> {
        let src_dir = staging.join("src");
        std::fs::create_dir_all(&src_dir).context(CacheStorageFailure)?;
        std::fs::write(staging.join("Cargo.toml"), &spec.cargo_toml)
            .context(CacheStorageFailure)?;
        std::fs::write(staging.join("build.rs"), &build_rs).context(CacheStorageFailure)?;
        std::fs::write(src_dir.join("main.rs"), &main_rs).context(CacheStorageFailure)
    })();
    if let Err(error) = setup {
        return match reservation.abort() {
            Ok(()) => Err(error),
            Err(completion) => Err(error.context(completion)),
        };
    }

    eprintln!("compiling parse runner...");
    let invocation = RunnerInvocation {
        program: "cargo".into(),
        args: vec![
            "build".into(),
            "--locked".into(),
            "--message-format=json-render-diagnostics".into(),
            "--manifest-path".into(),
            staging.join("Cargo.toml").into_os_string(),
        ],
        environment: vec![
            ("ADZE_USE_PURE_RUST".into(), "1".into()),
            (
                "CARGO_TARGET_DIR".into(),
                staging.join("target").into_os_string(),
            ),
        ],
    };
    let assembly = (|| -> anyhow::Result<()> {
        // Owned pre-build lock: generate and hold the exact resolution bytes
        // before compilation, then build --locked against them.
        let owned_lock = generate_owned_pre_build_lock(staging, process)?;
        let pre_build_envelope =
            capture_compiled_input_envelope_with_lock(spec, process, Some(owned_lock.bytes()))
                .unwrap_or_default();
        let output = process.capture(&invocation).context("cached runner Cargo build")?;
        if !output.status.success() {
            return Err(anyhow::Error::new(CargoFailed {
                status: output.status,
                stdout: output.stdout,
                stderr: output.stderr,
            }));
        }
        let built = cargo_executable(&output.stdout)
            .ok_or_else(|| anyhow::anyhow!("Cargo did not report one runner executable"))?;
        // A diagnostic endpoint comparison remains a refusal check, never an
        // immutable-input or Aâ†’Bâ†’A proof. The complete envelope is still gated.
        if grammar_candidate_key(spec, process)?.as_deref() != Some(key) {
            anyhow::bail!("runner candidate changed during compilation");
        }
        if !owned_lock.matches_staging(staging) {
            anyhow::bail!("runner pre-build Cargo.lock changed during compilation");
        }
        if let Some(custody) = &custody
            && !custody.verify_intact()
        {
            anyhow::bail!("runner grammar custody copies changed during compilation");
        }
        let post_build_envelope =
            capture_compiled_input_envelope_with_lock(spec, process, Some(owned_lock.bytes()))
                .unwrap_or_default();
        if let (Some(pre), Some(post)) = (&pre_build_envelope, &post_build_envelope)
            && !pre.admits_reuse_of(post)
        {
            anyhow::bail!("runner compiled-input envelope changed during compilation");
        }
        let copied = reservation.copy(Artifact::Executable, &built).context(CacheStorageFailure)?;
        let built_unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let manifest = serde_json::json!({
            "protocol": RUNNER_PROTOCOL_VERSION,
            "key": key,
            "cli_version": env!("CARGO_PKG_VERSION"),
            "built_unix": built_unix,
            "exe": {"file": Artifact::Executable.name(), "sha256": hex_digest(copied.sha256), "len": copied.len},
        });
        let manifest = serde_json::to_vec_pretty(&manifest).context(CacheStorageFailure)?;
        if !valid_manifest(&manifest, key, &copied) {
            anyhow::bail!("incomplete copied runner artifact");
        }
        reservation.write(Artifact::Manifest, &manifest).context(CacheStorageFailure)?;
        // This lock was generated and held before the build and verified
        // byte-identical above, so it is pre-build resolution evidence.
        reservation.copy(Artifact::Lockfile, &staging.join("Cargo.lock"))
            .context(CacheStorageFailure)?;
        reservation.write(Artifact::BuildLog, &tail_bytes(&output.stderr, BUILD_LOG_TAIL))
            .context(CacheStorageFailure)?;
        Ok(())
    })().context(CacheExecutionAttempted);
    if let Err(error) = assembly {
        // The compiler never received the artifact directory. Aborting only
        // these exact internally claimed IO files does not infer child cleanup.
        // Scratch is retained, including on natural Cargo failure or cancellation.
        return match reservation.abort() {
            Ok(()) => Err(error),
            Err(completion) => Err(error.context(completion)),
        };
    }
    reservation
        .publish()
        .context(CacheStorageFailure)
        .context(CacheExecutionAttempted)?;
    let lease = validate_entry(config, key)
        .context(CacheExecutionAttempted)?
        .ok_or_else(|| anyhow::anyhow!("published runner artifact failed validation"))
        .context(CacheExecutionAttempted)?;
    Ok(CachedBuild::Ready(lease))
}

fn hash_str(hasher: &mut Sha256, value: &str) {
    hasher.update(b"\0str=");
    hasher.update(value.as_bytes());
}

fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn hash_opt_env(hasher: &mut Sha256, name: &str) {
    hasher.update(b"\0env=");
    hasher.update(name.as_bytes());
    hasher.update(b"=");
    if let Ok(value) = std::env::var(name) {
        hasher.update(b"1\0");
        hasher.update(value.as_bytes());
    } else {
        hasher.update(b"0\0");
    }
}

fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        out.push(char::from_digit(u32::from(*byte) >> 4, 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(*byte) & 0xF, 16).unwrap_or('0'));
    }
    out
}

/// Slash-normalized path relative to the grammar base directory.
fn path_suffix_rooted(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Slash-normalized path of `file` below `base`.
fn path_suffix(file: &Path, base: &Path) -> String {
    file.strip_prefix(base)
        .map(path_suffix_rooted)
        .unwrap_or_else(|_| file.display().to_string())
}

fn tail_bytes(bytes: &[u8], limit: usize) -> Vec<u8> {
    if bytes.len() <= limit {
        return bytes.to_vec();
    }
    bytes[bytes.len() - limit..].to_vec()
}

/// Cargo reports the actual selected executable path, including target triples
/// and target-dir configuration. Never guess the layout or a shared filename.
fn cargo_executable(stdout: &[u8]) -> Option<PathBuf> {
    let mut executable = None;
    for line in stdout.split(|byte| *byte == b'\n') {
        let Ok(message) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact"
            || message["target"]["name"] != "adze-cli-parse-runner"
            || !message["target"]["kind"]
                .as_array()?
                .iter()
                .any(|kind| kind == "bin")
        {
            continue;
        }
        let path = message["executable"].as_str()?;
        if executable.replace(PathBuf::from(path)).is_some() {
            return None;
        }
    }
    executable
}

#[cfg(test)]
mod tests {
    use super::RUNNER_PROTOCOL_VERSION;
    use std::path::{Path, PathBuf};

    fn test_spec<'a>(grammar: &'a Path, module: &'a str) -> super::RunnerSpec<'a> {
        super::RunnerSpec {
            grammar,
            module,
            cargo_toml: "[package]\nname = \"t\"\n".to_string(),
            build_rs: "fn main() {}".to_string(),
            main_rs: format!("// {module}"),
        }
    }

    // Independent identity input: these tests exercise path/content hashing,
    // while the required native controller acquires real rustc/build output.
    fn candidate_key(spec: &super::RunnerSpec<'_>) -> Option<String> {
        Some(super::finish_candidate_key(
            super::candidate_hasher(spec)?,
            "release: fixture\nhost: fixture\n",
        ))
    }

    fn write_grammar(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, content).expect("write grammar fixture");
        path
    }

    fn manifest(key: &str, bytes: &[u8]) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "protocol": RUNNER_PROTOCOL_VERSION,
            "key": key,
            "cli_version": env!("CARGO_PKG_VERSION"),
            "built_unix": 1,
            "exe": {
                "file": super::Artifact::Executable.name(),
                "sha256": super::hex_digest(super::hash_bytes(bytes)),
                "len": bytes.len(),
            },
        }))
        .unwrap()
    }

    fn publish_fixture(
        root: &Path,
        key: &str,
        bytes: &[u8],
        manifest: &[u8],
    ) -> (super::CacheConfig, PathBuf) {
        let config = super::CacheConfig {
            root: root.to_path_buf(),
            max_entries: 2,
        };
        let store = super::open_store(&config).unwrap();
        let mut writer = store.reserve(key, 4096).unwrap();
        writer.write(super::Artifact::Executable, bytes).unwrap();
        writer.write(super::Artifact::Manifest, manifest).unwrap();
        writer.publish().unwrap();
        // Observe the actual store directory; expected contents stay literal.
        let entries: Vec<_> = std::fs::read_dir(root.join("owned-store-v1"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("entry-")
            })
            .collect();
        assert_eq!(entries.len(), 1);
        (config, entries.into_iter().next().unwrap())
    }

    fn validates(config: &super::CacheConfig, key: &str) -> bool {
        match super::validate_entry(config, key) {
            Ok(Some(lease)) => {
                lease.cancel().unwrap();
                true
            }
            Ok(None) | Err(_) => false,
        }
    }

    const SINGLE: &str = "#[adze::grammar(\"tiny\")]\npub mod grammar {\n}\n";

    #[test]
    fn incomplete_dependency_custody_never_admits_production_reuse() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let spec = test_spec(&grammar, "grammar");
        assert!(candidate_key(&spec).is_some());
        assert!(
            super::build_key(&spec).is_none(),
            "partial candidate identity cannot authorize execution"
        );
    }

    #[test]
    fn nested_modules_hash_the_actual_child_not_a_sibling_decoy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            "mod foo;
",
        );
        write_grammar(
            temp.path(),
            "foo.rs",
            "mod bar;
",
        );
        write_grammar(
            temp.path(),
            "bar.rs",
            "const V: u8 = 99;
",
        );
        std::fs::create_dir(temp.path().join("foo")).expect("module dir");
        let child = write_grammar(
            &temp.path().join("foo"),
            "bar.rs",
            "const V: u8 = 1;
",
        );
        let before = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        std::fs::write(
            &child,
            "const V: u8 = 2;
",
        )
        .expect("edit actual child");
        let after = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        assert_ne!(before, after);
        write_grammar(
            temp.path(),
            "bar.rs",
            "const V: u8 = 100;
",
        );
        assert_eq!(
            after,
            candidate_key(&test_spec(&grammar, "grammar")).expect("key")
        );
    }

    #[test]
    fn inline_modules_use_their_module_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            "mod foo { mod bar; }
",
        );
        std::fs::create_dir(temp.path().join("foo")).expect("module dir");
        let child = write_grammar(
            &temp.path().join("foo"),
            "bar.rs",
            "const V: u8 = 1;
",
        );
        let before = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        std::fs::write(
            child,
            "const V: u8 = 2;
",
        )
        .expect("edit inline child");
        assert_ne!(
            before,
            candidate_key(&test_spec(&grammar, "grammar")).expect("key")
        );
    }

    #[test]
    fn raw_text_and_binary_includes_hash_bytes_without_rust_parsing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            "const T: &str = include_str!(\"data.txt\"); const B: &[u8] = include_bytes!(\"data.bin\");",
        );
        std::fs::write(temp.path().join("data.txt"), "this is not Rust!").expect("text");
        std::fs::write(temp.path().join("data.bin"), [255, 0, 128]).expect("binary");
        let before = candidate_key(&test_spec(&grammar, "grammar")).expect("raw include key");
        std::fs::write(temp.path().join("data.bin"), [254, 0, 128]).expect("changed binary");
        assert_ne!(
            before,
            candidate_key(&test_spec(&grammar, "grammar")).expect("key")
        );
    }

    #[test]
    fn raw_hashed_module_is_still_parsed_for_its_children() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", "mod a; mod b;");
        write_grammar(
            temp.path(),
            "a.rs",
            "const B: &[u8] = include_bytes!(\"b.rs\");",
        );
        write_grammar(temp.path(), "b.rs", "mod child;");
        std::fs::create_dir(temp.path().join("b")).expect("module dir");
        let child = write_grammar(&temp.path().join("b"), "child.rs", "const V: u8 = 1;");
        let before = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        std::fs::write(&child, "const V: u8 = 2;").expect("edit child");
        assert_ne!(
            before,
            candidate_key(&test_spec(&grammar, "grammar")).expect("key")
        );
    }

    #[test]
    fn include_nested_in_another_macro_refuses_candidate() {
        let temp = tempfile::tempdir().expect("tempdir");
        for source in [
            "const X: &str = concat!(include_str!(\"data.txt\"));",
            "const X: &[u8] = [include_bytes!(\"data.bin\")][0];",
        ] {
            let grammar = write_grammar(temp.path(), "grammar.rs", source);
            assert!(
                candidate_key(&test_spec(&grammar, "grammar")).is_none(),
                "nested include must refuse: {source}"
            );
            std::fs::remove_file(&grammar).expect("clean grammar");
        }
    }

    #[test]
    fn test_rust_include_refuses_candidate_independent_of_qualification() {
        let temp = tempfile::tempdir().expect("tempdir");
        for (name, reason) in [
            ("include", "Rust include! requires Cargo validation"),
            ("std::include", "Rust include! requires Cargo validation"),
            ("::core::include", "Rust include! requires Cargo validation"),
            ("local::include", "Rust include! requires Cargo validation"),
            (
                "local::include_str",
                "grammar uses dynamic or qualified raw includes that cannot be fingerprinted",
            ),
            (
                "local::include_bytes",
                "grammar uses dynamic or qualified raw includes that cannot be fingerprinted",
            ),
        ] {
            let source = syn::parse_file(&format!("const X: () = {name}!(\"fixture.txt\");"))
                .expect("parse fixture");
            let mut closure = Vec::new();
            let mut seen = super::ClosureSeen::default();
            let mut budget = 64;
            let err = super::scan_includes(
                &source,
                temp.path(),
                temp.path(),
                &mut closure,
                &mut seen,
                &mut budget,
            )
            .expect_err("candidate must refuse before reading the include");
            assert_eq!(err.0, reason, "{name}");
            assert!(closure.is_empty());
            assert!(seen.raw.is_empty());
            assert_eq!(budget, 64);
        }
    }

    #[test]
    fn explicit_module_path_refuses_candidate_even_with_a_decoy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", "mod foo;");
        write_grammar(
            temp.path(),
            "foo.rs",
            r#"#[path = "picked.rs"] mod picked; pub use picked::ACTUAL;"#,
        );
        // rustc resolves the explicit path beside foo.rs, not under foo/.
        write_grammar(temp.path(), "picked.rs", "pub const ACTUAL: u8 = 1;");
        let virtual_dir = temp.path().join("foo");
        std::fs::create_dir(&virtual_dir).expect("virtual module directory");
        write_grammar(&virtual_dir, "picked.rs", "pub const DECOY: u8 = 99;");

        assert!(
            candidate_key(&test_spec(&grammar, "grammar")).is_none(),
            "an explicit path must not produce a candidate based on the decoy"
        );
    }

    #[test]
    fn conditional_path_overrides_refuse_candidate_reuse() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            "#[cfg_attr(unix, path = \"other.rs\")] mod foo;",
        );
        write_grammar(temp.path(), "foo.rs", "");
        write_grammar(temp.path(), "other.rs", "");
        assert!(candidate_key(&test_spec(&grammar, "grammar")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn private_cache_root_rejects_writable_roots_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("private");
        assert!(super::prepare_private_root(&root));
        let link = temp.path().join("link");
        symlink(&root, &link).expect("symlink");
        assert!(!super::prepare_private_root(&link));
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777))
            .expect("permissions");
        assert!(!super::prepare_private_root(&root));
        assert_eq!(
            std::fs::metadata(&root)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777,
            0o777,
            "never chmod an untrusted existing directory"
        );
        let insecure_parent = temp.path().join("insecure");
        std::fs::create_dir(&insecure_parent).expect("parent");
        std::fs::set_permissions(&insecure_parent, std::fs::Permissions::from_mode(0o777))
            .expect("parent mode");
        assert!(!super::prepare_private_root(&insecure_parent.join("cache")));
    }

    #[cfg(unix)]
    #[test]
    fn self_consistent_entry_symlinks_are_not_trusted() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("cache");
        std::fs::create_dir(&root).expect("root");
        let key = "d".repeat(64);
        let bytes = b"runner bytes";
        let (config, entry) = publish_fixture(&root, &key, bytes, &manifest(&key, bytes));
        assert!(validates(&config, &key));
        let outside = temp.path().join("outside-entry");
        std::fs::rename(&entry, &outside).expect("move entry");
        symlink(&outside, &entry).expect("entry symlink");
        assert!(!validates(&config, &key));
        std::fs::remove_file(&entry).expect("unlink entry");
        std::fs::rename(&outside, &entry).expect("restore entry");
        let external_runner = temp.path().join("external-runner");
        let executable = entry.join(super::Artifact::Executable.name());
        std::fs::rename(&executable, &external_runner).expect("move runner");
        symlink(&external_runner, &executable).expect("runner symlink");
        assert!(!validates(&config, &key));
        assert_eq!(std::fs::read(external_runner).unwrap(), bytes);
    }

    #[test]
    fn staging_failure_never_returns_an_unclaimed_path() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("not-a-directory");
        std::fs::write(&file, "sentinel").expect("file");
        assert!(super::claim_staging_dir(&file).is_none());
        assert_eq!(std::fs::read_to_string(file).expect("file"), "sentinel");
    }

    #[test]
    fn cargo_artifact_messages_select_the_reported_target_executable() {
        let message = serde_json::json!({"reason": "compiler-artifact", "target": {"name": "adze-cli-parse-runner", "kind": ["bin"]}, "executable": "/configured/target/host-triple/debug/adze-cli-parse-runner"});
        let stdout = serde_json::to_vec(&message).expect("json");
        assert_eq!(
            super::cargo_executable(&stdout),
            Some(PathBuf::from(
                "/configured/target/host-triple/debug/adze-cli-parse-runner"
            ))
        );
        assert!(super::cargo_executable(b"not an artifact").is_none());
        let duplicate = [stdout.as_slice(), b"\n", stdout.as_slice()].concat();
        assert!(
            super::cargo_executable(&duplicate).is_none(),
            "ambiguous artifacts require Cargo fallback"
        );
    }

    #[test]
    fn key_is_stable_and_content_addressed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let first = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        let second = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        assert_eq!(first, second, "same bytes must produce the same key");
        assert_eq!(first.len(), 64, "key must be a sha256 hex digest");
    }

    #[test]
    fn test_grammar_and_raw_include_reads_share_the_remaining_byte_budget() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = temp.path().join("grammar.rs");
        std::fs::File::create(&grammar)
            .unwrap()
            .set_len(super::MAX_CLOSURE_BYTES + 1)
            .unwrap();
        assert!(candidate_key(&test_spec(&grammar, "grammar")).is_none());

        std::fs::write(
            &grammar,
            format!("{SINGLE}const DATA: &[u8] = include_bytes!(\"data.bin\");\n"),
        )
        .unwrap();
        let included = temp.path().join("data.bin");
        std::fs::File::create(&included)
            .unwrap()
            .set_len(super::MAX_CLOSURE_BYTES)
            .unwrap();
        assert!(candidate_key(&test_spec(&grammar, "grammar")).is_none());
        std::fs::write(&included, b"literal data").unwrap();
        assert!(candidate_key(&test_spec(&grammar, "grammar")).is_some());
        assert!(super::build_key(&test_spec(&grammar, "grammar")).is_none());
    }

    #[test]
    fn test_bounded_entry_validation_refuses_partial_or_oversized_files_without_mutation() {
        let temp = tempfile::tempdir().expect("tempdir");
        let key = "e".repeat(64);
        let bytes = b"abc";
        let (config, entry) = publish_fixture(temp.path(), &key, bytes, &manifest(&key, bytes));
        let executable = entry.join(super::Artifact::Executable.name());
        let manifest_path = entry.join("manifest.json");
        assert!(validates(&config, &key));
        std::fs::write(&executable, b"abc excess").unwrap();
        assert!(!validates(&config, &key));
        assert_eq!(std::fs::read(&executable).unwrap(), b"abc excess");
        std::fs::write(&executable, b"abc").unwrap();
        let identity = super::runner_cache_io::digest_regular(&executable, 3).unwrap();
        assert_eq!(
            super::hex_digest(identity.sha256),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let mut invalid: serde_json::Value =
            serde_json::from_slice(&manifest(&key, bytes)).unwrap();
        for invalid_len in [0, super::MAX_EXECUTABLE_BYTES + 1] {
            invalid["exe"]["len"] = invalid_len.into();
            let encoded = serde_json::to_vec(&invalid).unwrap();
            assert!(!super::valid_manifest(&encoded, &key, &identity));
            std::fs::write(&manifest_path, encoded).unwrap();
            assert!(!validates(&config, &key));
        }
        std::fs::write(&manifest_path, b"{\"protocol\":").unwrap();
        assert!(!validates(&config, &key));
        assert_eq!(std::fs::read(&manifest_path).unwrap(), b"{\"protocol\":");
        std::fs::File::create(&manifest_path)
            .unwrap()
            .set_len(super::MAX_MANIFEST_BYTES + 1)
            .unwrap();
        assert!(!validates(&config, &key));
        assert_eq!(
            std::fs::metadata(&manifest_path).unwrap().len(),
            super::MAX_MANIFEST_BYTES + 1
        );
        assert_eq!(std::fs::read(&executable).unwrap(), b"abc");
    }

    #[test]
    fn key_ignores_mtime_and_follows_bytes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let before = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        // Rewrite identical bytes (mtime changes); then change one byte.
        write_grammar(temp.path(), "grammar.rs", SINGLE);
        let same_bytes = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        assert_eq!(before, same_bytes, "mtime alone must not change the key");
        write_grammar(temp.path(), "grammar.rs", &format!("{SINGLE}// v2\n"));
        let changed = candidate_key(&test_spec(&grammar, "grammar")).expect("key");
        assert_ne!(before, changed, "changed content with any mtime must miss");
    }

    #[test]
    fn key_distinguishes_relative_resolution() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root_a = temp.path().join("a");
        let root_b = temp.path().join("b");
        std::fs::create_dir_all(&root_a).expect("mkdir a");
        std::fs::create_dir_all(&root_b).expect("mkdir b");
        let with_mod = "#[adze::grammar(\"tiny\")]\npub mod grammar {\n}\nmod shared;\n";
        write_grammar(&root_a, "grammar.rs", with_mod);
        write_grammar(&root_b, "grammar.rs", with_mod);
        std::fs::write(root_a.join("shared.rs"), "pub const V: u32 = 1;\n").expect("sibling a");
        std::fs::write(root_b.join("shared.rs"), "pub const V: u32 = 2;\n").expect("sibling b");
        let grammar_a = root_a.join("grammar.rs");
        let grammar_b = root_b.join("grammar.rs");
        let key_a = candidate_key(&test_spec(&grammar_a, "grammar")).expect("key a");
        let key_b = candidate_key(&test_spec(&grammar_b, "grammar")).expect("key b");
        assert_ne!(
            key_a, key_b,
            "identical root bytes with different sibling resolution must not collide"
        );
        // Identical layout and bytes share the key (same binary either way).
        std::fs::write(root_b.join("shared.rs"), "pub const V: u32 = 1;\n").expect("align sibling");
        let key_b_aligned = candidate_key(&test_spec(&grammar_b, "grammar")).expect("key b2");
        assert_eq!(key_a, key_b_aligned);
    }

    #[test]
    fn dynamic_include_refuses_caching() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            "#[adze::grammar(\"tiny\")]\npub mod grammar {\n}\nconst H: &str = include!(concat!(\"a\", \".txt\"));\n",
        );
        assert!(
            candidate_key(&test_spec(&grammar, "grammar")).is_none(),
            "dynamic include! inputs cannot be fingerprinted"
        );
    }

    #[test]
    fn missing_module_refuses_caching() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            "#[adze::grammar(\"tiny\")]\npub mod grammar {\n}\nmod absent;\n",
        );
        assert!(
            candidate_key(&test_spec(&grammar, "grammar")).is_none(),
            "unresolvable modules must fall back to the legacy build"
        );
    }

    #[test]
    fn corrupt_entry_never_validates() {
        for malformed in [true, false] {
            let temp = tempfile::tempdir().expect("tempdir");
            let key = "a".repeat(64);
            let bytes = b"bytes";
            let encoded = if malformed {
                b"not json".to_vec()
            } else {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&manifest(&key, bytes)).unwrap();
                value["exe"]["sha256"] = "0".repeat(64).into();
                serde_json::to_vec(&value).unwrap()
            };
            let (config, entry) = publish_fixture(temp.path(), &key, bytes, &encoded);
            // The file store has authentic copies of these fixture bytes; the
            // runner-level manifest must independently refuse invalid claims.
            assert!(!validates(&config, &key));
            assert_eq!(std::fs::read(entry.join("manifest.json")).unwrap(), encoded);
            assert_eq!(
                std::fs::read(entry.join(super::Artifact::Executable.name())).unwrap(),
                bytes
            );
        }
    }

    #[test]
    fn staging_claim_never_reuses_collisions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("cache");
        std::fs::create_dir_all(&root).expect("cache root");
        let pid = std::process::id();
        let taken = root.join(format!(".staging-{pid}-0"));
        std::fs::create_dir_all(&taken).expect("colliding staging");
        std::fs::write(taken.join("sentinel"), "foreign").expect("sentinel");
        let claimed = super::claim_staging_dir(&root).expect("owned staging");
        assert_ne!(claimed, taken);
        assert!(claimed.is_dir());
        assert_eq!(
            std::fs::read_to_string(taken.join("sentinel")).expect("sentinel"),
            "foreign"
        );
    }

    #[test]
    fn test_fingerprint_success_is_the_only_memoized_outcome() {
        use std::cell::Cell;
        use std::sync::Mutex;

        let cache = Mutex::new(None);
        let attempts = Cell::new(0);
        assert_eq!(
            super::memoized_fingerprint(&cache, || {
                attempts.set(attempts.get() + 1);
                Ok(None)
            })
            .unwrap(),
            None
        );
        let error = super::memoized_fingerprint(&cache, || {
            attempts.set(attempts.get() + 1);
            Err(anyhow::anyhow!("fixture refusal").context(super::ProcessFailure))
        })
        .unwrap_err();
        assert!(error.downcast_ref::<super::ProcessFailure>().is_some());
        assert!(cache.try_lock().unwrap().is_none());
        assert_eq!(
            super::memoized_fingerprint(&cache, || {
                attempts.set(attempts.get() + 1);
                Ok(Some("release: fixture\nhost: fixture\n".to_string()))
            })
            .unwrap()
            .as_deref(),
            Some("release: fixture\nhost: fixture\n")
        );
        assert_eq!(
            super::memoized_fingerprint(&cache, || {
                panic!("a successful fingerprint must not launch another probe")
            })
            .unwrap()
            .as_deref(),
            Some("release: fixture\nhost: fixture\n")
        );
        assert_eq!(attempts.get(), 3);
    }

    #[test]
    fn test_fingerprint_busy_coordination_refuses_without_waiting_or_probe() {
        use std::sync::Mutex;

        let cache = Mutex::new(None);
        let _owner = cache.try_lock().unwrap();
        let error = super::memoized_fingerprint(&cache, || {
            panic!("the existing owner excludes a second process probe")
        })
        .unwrap_err();
        assert!(error.downcast_ref::<super::ProcessFailure>().is_some());
        assert!(format!("{error:#}").contains("already being acquired"));
        let Err(error) = super::finish_cached_build(Err(error)) else {
            panic!("fingerprint coordination refusal became cache fallback")
        };
        assert!(error.downcast_ref::<super::ProcessFailure>().is_some());
    }

    #[test]
    fn test_fingerprint_poisoned_coordination_is_a_hard_refusal() {
        use std::sync::{Arc, Mutex};

        let cache = Arc::new(Mutex::new(None));
        let owner = Arc::clone(&cache);
        assert!(
            std::thread::spawn(move || {
                let _held = owner.lock().unwrap();
                panic!("fixture owner panic poisons only this local mutex");
            })
            .join()
            .is_err()
        );
        let error = super::memoized_fingerprint(&cache, || {
            panic!("a poisoned owner must not launch another probe")
        })
        .unwrap_err();
        assert!(error.downcast_ref::<super::ProcessFailure>().is_some());
        assert!(format!("{error:#}").contains("poisoned"));
    }

    fn envelope_for(
        spec: &super::RunnerSpec<'_>,
        toolchain: &str,
        lockfile: Option<&[u8]>,
        dependencies: &[(String, Vec<u8>)],
        cargo_configs: &[(String, Option<Vec<u8>>)],
    ) -> Option<super::CompiledInputEnvelope> {
        super::envelope_from_parts(
            super::candidate_hasher(spec)?,
            toolchain,
            lockfile,
            dependencies,
            cargo_configs,
            &[("RUSTFLAGS".to_string(), None)],
        )
    }

    #[test]
    fn envelope_requires_lock_toolchain_and_dependencies() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let spec = test_spec(&grammar, "grammar");
        let deps = vec![("dep:adze".to_string(), b"pub fn x() {}".to_vec())];
        let configs: Vec<(String, Option<Vec<u8>>)> = vec![];
        assert!(envelope_for(&spec, "rustc 1.95", Some(b"lock-v1"), &deps, &configs).is_some());
        assert!(
            envelope_for(&spec, "rustc 1.95", None, &deps, &configs).is_none(),
            "no pre-build lock custody must refuse the envelope"
        );
        assert!(
            envelope_for(&spec, "rustc 1.95", Some(b""), &deps, &configs).is_none(),
            "empty lock must refuse"
        );
        assert!(
            envelope_for(&spec, "  ", Some(b"lock-v1"), &deps, &configs).is_none(),
            "missing toolchain identity must refuse"
        );
        assert!(
            envelope_for(&spec, "rustc 1.95", Some(b"lock-v1"), &[], &configs).is_none(),
            "no dependency identity must refuse (floating/version-only deps)"
        );
        assert!(
            envelope_for(
                &spec,
                "rustc 1.95",
                Some(b"lock-v1"),
                &[("dep:adze".to_string(), Vec::new())],
                &configs
            )
            .is_none(),
            "empty dependency bytes must refuse"
        );
    }

    #[test]
    fn envelope_changes_when_any_compiled_input_changes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let deps = vec![("dep:adze".to_string(), b"pub fn x() {}".to_vec())];
        let configs = vec![("cfg:.cargo/config.toml".to_string(), None)];
        let base_spec = test_spec(&grammar, "grammar");
        let base = envelope_for(
            &base_spec,
            "rustc 1.95 host-a",
            Some(b"lock-v1"),
            &deps,
            &configs,
        )
        .expect("complete envelope");
        // Identical inputs are stable, and build_key still refuses reuse.
        let again = envelope_for(
            &base_spec,
            "rustc 1.95 host-a",
            Some(b"lock-v1"),
            &deps,
            &configs,
        )
        .expect("complete envelope");
        assert_eq!(base, again);
        assert!(base.admits_reuse_of(&again));
        assert!(
            super::build_key(&base_spec).is_none(),
            "a complete envelope alone must not enable warm reuse in this slice"
        );
        // Source (grammar bytes) change.
        write_grammar(temp.path(), "grammar.rs", &format!("{SINGLE}// v2\n"));
        let changed_source = envelope_for(
            &test_spec(&grammar, "grammar"),
            "rustc 1.95 host-a",
            Some(b"lock-v1"),
            &deps,
            &configs,
        )
        .expect("envelope");
        assert_ne!(base, changed_source, "grammar change must change envelope");
        assert!(!base.admits_reuse_of(&changed_source));
        write_grammar(temp.path(), "grammar.rs", SINGLE);
        // Rendered config (Cargo.toml template) change.
        let mut config_spec = test_spec(&grammar, "grammar");
        config_spec.cargo_toml = "[package]\nname = \"t2\"\n".to_string();
        assert_ne!(
            base,
            envelope_for(
                &config_spec,
                "rustc 1.95 host-a",
                Some(b"lock-v1"),
                &deps,
                &configs
            )
            .expect("envelope"),
            "rendered Cargo.toml change must change envelope"
        );
        // Dependency bytes change.
        assert_ne!(
            base,
            envelope_for(
                &base_spec,
                "rustc 1.95 host-a",
                Some(b"lock-v1"),
                &[("dep:adze".to_string(), b"pub fn x() { /*v2*/ }".to_vec())],
                &configs
            )
            .expect("envelope"),
            "dependency change must change envelope"
        );
        // Cargo config: absent -> present, and present bytes change.
        let with_config = envelope_for(
            &base_spec,
            "rustc 1.95 host-a",
            Some(b"lock-v1"),
            &deps,
            &[(
                "cfg:.cargo/config.toml".to_string(),
                Some(b"[build]\n".to_vec()),
            )],
        )
        .expect("envelope");
        assert_ne!(
            base, with_config,
            "cargo config appearing must change envelope"
        );
        assert_ne!(
            with_config,
            envelope_for(
                &base_spec,
                "rustc 1.95 host-a",
                Some(b"lock-v1"),
                &deps,
                &[(
                    "cfg:.cargo/config.toml".to_string(),
                    Some(b"[build]\nrustflags=[]\n".to_vec()),
                )],
            )
            .expect("envelope"),
            "cargo config change must change envelope"
        );
        // Toolchain identity change.
        assert_ne!(
            base,
            envelope_for(
                &base_spec,
                "rustc 1.96 host-a",
                Some(b"lock-v1"),
                &deps,
                &configs
            )
            .expect("envelope"),
            "toolchain change must change envelope"
        );
        assert_ne!(
            base,
            envelope_for(
                &base_spec,
                "rustc 1.95 host-b",
                Some(b"lock-v1"),
                &deps,
                &configs
            )
            .expect("envelope"),
            "host change must change envelope"
        );
        // Resolved lock change.
        assert_ne!(
            base,
            envelope_for(
                &base_spec,
                "rustc 1.95 host-a",
                Some(b"lock-v2"),
                &deps,
                &configs
            )
            .expect("envelope"),
            "lock change must change envelope"
        );
    }

    #[test]
    fn owned_pre_build_lock_refuses_empty_and_detects_change() {
        assert!(super::OwnedPreBuildLock::from_bytes(Vec::new()).is_none());
        let lock = super::OwnedPreBuildLock::from_bytes(b"lock-v1".to_vec()).expect("lock");
        let temp = tempfile::tempdir().expect("tempdir");
        let staging = temp.path();
        std::fs::write(staging.join("Cargo.lock"), b"lock-v1").unwrap();
        assert!(
            lock.matches_staging(staging),
            "unchanged staging lock must match owned pre-build lock"
        );
        std::fs::write(staging.join("Cargo.lock"), b"lock-v2").unwrap();
        assert!(
            !lock.matches_staging(staging),
            "changed staging lock must not match owned pre-build lock"
        );
        std::fs::write(staging.join("Cargo.lock"), b"lock-v1").unwrap();
        assert!(lock.matches_staging(staging));
    }

    #[test]
    fn grammar_custody_compiler_consumes_owned_copy_not_original() {
        // A->B->A witness: mutate the original after custody is taken, then
        // restore it. A pre/post envelope comparison cannot see this, so the
        // discriminating proof is that rendered templates point at the owned
        // custody copy and that copy still holds the A bytes.
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let staging = temp.path().join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        let mut spec = test_spec(&grammar, "grammar");
        spec.build_rs = format!(
            "fn main() {{ let g = {:?}; }}",
            grammar.display().to_string()
        );
        spec.main_rs = format!("#[path = {:?}] mod g;", grammar.display().to_string());
        let custody = super::take_grammar_custody(&spec, &staging).expect("grammar custody");
        let custody_grammar = custody.grammar_path().to_path_buf();
        assert!(
            custody_grammar.starts_with(&staging),
            "custody grammar must live in owned staging"
        );
        assert_ne!(custody_grammar, grammar);
        assert_eq!(std::fs::read(&custody_grammar).unwrap(), SINGLE.as_bytes());
        let build_rs = custody.redirect_template(&spec.build_rs, &spec);
        let main_rs = custody.redirect_template(&spec.main_rs, &spec);
        assert!(
            build_rs.contains(&custody_grammar.display().to_string().replace('\\', "\\\\")),
            "build.rs must consume custody copy: {build_rs}"
        );
        assert!(
            main_rs.contains(&custody_grammar.display().to_string().replace('\\', "\\\\")),
            "main.rs must consume custody copy: {main_rs}"
        );
        assert!(!build_rs.contains(&grammar.display().to_string().replace('\\', "\\\\")));
        // A -> B -> A on the original during the (simulated) build window.
        write_grammar(temp.path(), "grammar.rs", &format!("{SINGLE}// B\n"));
        write_grammar(temp.path(), "grammar.rs", SINGLE);
        assert_eq!(
            std::fs::read(&custody_grammar).unwrap(),
            SINGLE.as_bytes(),
            "custody copy is unaffected by A->B->A on the original"
        );
        assert!(
            custody.verify_intact(),
            "owned custody copies must remain intact"
        );
        assert!(
            super::build_key(&spec).is_none(),
            "custody proof in this slice must not enable warm reuse"
        );
        // Tampering with the owned copy itself is detected.
        std::fs::write(&custody_grammar, b"tampered").unwrap();
        assert!(
            !custody.verify_intact(),
            "tampered custody copy must fail verification"
        );
    }

    #[test]
    fn envelope_with_owned_lock_still_does_not_enable_reuse() {
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
        let spec = test_spec(&grammar, "grammar");
        let deps = vec![("dep:adze".to_string(), b"pub fn x() {}".to_vec())];
        let lock = super::OwnedPreBuildLock::from_bytes(b"lock-v1".to_vec()).expect("lock");
        let env = super::envelope_from_parts(
            super::candidate_hasher(&spec).expect("hasher"),
            "rustc 1.95 host-a",
            Some(lock.bytes()),
            &deps,
            &[],
            &[],
        )
        .expect("envelope with owned lock");
        assert!(!env.digest().is_empty());
        assert!(super::build_key(&spec).is_none());
    }

    #[test]
    fn test_cache_fallback_requires_explicit_storage_failure() {
        let result = super::finish_cached_build(Err(
            anyhow::anyhow!("fixture disk failure").context(super::CacheStorageFailure)
        ))
        .unwrap();
        assert!(matches!(result, super::CachedBuild::Unavailable));
        let Err(unknown) = super::finish_cached_build(Err(anyhow::anyhow!("unknown refusal")))
        else {
            panic!("unknown errors must not become cache fallback")
        };
        assert!(unknown.to_string().contains("unknown refusal"));
        let Err(process) =
            super::finish_cached_build(Err(anyhow::anyhow!("fixture process failure")
                .context(super::ProcessFailure)
                .context(super::CacheStorageFailure)))
        else {
            panic!("outer storage context must not consume a process refusal")
        };
        assert!(process.downcast_ref::<super::ProcessFailure>().is_some());
        let Err(after_execution) =
            super::finish_cached_build(Err(anyhow::anyhow!("fixture finalization failure")
                .context(super::CacheExecutionAttempted)
                .context(super::CacheStorageFailure)))
        else {
            panic!("a completed semantic operation must not trigger fresh fallback")
        };
        assert!(
            after_execution
                .downcast_ref::<super::CacheExecutionAttempted>()
                .is_some()
        );
    }
}
