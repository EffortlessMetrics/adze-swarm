//! Content-addressed cache for compiled static parse runners (issue #1067).
//!
//! Implements pinned builds, keys and publication; production reuse is refused.
//! Only compiled runners are eligible for future caching, never parse results.
//! Input parses fresh.
//!
//! # Admission boundary
//!
//! Direct executable reuse is currently refused for production runners, so every
//! production parse uses the existing Cargo checked temporary-project path. That
//! path keeps compiled dependencies between runs, never the runner itself; see
//! `runner_build_dir`.
//!
//! `runner_build_inputs` pins what a cached build reads and refuses what it
//! cannot pin. A complete key alone never authorizes execution; turning reuse on
//! is a separate decision under #1067.
//!
//! # Artifact ownership and concurrency
//!
//! The private fixed-slot store reserves artifact bytes before writing them.
//! Durable store/generation/owner tokens and independently opened nonblocking
//! file locks protect publication, execution leases and retirement. Namespace
//! changes atomically publish complete bounded records; Drop, PID and age never
//! clear ownership. Old cache directories and pathname locks are not imported.
//! Compiler scratch is separate. It is removed after the build, and retained
//! whenever process cleanup is unproved. No Cargo child receives an artifact-store path.
//!
//! # Protocol dependency (#1066)
//!
//! Both execution paths use the shared private version-2 frame and bounded
//! Linux/Windows process boundary. Cargo and rustc output remain raw process
//! output. Capture/setup/cancellation refusals are hard errors, never misses.
//! This transport repair does not authorize reuse. [`RUNNER_PROTOCOL_VERSION`] is the shared protocol authority.

use crate::runner_build_dir::RunnerBuildDir;
use crate::runner_build_inputs::{BuildInputs, snapshot_path};
use crate::runner_cache_io;
use crate::runner_cache_store::{self, ActiveLease, Artifact, Limits, Store, UnstartedLease};
use crate::runner_invocation::{
    OwnedCleanupReceipt, ProcessFailure, ProcessRunner, RunnerInvocation,
};
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsString;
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

/// Fully rendered inputs for one cached runner compilation. The templates name
/// the grammar by its place in the private copy, never by its original path.
pub(crate) struct RunnerSpec<'a> {
    /// Absolute original grammar path.
    pub grammar: &'a Path,
    /// Top-level `#[adze::grammar]` module name.
    pub module: &'a str,
    /// Generated package and binary target name.
    pub package: &'a str,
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

/// A Cargo command for a cached build failed. The caller repeats the build the
/// ordinary way, whose errors name the user's files instead of the copy.
#[derive(Debug)]
pub(crate) struct CargoFailed {
    /// Runner project build exit status.
    pub status: std::process::ExitStatus,
    /// Captured build stderr, which holds the rendered diagnostics.
    pub stderr: Vec<u8>,
}

impl std::fmt::Display for CargoFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "cached runner build failed ({}): {}",
            self.status,
            String::from_utf8_lossy(&tail_bytes(&self.stderr, BUILD_LOG_TAIL))
        )
    }
}

impl std::error::Error for CargoFailed {}

/// Cargo finished, but its result cannot be stored under the key. No runner has
/// started, so an ordinary build may still answer the parse.
#[derive(Debug)]
pub(crate) struct RunnerUnusable(&'static str);

impl std::fmt::Display for RunnerUnusable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for RunnerUnusable {}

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
pub(crate) struct CacheSkip(pub(crate) String);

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
    // Other platforms cannot prove that a build or a runner has finished.
    if build_key(spec).is_none() || !cfg!(any(target_os = "linux", windows)) {
        return Ok(CachedBuild::Unavailable);
    }
    let Some(config) = cache_config() else {
        return Ok(CachedBuild::Unavailable);
    };
    let Some(inputs) = BuildInputs::acquire(spec, &config.root, std::env::vars_os(), process)?
    else {
        return Ok(CachedBuild::Unavailable);
    };
    let outcome = (|| {
        if let Some(lock) = inputs.recorded_lock(&config.root)
            && let Some(lease) =
                inspect_entry(&config, &inputs.key(&lock), InvalidManifest::Retire)?
        {
            return Ok(CachedBuild::Ready(lease));
        }
        let Some(scratch) = Scratch::claim(&config.root) else {
            return Ok(CachedBuild::Unavailable);
        };
        build_and_publish(&inputs, &config, &scratch, process)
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

/// Resolve the private cache root from the environment. `None` means that the
/// user turned caching off or that no trusted private directory is available.
pub(crate) fn cache_root() -> Option<PathBuf> {
    if let Ok(flag) = std::env::var("ADZE_RUNNER_CACHE")
        && matches!(
            flag.trim().to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no" | "disabled"
        )
    {
        return None;
    }
    let root = match std::env::var_os("ADZE_RUNNER_CACHE_DIR") {
        Some(root) => PathBuf::from(root),
        None => user_cache_dir()?.join("adze"),
    };
    // Check the same path that Cargo later builds in.
    let root = std::path::absolute(root).ok()?;
    if !prepare_private_root(&root) {
        log::debug!("runner cache skipped: cache root is not private and trusted");
        return None;
    }
    Some(root)
}

/// The per-user cache directory. A shared temporary directory would belong to
/// whichever user of the machine created it first.
fn user_cache_dir() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(windows) {
        return absolute("LOCALAPPDATA");
    }
    absolute("XDG_CACHE_HOME").or_else(|| {
        let home = absolute("HOME")?;
        Some(home.join(if cfg!(target_os = "macos") {
            "Library/Caches"
        } else {
            ".cache"
        }))
    })
}

/// Resolve cache configuration from the environment.
fn cache_config() -> Option<CacheConfig> {
    let root = cache_root()?;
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
/// trusted ancestors. Platforms without a check refuse reuse.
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

#[cfg(windows)]
fn prepare_private_root(root: &Path) -> bool {
    match crate::runner_private_root_windows::prepare(root) {
        Ok(()) => true,
        Err(error) => {
            log::debug!("runner cache root: {error}");
            false
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn prepare_private_root(_root: &Path) -> bool {
    false
}

/// Compute the content-addressed key, or `None` outside the safe envelope.
fn build_key(spec: &RunnerSpec<'_>) -> Option<String> {
    // `BuildInputs` pins what a cached build reads. Turning reuse on is a
    // separate decision (#1067), so no production parse gets a key.
    let _ = spec;
    log::debug!("runner cache skipped: stored runners are not admitted; Cargo rebuild required");
    None
}

/// Read the grammar file and everything it brings in, as (path below the
/// grammar's directory, bytes) in a fixed order. A build from these bytes
/// cannot see later edits, or a file this scan did not find.
pub(crate) fn grammar_snapshot(grammar: &Path) -> Result<Vec<(String, Vec<u8>)>, CacheSkip> {
    let unresolved = || CacheSkip(format!("cannot resolve grammar file {}", grammar.display()));
    let grammar = grammar.canonicalize().map_err(|_| unresolved())?;
    let base = grammar.parent().ok_or_else(unresolved)?;
    // The build tool compiles a C scanner it finds beside the grammar, along
    // with any header that includes. This scan does not follow C includes.
    for directory in [base.to_path_buf(), base.join("scanner")] {
        for name in ["scanner.c", "scanner.cc", "scanner.cpp"] {
            if directory.join(name).symlink_metadata().is_ok() {
                return Err(CacheSkip("a C scanner requires Cargo validation".into()));
            }
        }
    }
    let mut closure = Vec::new();
    let mut seen = ClosureSeen::default();
    let mut budget = MAX_CLOSURE_BYTES;
    collect_closure(
        &grammar,
        base,
        base,
        &mut closure,
        &mut seen,
        0,
        &mut budget,
    )?;
    Ok(closure)
}

/// Parsed Rust sources and raw-hashed files are tracked separately so a
/// raw hash never blocks parsing the same file for module declarations.
#[derive(Default)]
struct ClosureSeen {
    parsed: HashSet<PathBuf>,
    raw: HashSet<PathBuf>,
    raw_include: bool,
    possible_shadow: bool,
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
    let relative = placed(&canonical, root_base)?;
    let text = String::from_utf8_lossy(&bytes);
    let parsed = crate::nesting::check(&text, 0)
        .and_then(|_| syn::parse_file(&text))
        .map_err(|error| {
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
        possible_shadow: bool,
        block_depth: usize,
        block_module: bool,
        unparsed: bool,
    }
    fn include_name(ident: &proc_macro2::Ident) -> bool {
        use syn::ext::IdentExt;
        matches!(
            ident.unraw().to_string().as_str(),
            "include" | "include_str" | "include_bytes"
        )
    }
    /// Attribute arguments are opaque tokens to syn. An include spelled there
    /// (`cfg_attr(.., doc = include_str!(..))`) is an input no visitor reaches.
    fn tokens_name_include(tokens: proc_macro2::TokenStream) -> bool {
        tokens.into_iter().any(|tree| match tree {
            proc_macro2::TokenTree::Ident(ident) => include_name(&ident),
            proc_macro2::TokenTree::Group(group) => tokens_name_include(group.stream()),
            _ => false,
        })
    }
    fn raw_name(ident: &syn::Ident) -> bool {
        use syn::ext::IdentExt;
        matches!(
            ident.unraw().to_string().as_str(),
            "include_str" | "include_bytes"
        )
    }
    impl<'ast> syn::visit::Visit<'ast> for Includes {
        fn visit_use_name(&mut self, name: &'ast syn::UseName) {
            // `use path::include_str::{self}` can also import the macro.
            self.possible_shadow |= raw_name(&name.ident) || name.ident == "self";
        }

        fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
            self.possible_shadow |= raw_name(&rename.rename);
        }

        fn visit_use_glob(&mut self, _: &'ast syn::UseGlob) {
            self.possible_shadow = true;
        }

        fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
            self.possible_shadow |=
                attr.path().is_ident("macro_use") || attr.path().is_ident("cfg_attr");
            if let syn::Meta::List(list) = &attr.meta {
                self.dynamic |= tokens_name_include(list.tokens.clone());
            }
            syn::visit::visit_attribute(self, attr);
        }

        fn visit_block(&mut self, block: &'ast syn::Block) {
            self.block_depth += 1;
            syn::visit::visit_block(self, block);
            self.block_depth -= 1;
        }

        fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
            // The module walk only follows item-level declarations. rustc also
            // accepts `#[path] mod x;` inside a function or initializer block.
            self.block_module |= self.block_depth > 0;
            syn::visit::visit_item_mod(self, module);
        }

        // syn keeps syntax it cannot interpret as raw tokens and never visits
        // them. Their contents cannot be claimed as an inspected envelope.
        fn visit_item(&mut self, item: &'ast syn::Item) {
            self.unparsed |= matches!(item, syn::Item::Verbatim(_));
            syn::visit::visit_item(self, item);
        }

        fn visit_expr(&mut self, expr: &'ast syn::Expr) {
            self.unparsed |= matches!(expr, syn::Expr::Verbatim(_));
            syn::visit::visit_expr(self, expr);
        }

        fn visit_type(&mut self, ty: &'ast syn::Type) {
            self.unparsed |= matches!(ty, syn::Type::Verbatim(_));
            syn::visit::visit_type(self, ty);
        }

        fn visit_pat(&mut self, pat: &'ast syn::Pat) {
            self.unparsed |= matches!(pat, syn::Pat::Verbatim(_));
            syn::visit::visit_pat(self, pat);
        }

        fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
            self.unparsed |= matches!(item, syn::ImplItem::Verbatim(_));
            syn::visit::visit_impl_item(self, item);
        }

        fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
            self.unparsed |= matches!(item, syn::TraitItem::Verbatim(_));
            syn::visit::visit_trait_item(self, item);
        }

        fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
            self.unparsed |= matches!(item, syn::ForeignItem::Verbatim(_));
            syn::visit::visit_foreign_item(self, item);
        }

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
                // syn does not expand aliases or opaque token bodies. Even a
                // single literal may be consumed by a renamed include_bytes!.
                _ => self.dynamic = true,
            }
            syn::visit::visit_macro(self, node);
        }
    }
    let mut found = Includes::default();
    syn::visit::Visit::visit_file(&mut found, file);
    if found.block_module {
        return Err(CacheSkip(
            "block-scoped modules require Cargo validation".into(),
        ));
    }
    if found.unparsed {
        return Err(CacheSkip(
            "unparsed syntax requires Cargo validation".into(),
        ));
    }
    if found.rust_source {
        // Rust fragments can expand in the invocation's module context.
        return Err(CacheSkip("Rust include! requires Cargo validation".into()));
    }
    if found.dynamic {
        return Err(CacheSkip(
            "grammar uses dynamic or qualified raw includes that cannot be fingerprinted".into(),
        ));
    }
    // Rust imports may change which macro consumes the literal. This syntax
    // walk does not resolve bindings, including across module boundaries.
    seen.possible_shadow |= found.possible_shadow;
    seen.raw_include |= !found.literals.is_empty();
    if seen.raw_include && seen.possible_shadow {
        return Err(CacheSkip(
            "raw include macro binding requires Cargo validation".into(),
        ));
    }
    for literal in found.literals {
        // The private copy would still name the user's own file.
        if Path::new(&literal).has_root() || Path::new(&literal).is_absolute() {
            return Err(CacheSkip("an absolute raw include is not copied".into()));
        }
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
        closure.push((placed(&canonical, root_base)?, bytes));
    }
    Ok(())
}

/// Cache only successful release/host text, never errors or unavailable probes.
/// A concurrent first probe refuses immediately instead of waiting without a
/// deadline or starting a second capture owner in the same process.
/// The first build context to ask determines the answer for this process.
pub(crate) fn rustc_fingerprint(
    process: &ProcessRunner,
    directory: &Path,
    environment: &[(OsString, OsString)],
) -> anyhow::Result<Option<String>> {
    static FINGERPRINT: Mutex<Option<String>> = Mutex::new(None);
    memoized_fingerprint(&FINGERPRINT, || {
        probe_rustc(process, directory, environment)
    })
}

/// Ask the compiler that a build in this directory and environment would use.
pub(crate) fn probe_rustc(
    process: &ProcessRunner,
    directory: &Path,
    environment: &[(OsString, OsString)],
) -> anyhow::Result<Option<String>> {
    let invocation = RunnerInvocation {
        program: "rustc".into(),
        args: vec!["-vV".into()],
        environment: environment.to_vec(),
        isolated_in: Some(directory.to_owned()),
    };
    // A compiler fingerprint is not a runner success, so it deliberately
    // drops the descendant receipt by name instead of claiming it.
    let output = process
        .capture(&invocation)
        .context("rustc fingerprint")?
        .into_output_without_custody_claim();
    if !output.status.success() {
        // A completed natural nonzero means no candidate identity. This is
        // not a process refusal, and cannot enable production cache reuse.
        return Ok(None);
    }
    Ok(toolchain_fingerprint(&output.stdout))
}

/// Keep every `rustc -vV` line. Two compilers can share a release and host
/// and still differ by commit or LLVM, which nightly and local builds do.
/// Output without both anchor lines, or not UTF-8, is not a fingerprint.
fn toolchain_fingerprint(stdout: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(stdout).ok()?;
    let mut selected = String::new();
    let (mut release, mut host) = (false, false);
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        release |= line.starts_with("release:");
        host |= line.starts_with("host:");
        selected.push_str(line);
        selected.push('\n');
    }
    (release && host).then_some(selected)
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
    inspect_entry(config, key, InvalidManifest::Preserve)
}

enum InvalidManifest {
    Preserve,
    Retire,
}

fn inspect_entry(
    config: &CacheConfig,
    key: &str,
    invalid: InvalidManifest,
) -> anyhow::Result<Option<UnstartedLease>> {
    let store = open_store(config)?;
    let lease = match store.acquire(key) {
        Ok(Some(lease)) => lease,
        Ok(None) => return Ok(None),
        Err(error) => {
            // Byte-corrupt artifacts fail verification inside acquire, so
            // no lease exists for lease-scoped retirement. Only the
            // pre-build path may attempt key-specific corrupt retirement;
            // a refused or failed attempt keeps the original error (#1269).
            if matches!(invalid, InvalidManifest::Retire)
                && matches!(store.retire_corrupt(key), Ok(true))
            {
                return Ok(None);
            }
            return Err(error).context(CacheStorageFailure);
        }
    };
    let manifest = lease.manifest().context(CacheStorageFailure);
    let identity = lease.executable_identity().context(CacheStorageFailure);
    let valid = manifest.as_ref().is_ok_and(|bytes| {
        identity
            .as_ref()
            .is_ok_and(|identity| valid_manifest(bytes, key, identity))
    });
    if !valid {
        // A failed read or an ordinary lookup never grants deletion rights.
        // Only the pre-build path may retire an intact, rejected publication.
        if matches!(invalid, InvalidManifest::Retire) && manifest.is_ok() && identity.is_ok() {
            lease.retire_rejected(key).context(CacheStorageFailure)?;
        } else {
            lease.cancel().context(CacheStorageFailure)?;
            manifest?;
            identity?;
        }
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
        // The runner finished and its owner is released: report its error as
        // an ordinary parse would.
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(completion)) => {
            Err(error.context(completion)).context(CacheExecutionAttempted)
        }
    }
}

/// Exclusively claim a staging directory owned by this process.
fn claim_staging_dir(root: &Path) -> Option<PathBuf> {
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

/// A private directory for one generated project. Dropping it removes it, unless
/// a command may have left a process that still uses it.
pub(crate) struct Scratch {
    path: PathBuf,
    in_use: Cell<bool>,
}

impl Scratch {
    pub(crate) fn claim(root: &Path) -> Option<Self> {
        Some(Self {
            path: claim_staging_dir(root)?,
            in_use: Cell::new(false),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.in_use.get() {
            log::debug!("runner cache scratch is kept: {}", self.path.display());
        } else if let Err(error) = std::fs::remove_dir_all(&self.path) {
            log::debug!("cannot remove {}: {error}", self.path.display());
        }
    }
}

/// Compile the pinned inputs in separate scratch and assemble only bounded,
/// store-owned copies. The native fixture exercises this mechanism; build_key
/// still prevents production admission.
pub(crate) fn build_and_publish(
    inputs: &BuildInputs,
    config: &CacheConfig,
    scratch: &Scratch,
    process: &ProcessRunner,
) -> anyhow::Result<CachedBuild> {
    let store = open_store(config)?;
    let staging = scratch.path();
    // Hold the kept dependencies until the executable has been copied out.
    let kept = RunnerBuildDir::claim_pinned(&config.root, inputs.package(), &inputs.context_key());
    let kept = kept.as_ref();
    inputs.write_project(staging).context(CacheStorageFailure)?;
    let lock = match inputs.recorded_lock(&config.root) {
        Some(lock) => lock,
        None => {
            // Resolving dependencies runs no grammar code. A failure can fall
            // back to the ordinary build, whose errors name the user's files.
            run_cargo(inputs, scratch, kept, &["generate-lockfile"], process)?;
            let Some(lock) = inputs.record_lock(&config.root, staging) else {
                return Ok(CachedBuild::Unavailable);
            };
            if let Some(lease) = validate_entry(config, &inputs.key(&lock))? {
                return Ok(CachedBuild::Ready(lease));
            }
            lock
        }
    };
    std::fs::write(staging.join("Cargo.lock"), &lock).context(CacheStorageFailure)?;
    let key = &inputs.key(&lock);
    let mut reservation = store
        .reserve(key, runner_cache_store::ENTRY_ALLOWANCE)
        .context(CacheStorageFailure)?;

    eprintln!("compiling parse runner...");
    let assembly = (|| -> anyhow::Result<()> {
        let output = run_cargo(
            inputs,
            scratch,
            kept,
            &[
                "build",
                "--locked",
                "--message-format=json-render-diagnostics",
            ],
            process,
        )?;
        let built = cargo_executable(&output.stdout, inputs.package())
            .ok_or(RunnerUnusable("Cargo did not report one runner executable"))?;
        // The compiler read private copies, so an edit to the user's files
        // cannot matter. A build script that wrote to them, or configuration
        // that changed meanwhile, is refused here.
        if !inputs.still_hold(&lock, &config.root, staging, process)? {
            return Err(RunnerUnusable("runner inputs changed during compilation").into());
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
        reservation.copy(Artifact::Lockfile, &staging.join("Cargo.lock"))
            .context(CacheStorageFailure)?;
        reservation.write(Artifact::BuildLog, &tail_bytes(&output.stderr, BUILD_LOG_TAIL))
            .context(CacheStorageFailure)?;
        Ok(())
    })().context(CacheExecutionAttempted);
    if let Err(error) = assembly {
        // The compiler never received the artifact directory. Aborting only
        // these exact internally claimed IO files does not infer child cleanup.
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

/// Run one Cargo command for a cached build. Its output is not a reported runner
/// success, so the descendant receipt is dropped by name, not reused.
fn run_cargo(
    inputs: &BuildInputs,
    scratch: &Scratch,
    kept: Option<&RunnerBuildDir>,
    args: &[&str],
    process: &ProcessRunner,
) -> anyhow::Result<std::process::Output> {
    // Neither failure leaves a process, so the ordinary build can still run.
    const MARKER: RunnerUnusable = RunnerUnusable("cannot record the state of a cached build");
    let own_target = scratch.path().join("target");
    let target = kept.map_or(own_target.as_path(), RunnerBuildDir::target);
    if let Some(kept) = kept {
        kept.mark_in_use().context(MARKER)?;
    }
    scratch.in_use.set(true);
    let captured = process
        .capture(&inputs.cargo(scratch.path(), target, args))
        .context("cached runner Cargo command")?;
    if captured.left_no_process() {
        scratch.in_use.set(false);
        if let Some(kept) = kept {
            kept.mark_idle().context(MARKER)?;
        }
    }
    let output = captured.into_output_without_custody_claim();
    if !output.status.success() {
        return Err(anyhow::Error::new(CargoFailed {
            status: output.status,
            stderr: output.stderr,
        }));
    }
    Ok(output)
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub(crate) fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        out.push(char::from_digit(u32::from(*byte) >> 4, 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(*byte) & 0xF, 16).unwrap_or('0'));
    }
    out
}

/// The private copy has no place for a file outside the grammar's directory.
fn placed(file: &Path, base: &Path) -> Result<String, CacheSkip> {
    snapshot_path(file, base).ok_or_else(|| {
        CacheSkip(format!(
            "{} is outside the grammar's directory",
            file.display()
        ))
    })
}

fn tail_bytes(bytes: &[u8], limit: usize) -> Vec<u8> {
    if bytes.len() <= limit {
        return bytes.to_vec();
    }
    bytes[bytes.len() - limit..].to_vec()
}

/// Cargo reports the actual selected executable path, including target triples
/// and target-dir configuration. Never guess the layout or a shared filename.
fn cargo_executable(stdout: &[u8], package: &str) -> Option<PathBuf> {
    let mut executable = None;
    for line in stdout.split(|byte| *byte == b'\n') {
        let Ok(message) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact"
            || message["target"]["name"] != package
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
            package: "t",
            cargo_toml: "[package]\nname = \"t\"\n".to_string(),
            build_rs: "fn main() {}".to_string(),
            main_rs: format!("// {module}"),
        }
    }

    // Independent identity input: these tests exercise path/content hashing,
    // while the required native controller acquires real rustc/build output.
    fn candidate_key(spec: &super::RunnerSpec<'_>) -> Option<String> {
        let sources = super::grammar_snapshot(spec.grammar).ok()?;
        Some(crate::runner_build_inputs::BuildInputs::fixture(spec, sources).key(b"lock"))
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
        std::fs::write(temp.path().join("data.txt"), "text").unwrap();
        std::fs::write(temp.path().join("data.bin"), b"binary").unwrap();
        for source in [
            r#"const X: &str = concat!(include_str!("data.txt"));"#,
            r#"fn data() -> &'static [u8] { dbg!(include_bytes!("data.bin")) }"#,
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
    fn aliased_include_cannot_hide_an_input_from_the_candidate() {
        let temp = tempfile::tempdir().unwrap();
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            r#"use std::include_bytes as data; const X: &[u8] = data!("data.bin");"#,
        );
        std::fs::write(temp.path().join("data.bin"), b"actual input").unwrap();
        assert!(candidate_key(&test_spec(&grammar, "grammar")).is_none());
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
    fn test_block_scoped_module_refuses_candidate_instead_of_omitting_its_file() {
        let temp = tempfile::tempdir().expect("tempdir");
        write_grammar(temp.path(), "hidden.rs", "pub const V: u8 = 1;");
        for source in [
            r#"fn value() -> u8 { #[path = "hidden.rs"] mod hidden; hidden::V }"#,
            r#"const V: u8 = { #[path = "hidden.rs"] mod hidden; hidden::V };"#,
            r#"mod outer { fn value() -> u8 { #[path = "../hidden.rs"] mod hidden; hidden::V } }"#,
            "fn value() -> u8 { mod inline { pub const V: u8 = 1; } inline::V }",
        ] {
            let grammar = write_grammar(temp.path(), "grammar.rs", source);
            assert!(
                candidate_key(&test_spec(&grammar, "grammar")).is_none(),
                "block-scoped module must refuse: {source}"
            );
        }
    }

    #[test]
    fn test_include_in_opaque_attribute_or_unparsed_tokens_refuses_candidate() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("data.txt"), "text").expect("data");
        write_grammar(temp.path(), "frag.rs", "1");
        for source in [
            r#"#[cfg_attr(all(), doc = include_str!("data.txt"))] const X: u8 = 1;"#,
            r#"#[cfg_attr(all(), cfg_attr(all(), doc = r#include_str!("data.txt")))] const X: u8 = 1;"#,
            r#"#[cfg_attr(all(), doc = ::core::include_bytes!("data.txt"))] const X: u8 = 1;"#,
            r#"#[cfg_attr(all(), doc = std::include!("frag.rs"))] const X: u8 = 1;"#,
            r#"macro hidden() { include_str!("data.txt") }"#,
        ] {
            let grammar = write_grammar(temp.path(), "grammar.rs", source);
            assert!(
                candidate_key(&test_spec(&grammar, "grammar")).is_none(),
                "hidden include must refuse: {source}"
            );
        }
        // Attribute values syn does parse keep the existing literal contract.
        let grammar = write_grammar(
            temp.path(),
            "grammar.rs",
            r#"#[doc = include_str!("data.txt")] const X: u8 = 1; #[derive(Clone)] struct S;"#,
        );
        let before = candidate_key(&test_spec(&grammar, "grammar")).expect("parsed attribute");
        std::fs::write(temp.path().join("data.txt"), "edited").expect("edit data");
        assert_ne!(
            before,
            candidate_key(&test_spec(&grammar, "grammar")).expect("parsed attribute")
        );
    }

    /// rustc, not this scanner, decides which file each declaration selects.
    /// Every construct whose actual input the scanner cannot place is refused;
    /// the ordinary and mod.rs controls follow the compiler-selected bytes.
    #[test]
    fn test_rustc_selected_inputs_are_tracked_or_refused_never_decoyed() {
        fn compiled_output(dir: &Path, root: &str) -> String {
            let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
            let exe = dir.join(format!("out-{}", root.trim_end_matches(".rs")));
            let build = std::process::Command::new(rustc)
                .current_dir(dir)
                .args(["--edition", "2024", "--crate-name", "fixture"])
                .args(["-A", "warnings", root, "-o"])
                .arg(&exe)
                .output()
                .expect("rustc runs");
            assert!(
                build.status.success(),
                "rustc {root}: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let run = std::process::Command::new(&exe)
                .output()
                .expect("fixture runs");
            assert!(run.status.success());
            String::from_utf8(run.stdout).expect("utf8 output")
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path();
        let file = |relative: &str, content: &str| {
            let path = dir.join(relative);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("fixture dir");
            std::fs::write(path, content).expect("fixture file");
        };
        // Nested non-mod.rs file: a top-level #[path] is relative to foo.rs's
        // directory, an inline module's #[path] to the module directory.
        file(
            "foo.rs",
            r#"#[path = "picked.rs"] mod top; pub use top::V as TOP;
               pub mod inline { #[path = "picked.rs"] mod inner; pub use inner::V as INNER; }"#,
        );
        file("picked.rs", r#"pub const V: &str = "beside-file";"#);
        file(
            "foo/picked.rs",
            r#"pub const V: &str = "module-dir-decoy";"#,
        );
        file(
            "foo/inline/picked.rs",
            r#"pub const V: &str = "inline-dir";"#,
        );
        file("hidden.rs", r#"pub const V: &str = "block";"#);
        file("frag.rs", r#"include_str!("nested.txt")"#);
        file("nested.txt", "nested");
        file("data.txt", "data");
        file("plain.rs", "pub mod leaf; pub use leaf::V;");
        file("plain/leaf.rs", r#"pub const V: &str = "plain-child";"#);
        file("leaf.rs", r#"pub const V: &str = "sibling-decoy";"#);
        file("dir/mod.rs", "pub mod leaf; pub use leaf::V;");
        file("dir/leaf.rs", r#"pub const V: &str = "modrs-child";"#);

        let refused = [
            (
                "explicit.rs",
                r#"mod foo; fn main() { print!("{} {}", foo::TOP, foo::inline::INNER); }"#,
                "beside-file inline-dir",
            ),
            (
                "block.rs",
                r#"use std::io::Write; fn main() { #[path = "hidden.rs"] mod hidden;
                   std::io::stdout().write_all(hidden::V.as_bytes()).unwrap(); }"#,
                "block",
            ),
            (
                "qualified.rs",
                r#"fn main() { print!("{}", std::include!("frag.rs")); }"#,
                "nested",
            ),
            (
                "tokens.rs",
                r#"fn main() { print!("{}", concat!(include_str!("data.txt"), "!")); }"#,
                "data!",
            ),
            (
                "attribute.rs",
                r#"use std::io::Write; #[cfg_attr(all(), doc = include_str!("data.txt"))]
                   fn main() { std::io::stdout().write_all(b"ok").unwrap(); }"#,
                "ok",
            ),
        ];
        for (root, source, expected) in refused {
            file(root, source);
            assert_eq!(compiled_output(dir, root), expected, "{root}");
            assert!(
                candidate_key(&test_spec(&dir.join(root), "fixture")).is_none(),
                "{root} must refuse a candidate identity"
            );
        }

        // Any macro call is opaque to the scanner, so the accepted control has
        // none; a printing twin with the same inputs retains the compiled facts.
        let inputs = r#"mod plain; mod dir; const D: &str = include_str!("data.txt");"#;
        file("control.rs", &format!("{inputs} fn main() {{}}"));
        file(
            "control_print.rs",
            &format!(r#"{inputs} fn main() {{ print!("{{}} {{}} {{D}}", plain::V, dir::V); }}"#),
        );
        assert_eq!(
            compiled_output(dir, "control_print.rs"),
            "plain-child modrs-child data"
        );
        let control = || candidate_key(&test_spec(&dir.join("control.rs"), "fixture"));
        let original = control().expect("ordinary modules and raw include are tracked");
        for (actual, edited) in [
            ("plain/leaf.rs", r#"pub const V: &str = "plain-edited";"#),
            ("dir/leaf.rs", r#"pub const V: &str = "modrs-edited";"#),
            ("data.txt", "data-edited"),
        ] {
            let before = control().expect("control key");
            file(actual, edited);
            assert_ne!(before, control().expect("control key"), "{actual}");
        }
        let tracked = control().expect("control key");
        assert_ne!(original, tracked);
        for decoy in ["leaf.rs", "foo/picked.rs", "hidden.rs"] {
            file(decoy, r#"pub const V: &str = "decoy-edited";"#);
            assert_eq!(tracked, control().expect("control key"), "{decoy}");
        }
        assert_eq!(
            compiled_output(dir, "control_print.rs"),
            "plain-edited modrs-edited data-edited"
        );
        assert!(super::build_key(&test_spec(&dir.join("control.rs"), "fixture")).is_none());
    }

    #[test]
    fn test_toolchain_fingerprint_distinguishes_commit_and_llvm() {
        let stable = "rustc 1.95.0 (abc 2026-04-01)\nbinary: rustc\ncommit-hash: aaaa\n\
                      commit-date: 2026-04-01\nhost: x86_64-unknown-linux-gnu\n\
                      release: 1.95.0\nLLVM version: 21.1.0\n";
        let fingerprint = |text: &str| super::toolchain_fingerprint(text.as_bytes());
        let base = fingerprint(stable).expect("complete output");
        assert_eq!(
            fingerprint(&stable.replace('\n', "\r\n")),
            Some(base.clone())
        );
        for (from, to) in [
            ("commit-hash: aaaa", "commit-hash: bbbb"),
            ("LLVM version: 21.1.0", "LLVM version: 21.1.1"),
            ("release: 1.95.0", "release: 1.95.1"),
            (
                "host: x86_64-unknown-linux-gnu",
                "host: aarch64-unknown-linux-gnu",
            ),
        ] {
            let changed = fingerprint(&stable.replace(from, to)).expect("complete output");
            assert_ne!(base, changed, "{from}");
        }
        for incomplete in [
            "",
            "release: 1.95.0\n",
            "host: x86_64-unknown-linux-gnu\n",
            "rustc 1.95.0\n",
        ] {
            assert_eq!(fingerprint(incomplete), None, "{incomplete:?}");
        }
        assert_eq!(
            super::toolchain_fingerprint(b"release: 1\nhost: \xff\n"),
            None
        );
    }

    #[test]
    fn test_c_scanner_beside_the_grammar_refuses_a_snapshot_that_would_omit_it() {
        for place in ["scanner.c", "scanner.cpp", "scanner/scanner.cc"] {
            let temp = tempfile::tempdir().expect("tempdir");
            let grammar = write_grammar(temp.path(), "grammar.rs", SINGLE);
            std::fs::create_dir(temp.path().join("scanner")).unwrap();
            write_grammar(temp.path(), "scanner.rs", "");
            assert!(candidate_key(&test_spec(&grammar, "grammar")).is_some());
            write_grammar(temp.path(), place, "#include \"unseen.h\"\n");
            assert!(
                candidate_key(&test_spec(&grammar, "grammar")).is_none(),
                "{place}"
            );
        }
    }

    #[test]
    fn test_snapshot_holds_relative_paths_and_refuses_files_outside_the_grammar_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("src");
        std::fs::create_dir_all(dir.join("outer")).unwrap();
        write_grammar(temp.path(), "outside.txt", "outside");
        write_grammar(&dir, "outer/inner.rs", "pub const V: u8 = 1;");
        write_grammar(&dir, "outer/data.txt", "data");
        write_grammar(
            &dir,
            "outer.rs",
            "mod inner; const D: &str = include_str!(\"outer/data.txt\");",
        );
        let grammar = write_grammar(&dir, "grammar.rs", "mod outer;");
        let names: Vec<_> = super::grammar_snapshot(&grammar)
            .expect("snapshot")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            ["grammar.rs", "outer.rs", "outer/data.txt", "outer/inner.rs"]
        );
        write_grammar(
            &dir,
            "grammar.rs",
            "mod outer; const D: &str = include_str!(\"../outside.txt\");",
        );
        assert!(super::grammar_snapshot(&grammar).is_err());
        // A copied source with this path would still read the original file.
        let absolute = dir.join("outer/data.txt");
        write_grammar(
            &dir,
            "grammar.rs",
            &format!("const D: &str = include_str!({absolute:?});"),
        );
        assert!(super::grammar_snapshot(&grammar).is_err());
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
        let package = "adze-cli-parse-runner-abc";
        let message = serde_json::json!({"reason": "compiler-artifact", "target": {"name": package, "kind": ["bin"]}, "executable": "/configured/target/host-triple/debug/adze-cli-parse-runner-abc"});
        let stdout = serde_json::to_vec(&message).expect("json");
        assert_eq!(
            super::cargo_executable(&stdout, package),
            Some(PathBuf::from(
                "/configured/target/host-triple/debug/adze-cli-parse-runner-abc"
            ))
        );
        assert!(super::cargo_executable(&stdout, "adze-cli-parse-runner-def").is_none());
        assert!(super::cargo_executable(b"not an artifact", package).is_none());
        let duplicate = [stdout.as_slice(), b"\n", stdout.as_slice()].concat();
        assert!(
            super::cargo_executable(&duplicate, package).is_none(),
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
    fn raw_include_refuses_shadowing_and_dynamic_arguments_with_existing_data() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("data.txt"), "probe").unwrap();
        for source in [
            r#"const _PROBE: &str = include_str!(concat!("data", ".txt"));"#,
            r#"use std::stringify as include_str; const V: &str = include_str!("data.txt");"#,
            r#"use macros::{read as include_bytes}; const V: &[u8] = include_bytes!("data.txt");"#,
            r#"use macros::*; const V: &[u8] = include_bytes!("data.txt");"#,
            r#"#[macro_use] extern crate macros; const V: &str = include_str!("data.txt");"#,
        ] {
            let grammar = write_grammar(root.path(), "grammar.rs", source);
            assert!(
                candidate_key(&test_spec(&grammar, "grammar")).is_none(),
                "{source}"
            );
        }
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
    fn rejected_owned_manifest_is_retired_only_for_rebuild() {
        let root = tempfile::tempdir().unwrap();
        let key = "a".repeat(64);
        let (config, original) = publish_fixture(root.path(), &key, b"bad", b"not json");
        assert!(super::validate_entry(&config, &key).unwrap().is_none());
        assert_eq!(
            std::fs::read(original.join("manifest.json")).unwrap(),
            b"not json"
        );

        assert!(
            super::inspect_entry(&config, &key, super::InvalidManifest::Retire)
                .unwrap()
                .is_none()
        );
        assert!(!original.exists());
        let encoded = manifest(&key, b"fresh");
        let (_, replacement) = publish_fixture(root.path(), &key, b"fresh", &encoded);
        assert_ne!(replacement, original);
        assert_eq!(
            std::fs::read(replacement.join(super::Artifact::Executable.name())).unwrap(),
            b"fresh"
        );
        let lease = super::inspect_entry(&config, &key, super::InvalidManifest::Retire)
            .unwrap()
            .unwrap();
        assert_eq!(lease.manifest().unwrap(), encoded);
        lease.cancel().unwrap();
        assert!(validates(&config, &key));
    }

    #[test]
    fn corrupt_owned_bytes_are_retired_only_for_rebuild() {
        let root = tempfile::tempdir().unwrap();
        let key = "b".repeat(64);
        let encoded = manifest(&key, b"fresh");
        let (config, original) = publish_fixture(root.path(), &key, b"fresh", &encoded);
        // Corrupt the published executable in place: same file, wrong bytes.
        std::fs::write(original.join(super::Artifact::Executable.name()), b"xxxxx").unwrap();
        // Lookup never retires: the corrupt entry and its bytes stay put.
        assert!(super::validate_entry(&config, &key).is_err());
        assert_eq!(
            std::fs::read(original.join(super::Artifact::Executable.name())).unwrap(),
            b"xxxxx"
        );
        // The pre-build path may retire the corrupt entry so the same key
        // can be published again instead of staying Busy forever (#1269).
        assert!(
            super::inspect_entry(&config, &key, super::InvalidManifest::Retire)
                .unwrap()
                .is_none()
        );
        assert!(!original.exists());
        let (_, replacement) = publish_fixture(root.path(), &key, b"fresh", &encoded);
        assert_ne!(replacement, original);
        assert!(validates(&config, &key));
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
