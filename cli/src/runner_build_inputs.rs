//! Pinned inputs for the dormant compiled-runner cache (issue #1067).
//!
//! A stored runner may only be reused if its key names everything the build
//! read, and nothing named could change while the build ran. This module holds
//! those inputs and runs the build from them:
//!
//! - the grammar files are compiled from a private copy of the hashed bytes;
//! - dependency versions come from a recorded lockfile, used with `--locked`;
//! - Cargo starts from an empty environment plus a fixed list of variables;
//! - Cargo configuration files are read into the key.
//!
//! Anything that cannot be pinned refuses the cache, and the caller builds the
//! ordinary temporary runner. Like Cargo, this trusts the registry sources that
//! Cargo extracted and the installed toolchain and linker not to be edited in
//! place. Nothing here admits a stored runner: see `runner_cache::build_key`.

use crate::runner_cache::{self, CacheSkip, RUNNER_PROTOCOL_VERSION, RunnerSpec};
use crate::runner_cache_io::read_regular;
use crate::runner_invocation::{ProcessRunner, RunnerInvocation};
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

/// Directory of the private grammar copy inside the generated project.
pub(crate) const GRAMMAR_DIR: &str = "grammar";

const MAX_CONFIG_BYTES: u64 = 1 << 20;
const MAX_LOCK_BYTES: u64 = 4 << 20;
/// Resolutions are a few kilobytes each. At the limit the cache is refused;
/// nothing is deleted by age.
const MAX_LOCK_RECORDS: usize = 64;

type Environment = Vec<(OsString, OsString)>;

/// Every input of one runner build except its lockfile.
pub(crate) struct BuildInputs {
    module: String,
    package: String,
    /// Generated project files, by path inside the project.
    project: [(&'static str, String); 3],
    /// Grammar files, by path below [`GRAMMAR_DIR`].
    sources: Vec<(String, Vec<u8>)>,
    context: BuildContext,
}

/// What Cargo and rustc take from the machine rather than from the project.
#[derive(PartialEq, Eq)]
struct BuildContext {
    toolchain: String,
    environment: Environment,
    config: BTreeMap<PathBuf, Vec<u8>>,
}

impl BuildInputs {
    /// Read and pin the inputs, or return `None` when one cannot be pinned.
    /// Builds run below `root`, so configuration is discovered from there.
    pub(crate) fn acquire(
        spec: &RunnerSpec<'_>,
        root: &Path,
        environment: impl IntoIterator<Item = (OsString, OsString)>,
        process: &ProcessRunner,
    ) -> anyhow::Result<Option<Self>> {
        // Finish every check that needs no process first.
        let pinned = runner_cache::grammar_snapshot(spec.grammar).and_then(|sources| {
            refuse_unpinned_dependencies(&spec.cargo_toml)?;
            let mut environment = isolated_environment(environment)?;
            let config = cargo_config(root, &environment)?;
            prefer_supported_releases(&mut environment, &config);
            Ok((sources, environment, config))
        });
        let (sources, environment, config) = match pinned {
            Ok(pinned) => pinned,
            Err(skip) => {
                log::debug!("runner cache skipped: {}", skip.0);
                return Ok(None);
            }
        };
        let Some(toolchain) = runner_cache::rustc_fingerprint(process, root, &environment)? else {
            log::debug!("runner cache skipped: rustc fingerprint unavailable");
            return Ok(None);
        };
        Ok(Some(Self::new(
            spec,
            sources,
            BuildContext {
                toolchain,
                environment,
                config,
            },
        )))
    }

    fn new(spec: &RunnerSpec<'_>, sources: Vec<(String, Vec<u8>)>, context: BuildContext) -> Self {
        Self {
            module: spec.module.to_owned(),
            package: spec.package.to_owned(),
            project: [
                ("Cargo.toml", spec.cargo_toml.clone()),
                ("build.rs", spec.build_rs.clone()),
                ("src/main.rs", spec.main_rs.clone()),
            ],
            sources,
            context,
        }
    }

    pub(crate) fn package(&self) -> &str {
        &self.package
    }

    /// Identity of the executable that these inputs and this lockfile build.
    pub(crate) fn key(&self, lock: &[u8]) -> String {
        let mut identity = Identity::new(b"adze-runner-build-v1");
        identity.field("protocol", &RUNNER_PROTOCOL_VERSION.to_le_bytes());
        identity.field("cli", env!("CARGO_PKG_VERSION").as_bytes());
        identity.field("module", self.module.as_bytes());
        identity.field("package", self.package.as_bytes());
        for (path, text) in &self.project {
            identity.field(path, text.as_bytes());
        }
        for (path, bytes) in &self.sources {
            identity.field("source path", path.as_bytes());
            identity.field("source", bytes);
        }
        self.identify_context(&mut identity);
        identity.field("lock", lock);
        identity.finish()
    }

    /// Identity of the machine settings that dependencies are compiled in.
    pub(crate) fn context_key(&self) -> String {
        let mut identity = Identity::new(b"adze-runner-context-v1");
        self.identify_context(&mut identity);
        identity.finish()
    }

    /// Identity of the dependency question, so that grammars and their edits
    /// share one recorded answer.
    fn resolution_key(&self) -> String {
        let mut identity = Identity::new(b"adze-runner-resolution-v1");
        identity.field("cli", env!("CARGO_PKG_VERSION").as_bytes());
        let [(_, manifest), ..] = &self.project;
        identity.field("Cargo.toml", manifest.as_bytes());
        // Cargo can prefer releases that support the installed compiler.
        identity.field("toolchain", self.context.toolchain.as_bytes());
        for (name, value) in &self.context.environment {
            if name == RUST_VERSION_POLICY {
                identity.field("policy", value.as_encoded_bytes());
            }
        }
        self.identify_config(&mut identity);
        identity.finish()
    }

    fn identify_context(&self, identity: &mut Identity) {
        identity.field("toolchain", self.context.toolchain.as_bytes());
        for (name, value) in &self.context.environment {
            identity.field("variable", name.as_encoded_bytes());
            identity.field("value", value.as_encoded_bytes());
        }
        self.identify_config(identity);
    }

    fn identify_config(&self, identity: &mut Identity) {
        for (path, bytes) in &self.context.config {
            identity.field("config path", path.as_os_str().as_encoded_bytes());
            identity.field("config", bytes);
        }
    }

    /// Write the generated project and the private grammar copy.
    pub(crate) fn write_project(&self, project: &Path) -> std::io::Result<()> {
        for (path, bytes) in self.files() {
            let path = project.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, bytes)?;
        }
        std::fs::create_dir_all(project.join("tmp"))
    }

    fn files(&self) -> impl Iterator<Item = (PathBuf, &[u8])> {
        let project = self
            .project
            .iter()
            .map(|(path, text)| (PathBuf::from(path), text.as_bytes()));
        let sources = self
            .sources
            .iter()
            .map(|(path, bytes)| (Path::new(GRAMMAR_DIR).join(path), bytes.as_slice()));
        project.chain(sources)
    }

    /// Run Cargo inside the project with only the pinned environment.
    pub(crate) fn cargo(&self, project: &Path, target: &Path, args: &[&str]) -> RunnerInvocation {
        let mut environment = self.context.environment.clone();
        // These only say where files go, so they are not part of the key.
        for name in ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"] {
            environment.push((name.into(), target.into()));
        }
        for name in ["TMPDIR", "TMP", "TEMP"] {
            environment.push((name.into(), project.join("tmp").into()));
        }
        RunnerInvocation {
            program: "cargo".into(),
            args: args.iter().map(Into::into).collect(),
            environment,
            isolated_in: Some(project.to_owned()),
        }
    }

    /// The lockfile recorded for these dependencies, if an intact one exists.
    pub(crate) fn recorded_lock(&self, root: &Path) -> Option<Vec<u8>> {
        let record = lock_records(root).join(self.resolution_key());
        let bytes = read_regular(&record, MAX_LOCK_BYTES).ok()?;
        let (digest, lock) = bytes.split_at_checked(64)?;
        (digest == digest_line(lock).as_bytes() && self.pins_every_package(lock))
            .then(|| lock.to_vec())
    }

    /// Record the lockfile Cargo just resolved in `project` and return it, or
    /// `None` when it does not pin every package or cannot be recorded.
    pub(crate) fn record_lock(&self, root: &Path, project: &Path) -> Option<Vec<u8>> {
        let lock = read_regular(&project.join("Cargo.lock"), MAX_LOCK_BYTES).ok()?;
        if !self.pins_every_package(&lock) {
            log::debug!("runner cache skipped: a dependency has no registry checksum");
            return None;
        }
        let recorded = (|| -> std::io::Result<()> {
            use std::io::Write as _;
            let records = lock_records(root);
            match std::fs::create_dir(&records) {
                Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                    return Err(error);
                }
                _ => {}
            }
            if !std::fs::symlink_metadata(&records)?.is_dir() {
                return Err(std::io::Error::other("lock records are not a directory"));
            }
            if std::fs::read_dir(&records)?.count() >= MAX_LOCK_RECORDS {
                return Err(std::io::Error::other("too many recorded resolutions"));
            }
            let mut file = tempfile::NamedTempFile::new_in(&records)?;
            file.write_all(digest_line(&lock).as_bytes())?;
            file.write_all(&lock)?;
            file.as_file().sync_all()?;
            file.persist(records.join(self.resolution_key()))
                .map_err(|error| error.error)?;
            Ok(())
        })();
        if let Err(error) = recorded {
            log::debug!("runner cache skipped: cannot record the lockfile: {error}");
            return None;
        }
        // Another run may have recorded its own resolution since. Use whichever
        // record later lookups will find.
        self.recorded_lock(root)
    }

    /// Registry checksums identify dependency sources. Path and git packages
    /// have none; only the generated runner itself may be without one.
    fn pins_every_package(&self, lock: &[u8]) -> bool {
        let Some(lock) = std::str::from_utf8(lock)
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
        else {
            return false;
        };
        let Some(packages) = lock.get("package").and_then(toml::Value::as_array) else {
            return false;
        };
        let text = |package: &toml::Value, key: &str| {
            package
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        };
        let (runner, dependencies): (Vec<_>, Vec<_>) = packages
            .iter()
            .partition(|package| package.get("source").is_none());
        matches!(runner.as_slice(), [runner] if text(runner, "name").as_ref() == Some(&self.package))
            && dependencies.iter().all(|package| {
                text(package, "source").is_some_and(|source| {
                    source.starts_with("registry+") || source.starts_with("sparse+")
                }) && text(package, "checksum").is_some_and(|checksum| {
                    checksum.len() == 64 && checksum.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            })
    }

    /// Whether the project still holds the pinned bytes after the build, and
    /// the machine still answers as it did before it.
    pub(crate) fn still_hold(
        &self,
        lock: &[u8],
        root: &Path,
        project: &Path,
        process: &ProcessRunner,
    ) -> anyhow::Result<bool> {
        let holds = |path: &Path, bytes: &[u8]| {
            read_regular(path, bytes.len() as u64).is_ok_and(|found| found == bytes)
        };
        let files_hold = self
            .files()
            .all(|(path, bytes)| holds(&project.join(path), bytes))
            && holds(&project.join("Cargo.lock"), lock);
        let config_holds = cargo_config(root, &self.context.environment)
            .is_ok_and(|config| config == self.context.config);
        if !files_hold || !config_holds {
            return Ok(false);
        }
        // Ask the compiler again instead of using the remembered answer.
        let toolchain = runner_cache::probe_rustc(process, root, &self.context.environment)
            .context("rustc fingerprint after the build")?;
        Ok(toolchain.as_ref() == Some(&self.context.toolchain))
    }
}

fn lock_records(root: &Path) -> PathBuf {
    root.join("runner-locks-v1")
}

fn digest_line(bytes: &[u8]) -> String {
    runner_cache::hex_digest(runner_cache::hash_bytes(bytes))
}

/// Length-prefixed fields, so that no value can be read as its neighbour.
struct Identity(Sha256);

impl Identity {
    fn new(domain: &[u8]) -> Self {
        let mut identity = Self(Sha256::new());
        identity.bytes(domain);
        identity
    }

    fn field(&mut self, label: &str, value: &[u8]) {
        self.bytes(label.as_bytes());
        self.bytes(value);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }

    fn finish(self) -> String {
        runner_cache::hex_digest(self.0.finalize())
    }
}

/// A path or git dependency can change without its version changing. A CLI
/// built from a checkout uses path dependencies and therefore never caches.
fn refuse_unpinned_dependencies(manifest: &str) -> Result<(), CacheSkip> {
    fn names_mutable_source(value: &toml::Value) -> bool {
        match value {
            toml::Value::Table(table) => {
                ["path", "git", "workspace"]
                    .iter()
                    .any(|key| table.contains_key(*key))
                    || table.values().any(names_mutable_source)
            }
            _ => false,
        }
    }
    let manifest: toml::Table = manifest
        .parse()
        .map_err(|error| CacheSkip(format!("generated manifest: {error}")))?;
    for (section, value) in &manifest {
        let refused = match section.as_str() {
            "package" | "lib" | "features" | "workspace" => false,
            "dependencies" | "build-dependencies" | "target" => names_mutable_source(value),
            _ => true,
        };
        if refused {
            return Err(CacheSkip(format!(
                "generated manifest section [{section}] has no pinned identity"
            )));
        }
    }
    Ok(())
}

const RUST_VERSION_POLICY: &str = "CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS";

/// Variables passed to the build. Everything else is withheld, because a build
/// script could read it without telling Cargo.
fn passes_through(name: &str) -> bool {
    const EXACT: &[&str] = &[
        // Finding the toolchain, the registry and the linker.
        "PATH",
        "HOME",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "RUSTUP_TOOLCHAIN",
        "LD_LIBRARY_PATH",
        "LIBRARY_PATH",
        "SDKROOT",
        "DEVELOPER_DIR",
        "MACOSX_DEPLOYMENT_TARGET",
        // Settings that change what is compiled.
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTC_BOOTSTRAP",
        "CARGO_INCREMENTAL",
        RUST_VERSION_POLICY,
        // Reaching the registry.
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "CARGO_REGISTRIES_CRATES_IO_PROTOCOL",
    ];
    const WINDOWS: &[&str] = &[
        "SYSTEMROOT",
        "SYSTEMDRIVE",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "PROGRAMW6432",
        "COMMONPROGRAMFILES",
        "COMMONPROGRAMFILES(X86)",
        "COMMONPROGRAMW6432",
        "PROCESSOR_ARCHITECTURE",
        // A developer command prompt selects the linker and libraries with these.
        "LIB",
        "LIBPATH",
        "INCLUDE",
        "VCINSTALLDIR",
        "VSINSTALLDIR",
        "VCTOOLSINSTALLDIR",
        "VISUALSTUDIOVERSION",
        "VSCMD_ARG_TGT_ARCH",
        "WINDOWSSDKDIR",
        "WINDOWSSDKVERSION",
        "UNIVERSALCRTSDKDIR",
        "UCRTVERSION",
    ];
    const PREFIXES: &[&str] = &[
        "CARGO_BUILD_",
        "CARGO_PROFILE_",
        "CARGO_TARGET_",
        "CARGO_HTTP_",
        "CARGO_NET_",
    ];
    /// The build uses its own directories.
    const REPLACED: &[&str] = &[
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_BUILD_DIR",
    ];
    !REPLACED.contains(&name)
        && (EXACT.contains(&name)
            || (cfg!(windows) && WINDOWS.contains(&name))
            || PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
}

/// Variables that put a program between Cargo and the fingerprinted compiler,
/// or choose a target whose runner is not started directly.
fn selects_unpinned_program(name: &str) -> bool {
    [
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_RUSTC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_TARGET",
    ]
    .contains(&name)
        || (name.starts_with("CARGO_TARGET_") && name.ends_with("_RUNNER"))
}

/// Keep the listed variables in a fixed order and add the build's own settings.
fn isolated_environment(
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<Environment, CacheSkip> {
    let mut kept = BTreeMap::new();
    for (name, value) in environment {
        let Some(normal) = normal_name(&name) else {
            continue;
        };
        // Cargo treats an empty wrapper as none.
        if selects_unpinned_program(&normal) && !value.is_empty() {
            return Err(CacheSkip(format!("{normal} selects an unpinned program")));
        }
        if passes_through(&normal) && !selects_unpinned_program(&normal) {
            kept.insert(normal, (name, value));
        }
    }
    for (name, value) in [
        ("ADZE_USE_PURE_RUST", "1"),
        // These Cargo diagnostics are parsed, never streamed to a terminal.
        ("CARGO_TERM_COLOR", "never"),
    ] {
        kept.insert(name.to_owned(), (name.into(), value.into()));
    }
    for (name, value) in [("CARGO_INCREMENTAL", "0"), ("CARGO_PROFILE_DEV_DEBUG", "0")] {
        kept.entry(name.to_owned())
            .or_insert_with(|| (name.into(), value.into()));
    }
    Ok(kept.into_values().collect())
}

/// Windows environment names are case-insensitive.
fn normal_name(name: &OsStr) -> Option<String> {
    let name = name.to_str()?;
    Some(if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.to_owned()
    })
}

fn variable<'a>(environment: &'a Environment, wanted: &str) -> Option<&'a OsStr> {
    environment
        .iter()
        .find(|(name, _)| normal_name(name).is_some_and(|name| name == wanted))
        .map(|(_, value)| value.as_os_str())
}

/// Read every configuration file Cargo finds for a build below `root`: `root`,
/// its ancestors and Cargo's home. A setting that brings in further unread
/// files, or another compiler, refuses the cache.
fn cargo_config(
    root: &Path,
    environment: &Environment,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, CacheSkip> {
    let home = match variable(environment, "CARGO_HOME") {
        Some(home) => PathBuf::from(home),
        None => variable(
            environment,
            if cfg!(windows) { "USERPROFILE" } else { "HOME" },
        )
        .map(|home| Path::new(home).join(".cargo"))
        .ok_or_else(|| CacheSkip("no Cargo home directory".into()))?,
    };
    if !home.is_absolute() || !root.is_absolute() {
        return Err(CacheSkip("Cargo directories are not absolute".into()));
    }
    let mut found = BTreeMap::new();
    for directory in root
        .ancestors()
        .map(|ancestor| ancestor.join(".cargo"))
        .chain([home])
    {
        for name in ["config", "config.toml"] {
            let path = directory.join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(CacheSkip(format!("{}: {error}", path.display()))),
            }
            let bytes = read_regular(&path, MAX_CONFIG_BYTES)
                .map_err(|error| CacheSkip(format!("{}: {error}", path.display())))?;
            refuse_unpinned_config(&bytes)
                .map_err(|reason| CacheSkip(format!("{}: {reason}", path.display())))?;
            found.insert(path, bytes);
        }
    }
    Ok(found)
}

fn parse_config(bytes: &[u8]) -> Option<toml::Table> {
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn refuse_unpinned_config(bytes: &[u8]) -> Result<(), &'static str> {
    let config = parse_config(bytes).ok_or("not a TOML file")?;
    let sets = |table: &str, key: &str| {
        config
            .get(table)
            .is_some_and(|table| table.get(key).is_some())
    };
    if config.contains_key("include") {
        return Err("`include` names further configuration files");
    }
    if config.contains_key("env") {
        return Err("`env` can change the compiler or what a build reads");
    }
    if config.contains_key("paths") || config.contains_key("patch") {
        return Err("a dependency is replaced by local or unpinned sources");
    }
    // Another registry still has to match the recorded checksums. The content
    // of a directory can change while the configuration stays the same.
    let local_source = config
        .get("source")
        .and_then(toml::Value::as_table)
        .is_some_and(|sources| {
            sources.values().any(|source| {
                ["directory", "local-registry", "git"]
                    .iter()
                    .any(|key| source.get(key).is_some())
            })
        });
    if local_source {
        return Err("a source is replaced by local or unpinned files");
    }
    if ["rustc", "rustc-wrapper", "rustc-workspace-wrapper"]
        .iter()
        .any(|key| sets("build", key))
    {
        return Err("another compiler or a wrapper is selected");
    }
    let runner = config
        .get("target")
        .and_then(toml::Value::as_table)
        .is_some_and(|targets| {
            targets
                .values()
                .any(|target| target.get("runner").is_some())
        });
    if sets("build", "target") || runner {
        return Err("the runner would not be started directly");
    }
    Ok(())
}

/// Match the ordinary temporary build: prefer releases that support the
/// installed compiler unless the user has chosen.
fn prefer_supported_releases(environment: &mut Environment, config: &BTreeMap<PathBuf, Vec<u8>>) {
    let chosen = variable(environment, RUST_VERSION_POLICY).is_some()
        || config
            .values()
            .filter_map(|bytes| parse_config(bytes))
            .any(|config| {
                config
                    .get("resolver")
                    .is_some_and(|table| table.get("incompatible-rust-versions").is_some())
            });
    if !chosen {
        environment.push((RUST_VERSION_POLICY.into(), "fallback".into()));
    }
}

/// Path of a grammar file inside the private copy. A file outside the grammar's
/// directory, or with a name the generated project cannot spell, has none.
pub(crate) fn snapshot_path(file: &Path, base: &Path) -> Option<String> {
    let parts: Option<Vec<_>> = file
        .strip_prefix(base)
        .ok()?
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    parts
        .filter(|parts| !parts.is_empty())
        .map(|parts| parts.join("/"))
}

#[cfg(test)]
impl BuildInputs {
    pub(crate) fn fixture(spec: &RunnerSpec<'_>, sources: Vec<(String, Vec<u8>)>) -> Self {
        let context = BuildContext {
            toolchain: "release: fixture\nhost: fixture\n".into(),
            environment: Vec::new(),
            config: BTreeMap::new(),
        };
        Self::new(spec, sources, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &[u8] = b"version = 4\n\n[[package]]\nname = \"runner\"\nversion = \"0.0.0\"\n";
    const CHECKSUM: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn inputs() -> BuildInputs {
        let spec = RunnerSpec {
            grammar: Path::new("grammar.rs"),
            module: "grammar",
            package: "runner",
            cargo_toml: "[package]\nname = \"runner\"\n".into(),
            build_rs: "fn main() {}".into(),
            main_rs: "fn main() {}".into(),
        };
        BuildInputs::fixture(
            &spec,
            vec![("grammar.rs".into(), b"mod grammar {}".to_vec())],
        )
    }

    fn environment(variables: &[(&str, &str)]) -> Result<Vec<(String, String)>, String> {
        let variables = variables
            .iter()
            .map(|(name, value)| (name.into(), value.into()));
        let text = |value: OsString| value.into_string().unwrap();
        match isolated_environment(variables) {
            Ok(kept) => Ok(kept
                .into_iter()
                .map(|(name, value)| (text(name), text(value)))
                .collect()),
            Err(skip) => Err(skip.0),
        }
    }

    #[test]
    fn test_every_pinned_input_changes_the_key() {
        type Change = fn(&mut BuildInputs);
        let changes: [(&str, Change); 11] = [
            ("module", |inputs| inputs.module.push('x')),
            ("package", |inputs| inputs.package.push('x')),
            ("Cargo.toml", |inputs| inputs.project[0].1.push('#')),
            ("build.rs", |inputs| inputs.project[1].1.push('/')),
            ("main.rs", |inputs| inputs.project[2].1.push('/')),
            ("source path", |inputs| inputs.sources[0].0.push('x')),
            ("source", |inputs| inputs.sources[0].1.push(b' ')),
            ("toolchain", |inputs| inputs.context.toolchain.push('x')),
            ("environment", |inputs| {
                inputs
                    .context
                    .environment
                    .push(("RUSTFLAGS".into(), "-Copt-level=1".into()));
            }),
            ("config path", |inputs| {
                inputs
                    .context
                    .config
                    .insert("/a/config.toml".into(), vec![]);
            }),
            ("config", |inputs| {
                inputs
                    .context
                    .config
                    .insert("/a/config.toml".into(), b"[net]\n".to_vec());
            }),
        ];
        let mut keys =
            std::collections::HashSet::from([inputs().key(LOCK), inputs().key(b"another lock")]);
        assert_eq!(keys.len(), 2);
        assert_eq!(inputs().key(LOCK), inputs().key(LOCK));
        for (name, change) in changes {
            let mut changed = inputs();
            change(&mut changed);
            assert!(keys.insert(changed.key(LOCK)), "{name}");
        }
        // A byte cannot move from one field to the next unnoticed.
        let mut moved = inputs();
        moved.project[1].1 = "fn main() {}f".into();
        moved.project[2].1 = "n main() {}".into();
        assert!(keys.insert(moved.key(LOCK)));
    }

    #[test]
    fn test_only_listed_variables_reach_the_build() {
        let kept = environment(&[
            ("PATH", "/bin"),
            ("HOME", "/home/a"),
            ("RUSTFLAGS", "-g"),
            ("CARGO_PROFILE_DEV_DEBUG", "1"),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER", "clang"),
            ("RUSTC_WRAPPER", ""),
            ("CARGO_TARGET_DIR", "/elsewhere"),
            ("CARGO_REGISTRY_TOKEN", "secret"),
            ("ADZE_EMIT_ARTIFACTS", "true"),
            ("RUST_LOG", "debug"),
        ])
        .unwrap();
        let expected = [
            ("ADZE_USE_PURE_RUST", "1"),
            ("CARGO_INCREMENTAL", "0"),
            ("CARGO_PROFILE_DEV_DEBUG", "1"),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER", "clang"),
            ("CARGO_TERM_COLOR", "never"),
            ("HOME", "/home/a"),
            ("PATH", "/bin"),
            ("RUSTFLAGS", "-g"),
        ];
        assert_eq!(
            kept,
            expected.map(|(name, value)| (name.to_owned(), value.to_owned()))
        );
        for refused in [
            "RUSTC",
            "RUSTC_WRAPPER",
            "RUSTC_WORKSPACE_WRAPPER",
            "CARGO_BUILD_RUSTC",
            "CARGO_BUILD_RUSTC_WRAPPER",
            "CARGO_BUILD_TARGET",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER",
        ] {
            let error = environment(&[(refused, "value")]).unwrap_err();
            assert!(error.contains(refused), "{error}");
        }
    }

    #[test]
    fn test_configuration_is_read_from_every_level_or_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache/adze");
        let home = temp.path().join("home");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let environment: Environment = vec![("CARGO_HOME".into(), home.clone().into())];
        let read = || cargo_config(&root, &environment);
        // The machine running this test may have its own files further up.
        let before = read().unwrap().len();

        let places = [
            root.join(".cargo/config.toml"),
            temp.path().join("cache/.cargo/config"),
            home.join("config.toml"),
        ];
        for path in &places {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "[net]\nretry = 3\n").unwrap();
        }
        let found = read().unwrap();
        assert_eq!(found.len(), before + places.len());
        assert!(places.iter().all(|path| found.contains_key(path)));

        let mirror = "[source.crates-io]\nreplace-with = \"mirror\"\n\
                      [source.mirror]\nregistry = \"sparse+https://example.com/\"\n";
        std::fs::write(&places[2], mirror).unwrap();
        assert!(read().is_ok(), "checksums still hold for a registry mirror");

        for refused in [
            "include = [\"other.toml\"]\n",
            "[env]\nRUSTUP_TOOLCHAIN = \"nightly\"\n",
            "[source.crates-io]\nreplace-with = \"v\"\n[source.v]\ndirectory = \"vendor\"\n",
            "[source.v]\nlocal-registry = \"/registry\"\n",
            "[source.v]\ngit = \"https://example.com/index\"\n",
            "paths = [\"/local\"]\n",
            "[patch.crates-io]\nadze = { path = \"/local\" }\n",
            "[build]\nrustc-wrapper = \"sccache\"\n",
            "build.rustc = \"/other\"\n",
            "[build]\ntarget = \"wasm32-wasip1\"\n",
            "[target.'cfg(unix)']\nrunner = \"wrapper\"\n",
            "not toml",
        ] {
            std::fs::write(&places[2], refused).unwrap();
            assert!(read().is_err(), "{refused}");
        }
        std::fs::remove_file(&places[2]).unwrap();
        std::fs::create_dir(&places[2]).unwrap();
        assert!(read().is_err(), "a directory is not a configuration file");
        assert!(cargo_config(&root, &Vec::new()).is_err(), "no Cargo home");
    }

    #[test]
    fn test_path_and_git_dependencies_are_refused() {
        let pinned = "[package]\nname = \"a\"\n[dependencies]\nadze = { version = \"1\" }\n\
                      [build-dependencies]\nadze-tool = \"1\"\n[lib]\npath = \"grammar/lib.rs\"\n";
        assert!(refuse_unpinned_dependencies(pinned).is_ok());
        for refused in [
            "[dependencies]\nadze = { path = \"../runtime\" }\n",
            "[build-dependencies]\nadze-tool = { git = \"https://example.com\" }\n",
            "[target.'cfg(unix)'.dependencies]\nadze = { path = \"../runtime\" }\n",
            "[patch.crates-io]\nadze = \"1\"\n",
            "[package\n",
        ] {
            assert!(refuse_unpinned_dependencies(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn test_recorded_lock_pins_every_package_and_survives_only_intact() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let inputs = inputs();
        let record = |lock: &str| {
            std::fs::write(project.join("Cargo.lock"), lock).unwrap();
            inputs.record_lock(temp.path(), &project)
        };
        let runner = std::str::from_utf8(LOCK).unwrap();
        let dependency = |source: &str| {
            format!("{runner}\n[[package]]\nname = \"adze\"\nversion = \"0.10.0\"\n{source}")
        };
        let registry = "source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
        for unpinned in [
            String::new(),
            dependency(""),
            dependency(registry),
            dependency(&format!("{registry}checksum = \"abc\"\n")),
            dependency(&format!(
                "source = \"git+https://example.com#1\"\nchecksum = \"{CHECKSUM}\"\n"
            )),
            runner.replace("runner", "someone-else"),
        ] {
            assert!(record(&unpinned).is_none(), "{unpinned}");
            assert!(inputs.recorded_lock(temp.path()).is_none());
        }

        let pinned = dependency(&format!("{registry}checksum = \"{CHECKSUM}\"\n"));
        assert_eq!(record(&pinned).as_deref(), Some(pinned.as_bytes()));
        assert_eq!(
            inputs.recorded_lock(temp.path()).as_deref(),
            Some(pinned.as_bytes())
        );
        // An edited grammar asks the same dependency question. A new compiler
        // or CLI manifest asks another.
        let mut edited = self::inputs();
        edited.sources[0].1.push(b' ');
        assert!(edited.recorded_lock(temp.path()).is_some());
        edited.context.toolchain.push('x');
        assert!(edited.recorded_lock(temp.path()).is_none());

        let path = lock_records(temp.path()).join(inputs.resolution_key());
        let damaged = std::fs::read_to_string(&path)
            .unwrap()
            .replace("0.10.0", "0.10.1");
        std::fs::write(&path, damaged).unwrap();
        assert!(inputs.recorded_lock(temp.path()).is_none());
        // Resolving again replaces the damaged record.
        assert!(record(&pinned).is_some());
    }

    #[test]
    fn test_full_or_redirected_lock_records_refuse_the_cache() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("Cargo.lock"), LOCK).unwrap();
        let records = lock_records(temp.path());
        std::fs::write(&records, "mine").unwrap();
        assert!(inputs().record_lock(temp.path(), temp.path()).is_none());
        assert_eq!(std::fs::read(&records).unwrap(), b"mine");
        std::fs::remove_file(&records).unwrap();
        std::fs::create_dir(&records).unwrap();
        for index in 0..MAX_LOCK_RECORDS {
            std::fs::write(records.join(index.to_string()), "").unwrap();
        }
        assert!(inputs().record_lock(temp.path(), temp.path()).is_none());
        assert_eq!(
            std::fs::read_dir(&records).unwrap().count(),
            MAX_LOCK_RECORDS
        );
    }

    #[test]
    fn test_snapshot_paths_stay_inside_the_grammar_directory() {
        let base = Path::new("/project/src");
        let path = |file: &str| snapshot_path(Path::new(file), base);
        assert_eq!(path("/project/src/a/b.rs").as_deref(), Some("a/b.rs"));
        for outside in ["/project/src", "/project/b.rs", "/project/src/../b.rs"] {
            assert_eq!(path(outside), None, "{outside}");
        }
    }
}
