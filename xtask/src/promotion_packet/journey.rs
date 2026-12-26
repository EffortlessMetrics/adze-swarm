//! Cross-check the compact, tracked reports from a native registry run.
//! The release harness owns derivation from the full journals and archives.
//! Never follow a workstation path from an export or execute an attached file.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::local_registry::{CapturedCommand, REGISTRY_NAME, STARTER_PLAN, sparse_index_file};
use crate::local_release_install::{DEFAULT_CLI_BIN, DEFAULT_CLI_CRATE};
use crate::local_release_predicates::{PROVENANCE_RECEIPT, QUALIFICATION_FILE, Qualification};
use crate::local_release_receipt::{self as native, LocalReleaseReceipt};
use crate::release_graph::ARTIFACT_PATH;

use super::{CommitTree, Receipt, ReleaseCrateEntry, evidence, sha256_hex};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalJourney {
    artifact: String,
    target: String,
    rust_version: String,
    archive_provenance_sha256: String,
    qualification_sha256: String,
    verified_build_sha256: String,
    installed_image_sha256: String,
    original_install_lock_sha256: String,
    served_install_lock_sha256: String,
    starter_manifest_sha256: String,
    starter_lock_sha256: String,
    archives: Vec<Package>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Package {
    name: String,
    original_sha256: String,
    served_sha256: String,
    sparse_index_sha256: String,
}

// Deliberate projections of the existing reports. Deserialize the actual
// fields so duplicate keys and wrongly typed values fail at the boundary.
#[derive(Deserialize)]
struct Provenance {
    schema_version: String,
    kind: String,
    package_first_qualified: bool,
    qualification: Qualification,
    harness_status: String,
    stage: String,
    error: serde_json::Value,
    selected_version: String,
    release_graph_authority: String,
    ordered_crates: Vec<String>,
    archive_preparation_complete: bool,
    source: Source,
    archives: Vec<Archive>,
    installed_image_observation: Observation,
    install_build_artifacts: Vec<Artifact>,
    install_lock_artifacts: Vec<Artifact>,
    starter_resolution_artifacts: Vec<Artifact>,
    starter_journal_artifacts: Vec<Artifact>,
    verified_install_index: String,
}

#[derive(Deserialize)]
struct Source {
    commit: String,
    tree: String,
    clean_tracked_and_untracked: bool,
    checked_after_packaging: bool,
    gitlinks_outside_selected_packages: bool,
}

#[derive(Deserialize)]
struct Archive {
    name: String,
    version: String,
    cargo_metadata_exit_code: i32,
    state: String,
    original: Artifact,
    served: Artifact,
    sparse_index: Artifact,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Artifact {
    path: String,
    bytes: u64,
    sha256: String,
}

impl Artifact {
    fn digest(&self, expected: &str) -> Result<&str> {
        ensure!(
            self.path == expected
                && self.bytes > 0
                && self.sha256.len() == 64
                && self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                && self.sha256.bytes().any(|b| b != b'0'),
            "invalid retained identity for {expected}"
        );
        Ok(&self.sha256)
    }
}

fn unique<'a>(entries: &'a [Artifact], path: &str) -> Result<&'a Artifact> {
    let mut matches = entries.iter().filter(|row| row.path == path);
    let found = matches.next().with_context(|| format!("missing {path}"))?;
    ensure!(matches.next().is_none(), "duplicate entry for {path}");
    Ok(found)
}

struct Reports<'a> {
    root: &'a Path,
    directory: String,
}

impl Reports<'_> {
    // All paths are fixed by the reader. Never resolve artifact_directory or
    // any path from the provenance file on the local machine.
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        evidence::tracked_bytes(self.root, &format!("{}/{path}", self.directory))
            .with_context(|| format!("reading journey report {path}"))
    }

    fn checked(&self, entries: &[Artifact], path: &str) -> Result<Vec<u8>> {
        let entry = unique(entries, path)?;
        let bytes = self.read(path)?;
        ensure!(
            entry.bytes == bytes.len() as u64 && entry.sha256 == sha256_hex(&bytes),
            "{path} differs from archive provenance"
        );
        Ok(bytes)
    }
}

#[derive(Deserialize)]
struct Observation {
    requested_package: String,
    requested_version: String,
    install_root_relative_path: String,
    matched_after_init_exit_zero: bool,
    observed_image: Image,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Image {
    size_bytes: u64,
    sha256: String,
}

// Serde's default map treats a second entry with the same name as an
// update. A report must instead supply a single identity per package.
fn read_checksums<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Checksums;
    impl<'de> serde::de::Visitor<'de> for Checksums {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("one checksum per package")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut entries: M,
        ) -> Result<Self::Value, M::Error> {
            let mut checksums = BTreeMap::new();
            while let Some((name, checksum)) = entries.next_entry::<String, String>()? {
                if checksums.insert(name, checksum).is_some() {
                    return Err(serde::de::Error::custom("duplicate package checksum"));
                }
            }
            Ok(checksums)
        }
    }
    deserializer.deserialize_map(Checksums)
}

#[derive(Deserialize)]
struct Build {
    source: Binding,
    intent_sha256: String,
    stdout_sha256: String,
    compiler_units: usize,
    binary_artifact: BinaryArtifact,
    matching_deps_image: String,
    tracking: Tracking,
    retained: Artifact,
    installed: Image,
    installed_package: String,
    locked_metadata_sha256: String,
    #[serde(deserialize_with = "read_checksums")]
    verified_package_archives: BTreeMap<String, String>,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Binding {
    source_commit: String,
    source_tree: String,
    selected_version: String,
}

#[derive(Deserialize)]
struct Tracking {
    target: String,
    rustc: String,
    version_req: String,
    profile: String,
    bins: Vec<String>,
}

#[derive(Deserialize)]
struct BinaryArtifact {
    reason: String,
    package_id: String,
    target: BinaryTarget,
    profile: BinaryProfile,
    filenames: Vec<String>,
    executable: String,
    fresh: bool,
}

#[derive(Deserialize)]
struct BinaryTarget {
    kind: Vec<String>,
    crate_types: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
struct BinaryProfile {
    test: bool,
}

#[derive(Deserialize)]
struct Lock {
    source: Binding,
    intent_sha256: String,
    root: String,
    version: String,
    registry: String,
    original_lock_sha256: String,
    served_lock_sha256: String,
    external_root_archive_sha256: String,
    #[serde(deserialize_with = "read_checksums")]
    dependency_checksums: BTreeMap<String, String>,
    locked_metadata_sha256: String,
}

#[derive(Deserialize)]
struct Resolution {
    source: Binding,
    intent_sha256: String,
    metadata_sha256: String,
    manifest_sha256: String,
    lock_sha256: String,
    registry: String,
    installed_cli: String,
    #[serde(deserialize_with = "read_checksums")]
    verified_package_archives: BTreeMap<String, String>,
}

// Compare the retained request and raw output identities with the report
// produced from that operation. Never read a journal path from a report.
fn journal_matches(
    entries: &[Artifact],
    operation: &str,
    intent: &str,
    stdout: &str,
) -> Result<bool> {
    for (file, digest) in [("intent.json", intent), ("stdout.bin", stdout)] {
        let path = format!("{operation}/commands/00000001/{file}");
        if unique(entries, &path)?.digest(&path)? != digest {
            return Ok(false);
        }
    }
    Ok(true)
}

fn packages(
    export: &LocalReleaseReceipt,
    provenance: &Provenance,
    graph: &[ReleaseCrateEntry],
) -> Result<Vec<Package>> {
    ensure!(
        provenance.archives.len() == graph.len()
            && export.crates.len() == graph.len()
            && provenance
                .ordered_crates
                .iter()
                .eq(graph.iter().map(|row| &row.name)),
        "wrong release graph or archive count"
    );
    let mut packages = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for ((row, supplied), archive) in graph.iter().zip(&export.crates).zip(&provenance.archives) {
        let name = &row.name;
        let version = &row.version;
        ensure!(
            supplied.publish_order == row.order
                && supplied.name == *name
                && supplied.version == *version
                && archive.name == *name
                && archive.version == *version
                && archive.state == "indexed_from_served_manifest"
                && supplied.checksum == archive.served.sha256,
            "archive order, version or checksum mismatch for {name}"
        );
        ensure!(
            archive.cargo_metadata_exit_code == 0,
            "archive metadata check failed for {name}"
        );
        ensure!(
            !name.is_empty() && name.is_ascii() && seen.insert(name),
            "invalid or duplicate crate name"
        );
        let index = sparse_index_file(Path::new("registry/index"), name)
            .to_string_lossy()
            .replace('\\', "/");
        packages.push(Package {
            name: name.clone(),
            original_sha256: archive
                .original
                .digest(&format!("original/{name}-{version}.crate"))?
                .into(),
            served_sha256: archive
                .served
                .digest(&format!("registry/crates/{name}/{version}/download"))?
                .into(),
            sparse_index_sha256: archive.sparse_index.digest(&index)?.into(),
        });
    }
    Ok(packages)
}

// Use the path spelling for the recorded host, even when reading a Windows
// report on Linux. Do not open files from the report on the packet host.
fn recorded_path(path: &str, windows: bool) -> Option<String> {
    if !windows {
        return Some(path.to_owned());
    }
    // Windows only interprets backslashes as separators after a verbatim
    // prefix. Replacing a literal slash could create a different parent.
    let normalized = path.replace('\\', "/");
    if normalized.starts_with("//?/") && path.contains('/') {
        return None;
    }
    Some(normalized)
}

fn same_release_directory(executable: &str, image: &str, windows: bool) -> bool {
    if executable == image {
        return true;
    }
    if !windows {
        return false;
    }
    // The retained image may use a verbatim directory while Cargo reports
    // a plain one. Mirror the native length and component checks on the
    // directory itself. Plain Win32 names can lose a trailing dot or space.
    let verbatim = image.replace('/', "\\");
    let Some(path) = crate::local_release_command::plain_windows_candidate(&verbatim) else {
        return false;
    };
    path.to_str().is_some_and(|candidate| {
        candidate.replace('\\', "/") == executable
            && candidate
                .split('\\')
                .all(|part| !part.ends_with(['.', ' ']))
    })
}

fn same_dependency_image(reported: &str, image: &str, windows: bool) -> bool {
    let Some((directory, _)) = reported.rsplit_once('/') else {
        return false;
    };
    let Some((release, filename)) = image.rsplit_once("/deps/") else {
        return false;
    };
    let suffix = if windows { ".exe" } else { "" };
    same_release_directory(directory, release, windows)
        && filename
            .strip_prefix(DEFAULT_CLI_BIN)
            .and_then(|name| name.strip_prefix('-'))
            .and_then(|name| name.strip_suffix(suffix))
            .is_some_and(|hash| {
                hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
}

// Agree with the install verifier on the root compiler artifact. A matching
// report digest alone does not reconcile its contents with Cargo tracking.
fn check_compiler(build: &Build, registry: &str, version: &str, installed: &str) -> Result<()> {
    let record = &build.tracking;
    let artifact = &build.binary_artifact;
    let windows = record.target.split('-').any(|part| part == "windows");
    let bin = if windows {
        format!("{DEFAULT_CLI_BIN}.exe")
    } else {
        DEFAULT_CLI_BIN.to_owned()
    };
    let path = recorded_path(&artifact.executable, windows)
        .context("compiler record has a malformed executable path")?;
    let image = recorded_path(&build.matching_deps_image, windows)
        .context("compiler record has a malformed dependency image path")?;
    let absolute = if windows {
        path.starts_with("//")
            || (path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && path.get(1..3) == Some(":/"))
    } else {
        path.starts_with('/')
    };
    let compiler = record.rustc.lines().next().unwrap_or_default();
    let version_line = compiler
        .strip_prefix("rustc ")
        .and_then(|s| s.split_whitespace().next());
    ensure!(
        build.compiler_units >= build.verified_package_archives.len()
            && artifact.reason == "compiler-artifact"
            && artifact.package_id == format!("{registry}#{DEFAULT_CLI_CRATE}@{version}")
            && !artifact.fresh
            && !artifact.profile.test
            && artifact.target.kind == ["bin"]
            && artifact.target.crate_types == ["bin"]
            && artifact.target.name == DEFAULT_CLI_BIN
            && artifact.filenames.contains(&artifact.executable),
        "compiler record does not describe the locked CLI target"
    );
    ensure!(
        absolute
            && !path.contains('\0')
            && path.ends_with(&format!("/release/{bin}"))
            && installed == format!("bin/{bin}")
            && record.bins == [bin],
        "compiler record executable differs from the installed CLI"
    );
    ensure!(
        same_dependency_image(&path, &image, windows),
        "compiler record names an inconsistent dependency image"
    );
    ensure!(
        record.version_req == format!("={version}")
            && record.profile == "release"
            && version_line == Some(native::INSTALL_RUST_RELEASE)
            && record
                .rustc
                .lines()
                .filter_map(|line| line.strip_prefix("release: "))
                .eq([native::INSTALL_RUST_RELEASE]),
        "compiler record disagrees with the release tracking record"
    );
    Ok(())
}

fn check_install(
    export: &LocalReleaseReceipt,
    provenance: &Provenance,
    build: &Build,
    lock: &Lock,
) -> Result<()> {
    let target = &export.target;
    let version = &export.version;
    let registry = &provenance.verified_install_index;
    // The packager also uses a staging endpoint. Only the verified endpoint
    // created in stage_and_install_cli can supply the install and starter.
    ensure!(
        registry
            .strip_prefix("sparse+http://127.0.0.1:")
            .and_then(|url| url.strip_suffix("/verified/index/"))
            .is_some_and(|port| port
                .parse::<u16>()
                .is_ok_and(|n| n != 0 && n.to_string() == port)),
        "expected the verified loopback index"
    );
    let observed = &provenance.installed_image_observation;
    let retained = unique(
        &provenance.install_build_artifacts,
        "install/compiler-image.bin",
    )?;
    retained.digest("install/compiler-image.bin")?;
    ensure!(
        build.source.source_commit == export.source_commit
            && build.source.source_tree == provenance.source.tree
            && build.source.selected_version == *version
            && lock.source == build.source
            && !target.is_empty()
            && build.tracking.target == *target
            && build.tracking.rustc.lines().next() == Some(export.rust_version.as_str())
            && build
                .tracking
                .rustc
                .lines()
                .filter_map(|line| line.strip_prefix("host: "))
                .eq([target.as_str()]),
        "compiler record source, version or host mismatch"
    );
    check_compiler(
        build,
        registry,
        version,
        &observed.install_root_relative_path,
    )?;
    ensure!(
        observed.requested_package == DEFAULT_CLI_CRATE
            && observed.requested_version == *version
            && observed.matched_after_init_exit_zero
            && build.installed == observed.observed_image
            && build.retained == *retained
            && build.installed.size_bytes == retained.bytes
            && build.installed.sha256 == retained.sha256,
        "installed CLI image mismatch"
    );
    ensure!(
        journal_matches(
            &provenance.install_build_artifacts,
            "install",
            &build.intent_sha256,
            &build.stdout_sha256,
        )?,
        "reported compiler output differs from install journal"
    );
    let artifacts = &provenance.install_lock_artifacts;
    let digest = |path| unique(artifacts, path)?.digest(path);
    ensure!(
        lock.root == DEFAULT_CLI_CRATE
            && lock.version == *version
            && lock.registry == *registry
            && build.installed_package == format!("{DEFAULT_CLI_CRATE} {version} ({registry})")
            && lock.original_lock_sha256 == digest("install-lock/original.Cargo.lock")?
            && lock.served_lock_sha256 == digest("install-lock/served.Cargo.lock")?
            && lock.locked_metadata_sha256 == digest("install-lock/metadata.json")?
            && lock.locked_metadata_sha256 == build.locked_metadata_sha256
            && journal_matches(
                artifacts,
                "install-lock",
                &lock.intent_sha256,
                &lock.locked_metadata_sha256
            )?,
        "installed CLI lock mismatch"
    );
    let mut compiled = lock.dependency_checksums.clone();
    ensure!(
        !compiled.is_empty()
            && compiled
                .insert(lock.root.clone(), lock.external_root_archive_sha256.clone())
                .is_none()
            && compiled == build.verified_package_archives
            && compiled.iter().all(|(name, checksum)| export
                .crates
                .iter()
                .any(|row| &row.name == name && &row.checksum == checksum)),
        "compiled packages differ from the install lock or served archives"
    );
    Ok(())
}

fn check_resolution(
    files: &Reports<'_>,
    provenance: &Provenance,
    lock: &Lock,
    archives: &[Package],
) -> Result<Resolution> {
    let entries = &provenance.starter_resolution_artifacts;
    let report = files.checked(entries, "starter-resolution/verified.json")?;
    let resolution: Resolution = serde_json::from_slice(&report)?;
    let manifest = "starter-inputs/effective-Cargo.toml";
    let path = format!("starter-inputs/lock-{}.lock", resolution.lock_sha256);
    ensure!(
        resolution.source == lock.source
            && resolution.registry == lock.registry
            && resolution.installed_cli == lock.root
            && resolution.manifest_sha256 == unique(entries, manifest)?.digest(manifest)?
            && resolution.lock_sha256 == unique(entries, &path)?.digest(&path)?
            && journal_matches(
                entries,
                "starter-resolution",
                &resolution.intent_sha256,
                &resolution.metadata_sha256,
            )?,
        "starter resolution does not match the retained source, registry, manifest or lock"
    );
    // The starter uses every release package except the CLI. The installed
    // CLI's smaller compile graph cannot establish this property.
    let expected: BTreeMap<_, _> = archives
        .iter()
        .filter(|row| row.name != lock.root)
        .map(|row| (row.name.clone(), row.served_sha256.clone()))
        .collect();
    ensure!(
        resolution.verified_package_archives == expected,
        "starter packages differ from the served archives"
    );
    Ok(resolution)
}

fn matches_command(record: &native::ReceiptCommand, name: &str, plan: &[&str]) -> bool {
    let Some((cargo, args)) = record.argv.split_first() else {
        return false;
    };
    !cargo.trim().is_empty()
        && record.name == name
        && record.success == (record.exit_code == 0)
        && args == plan
}

fn check_starter(
    wrapper: &Receipt,
    export: &LocalReleaseReceipt,
    provenance: &Provenance,
    files: &Reports<'_>,
) -> Result<()> {
    let [test, valid, invalid] = export.commands.as_slice() else {
        anyhow::bail!("expected the three starter commands");
    };
    ensure!(
        export
            .commands
            .iter()
            .zip(STARTER_PLAN)
            .all(|(record, (name, plan))| {
                matches_command(record, name, plan) && record.argv.first() == test.argv.first()
            })
            && test.success
            && valid.success
            && invalid.exit_code == 1
            && invalid.stdout_excerpt.is_none(),
        "starter command outcome mismatch"
    );
    // The receipt truncates the test output. Count only the three generated
    // cases actually exercised in the corresponding retained stdout.
    let entries = &provenance.starter_journal_artifacts;
    let read = |path| -> Result<String> {
        String::from_utf8(files.checked(entries, path)?).context("starter output is not UTF-8")
    };
    let rejected = unique(entries, "commands/00000003/stdout.bin")?;
    ensure!(
        rejected.bytes == 0 && rejected.sha256 == sha256_hex(b""),
        "invalid parse emitted a value"
    );
    let capture = |command: &native::ReceiptCommand, stdout, stderr| CapturedCommand {
        name: command.name.clone(),
        argv: command.argv.clone(),
        exit_code: command.exit_code,
        stdout,
        stderr,
    };
    let commands = [
        capture(test, read("commands/00000001/stdout.bin")?, String::new()),
        capture(valid, read("commands/00000002/stdout.bin")?, String::new()),
        capture(
            invalid,
            String::new(),
            read("commands/00000003/stderr.bin")?,
        ),
    ];
    // Validate the full retained streams first. The producer can omit
    // Cargo progress or summarize only part of the diagnostic stream.
    native::validate_starter_proof(&commands)?;
    let [tests, accepted, rejected] = commands
        .each_ref()
        .map(native::receipt_command_from_capture);
    ensure!(
        test.stdout_excerpt == tests.stdout_excerpt,
        "starter test summary differs from the retained output"
    );
    ensure!(
        valid.stdout_excerpt == accepted.stdout_excerpt
            && invalid.stderr_excerpt == rejected.stderr_excerpt,
        "starter export does not preserve the parse results"
    );
    let counts = &wrapper.executed_counts;
    ensure!(
        evidence::successful_tests(counts)? == 3
            && counts
                .as_object()
                .is_none_or(|fields| fields.iter().all(|(key, value)| {
                    !matches!(
                        key.to_ascii_lowercase().as_str(),
                        "ignored" | "filtered_out" | "measured" | "skipped"
                    ) || value == 0
                })),
        "wrong starter test count"
    );
    Ok(())
}

pub(super) fn read(
    root: &Path,
    wrapper: &Receipt,
    raw: &[u8],
    selected: &CommitTree,
    graph: &[ReleaseCrateEntry],
) -> Result<LocalJourney> {
    let export: LocalReleaseReceipt =
        serde_json::from_slice(raw).context("parsing local release receipt")?;
    ensure!(
        export.kind == native::RECEIPT_KIND
            && export.schema_version == native::SCHEMA_VERSION
            && export.source_commit == selected.commit
            && graph
                .first()
                .is_some_and(|row| row.version == export.version)
            && export.authority == ARTIFACT_PATH
            && export.registry == REGISTRY_NAME
            && export.archive_provenance == PROVENANCE_RECEIPT,
        "wrong receipt source, version or release authority"
    );
    ensure!(
        export.package_first_qualified
            && export.qualification.package_first_qualified
            && export.qualification.selected_version == export.version,
        "unqualified receipt"
    );
    let artifact = wrapper.artifact.trim();
    let directory = artifact
        .rsplit_once('/')
        .map_or(String::new(), |(prefix, _)| format!("{prefix}/"));
    let files = Reports {
        root,
        directory: format!("{directory}adze-release-evidence"),
    };
    let archive_bytes = files.read(PROVENANCE_RECEIPT)?;
    let provenance: Provenance = serde_json::from_slice(&archive_bytes)?;
    let qualification_bytes = files.read(QUALIFICATION_FILE)?;
    let verdict: Qualification = serde_json::from_slice(&qualification_bytes)?;
    ensure!(
        provenance.kind == "local-release-archive-preparation"
            && provenance.schema_version == "3"
            && provenance.harness_status == "completed_qualified"
            && provenance.stage == "qualification"
            && provenance.error.is_null()
            && provenance.archive_preparation_complete
            && provenance.package_first_qualified
            && verdict == export.qualification
            && verdict == provenance.qualification
            && verdict.agrees_with(&export.qualification)
            && verdict.predicates.iter().all(|row| !row.evidence.is_empty()
                && row.evidence.iter().all(|path| !path.trim().is_empty())),
        "incomplete or contradictory qualification"
    );
    let source = &provenance.source;
    ensure!(
        source.commit == selected.commit
            && source.tree == selected.tree
            && source.clean_tracked_and_untracked
            && source.checked_after_packaging
            && source.gitlinks_outside_selected_packages
            && provenance.release_graph_authority == ARTIFACT_PATH
            && provenance.selected_version == export.version,
        "archive source, tree or release graph authority mismatch"
    );
    let archives = packages(&export, &provenance, graph)?;
    let build_bytes = files.checked(
        &provenance.install_build_artifacts,
        "install/verified-build.json",
    )?;
    let build: Build = serde_json::from_slice(&build_bytes)?;
    let lock_bytes = files.checked(
        &provenance.install_lock_artifacts,
        "install-lock/verified.json",
    )?;
    let lock: Lock = serde_json::from_slice(&lock_bytes)?;
    check_install(&export, &provenance, &build, &lock)?;
    let starter = check_resolution(&files, &provenance, &lock, &archives)?;
    check_starter(wrapper, &export, &provenance, &files)?;
    Ok(LocalJourney {
        artifact: artifact.into(),
        target: export.target,
        rust_version: export.rust_version,
        archive_provenance_sha256: sha256_hex(&archive_bytes),
        qualification_sha256: sha256_hex(&qualification_bytes),
        verified_build_sha256: sha256_hex(&build_bytes),
        installed_image_sha256: build.installed.sha256,
        original_install_lock_sha256: lock.original_lock_sha256,
        served_install_lock_sha256: lock.served_lock_sha256,
        starter_manifest_sha256: starter.manifest_sha256,
        starter_lock_sha256: starter.lock_sha256,
        archives,
    })
}

impl LocalJourney {
    pub(super) fn render(&self, out: &mut String) {
        out.push_str(&format!(
            "## Local registry reports for `{}`\n\n`{}` from `{}`\n\n",
            self.target, self.rust_version, self.artifact
        ));
        out.push_str("These reports cover one local registry run toward Full 0.10.0 (#853, #1125). Cargo installs the served archives after the registry rewrites their manifests. The digests identify the reported files only. The packet does not replay the build or establish execution custody.\n\n");
        out.push_str("| Reported input | SHA-256 |\n|---|---|\n");
        for (label, digest) in [
            ("Archive provenance", &self.archive_provenance_sha256),
            ("Qualification", &self.qualification_sha256),
            ("Verified build", &self.verified_build_sha256),
            ("Installed CLI", &self.installed_image_sha256),
            ("Original install lock", &self.original_install_lock_sha256),
            ("Served install lock", &self.served_install_lock_sha256),
            ("Starter manifest", &self.starter_manifest_sha256),
            ("Starter lock", &self.starter_lock_sha256),
        ] {
            out.push_str(&format!("| {label} | `{digest}` |\n"));
        }
        out.push_str("\n| Package | Original archive SHA-256 | Served archive SHA-256 | Sparse index SHA-256 |\n|---|---|---|---|\n");
        for row in &self.archives {
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` | `{}` |\n",
                row.name, row.original_sha256, row.served_sha256, row.sparse_index_sha256
            ));
        }
        out.push('\n');
    }
}
