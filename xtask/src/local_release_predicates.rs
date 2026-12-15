//! Predicate derivation for the package-first release receipt (#1065).
//!
//! `package_first_qualified` is computed here from retained artifacts, never
//! declared. Each predicate re-reads the evidence root: the retained record and
//! the bytes it names must still agree. A missing, changed or contradictory
//! artifact leaves the predicate `not_derived` and refuses the aggregate.
//!
//! Member inventories are re-extracted with the production archive helper
//! (Python 3.8+), so an archive that no longer matches its recorded members
//! refuses as well. This module proves artifact and journal identity; it does
//! not prove immutable execution custody, and it makes no cross-platform or
//! public-registry claim.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Component, Path};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::local_registry::{CapturedCommand, STARTER_PLAN};
use crate::local_release_command::{
    NativeString, WholeRunOperation, channel_digest, sha256, verify_whole_run_operations,
};
use crate::release_graph::ARTIFACT_PATH as GRAPH_AUTHORITY;

pub const SCHEMA_VERSION: u32 = 1;
pub const KIND: &str = "local-release-qualification";
/// Durable archive/index/preparation record written by the release harness.
pub const PROVENANCE_RECEIPT: &str = "archive-provenance.json";
/// Retained output of the last derivation over this evidence root.
pub const QUALIFICATION_FILE: &str = "qualification.json";

pub const CLEAN_SOURCE: &str = "clean_source_and_release_graph";
pub const ARCHIVES: &str = "original_and_served_archives";
pub const LOCKED_RESOLUTION: &str = "locked_dependency_resolution";
pub const INSTALL_JOURNAL: &str = "journaled_cargo_install";
pub const COMPILER_IMAGE: &str = "compiler_image_matches_installed";
pub const INSTALLED_STARTER: &str = "installed_cli_and_starter_execution";
pub const AGGREGATE: &str = "aggregate_receipt_derived";

/// Every predicate required before the aggregate may qualify.
pub const REQUIRED: [&str; 7] = [
    CLEAN_SOURCE,
    ARCHIVES,
    LOCKED_RESOLUTION,
    INSTALL_JOURNAL,
    COMPILER_IMAGE,
    INSTALLED_STARTER,
    AGGREGATE,
];

/// Files the starter journey retains at the evidence root. The harness records
/// these digests at qualification time so the journey is anchored to the
/// receipt rather than only to its own journal.
pub(crate) fn starter_journal_paths() -> Vec<String> {
    let mut paths = vec!["whole-run-receipt.json".to_string()];
    for slot in 1..=STARTER_PLAN.len() {
        for file in ["intent.json", "stdout.bin", "stderr.bin", "completion.json"] {
            paths.push(format!("commands/{slot:08}/{file}"));
        }
    }
    paths
}

const ARTIFACT_LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Predicate {
    pub id: String,
    pub derived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Retained files or records this verdict was computed from.
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Qualification {
    pub schema_version: u32,
    pub kind: String,
    pub selected_version: String,
    pub release_graph_authority: String,
    /// `true` only when every required predicate is derived from evidence.
    pub package_first_qualified: bool,
    pub predicates: Vec<Predicate>,
}

impl Qualification {
    pub fn predicate(&self, id: &str) -> Option<&Predicate> {
        self.predicates.iter().find(|predicate| predicate.id == id)
    }

    pub fn derived(&self, id: &str) -> bool {
        self.predicate(id)
            .is_some_and(|predicate| predicate.derived)
    }

    fn well_formed(&self) -> bool {
        // Exact length and full coverage exclude duplicates and unknown IDs.
        self.schema_version == SCHEMA_VERSION
            && self.kind == KIND
            && self.release_graph_authority == GRAPH_AUTHORITY
            && self.predicates.len() == REQUIRED.len()
            && REQUIRED.iter().all(|id| self.predicate(id).is_some())
            && self
                .predicates
                .iter()
                .all(|row| row.derived == row.reason.is_none())
            && self.package_first_qualified == self.predicates.iter().all(|row| row.derived)
    }

    /// True when two derivations reach the same verdict for the same candidate.
    /// Evidence paths may legitimately differ between runs (for example when a
    /// retained record is re-read), so only verdicts are compared.
    pub fn agrees_with(&self, other: &Self) -> bool {
        self.well_formed()
            && other.well_formed()
            && self.selected_version == other.selected_version
            && self.package_first_qualified == other.package_first_qualified
            && REQUIRED
                .iter()
                .all(|id| self.derived(id) == other.derived(id))
    }
}

enum Phase {
    BeforeWrite,
    Retained,
}

/// Only the writer can make the initial decision before both copies exist.
pub(crate) fn derive_initial(
    evidence_root: &Path,
    graph: Option<&[String]>,
    version: &str,
) -> Qualification {
    derive_for(evidence_root, graph, version, Phase::BeforeWrite)
}

/// Recompute the qualification from an existing pair of retained records.
///
/// `graph` is the freshly loaded commit authority (`policy/release-graph.toml`);
/// `None` means the authority could not be reloaded and the source predicate
/// refuses. `version` is the selected release version the caller believes it is
/// qualifying, so a stale receipt cannot masquerade as this candidate.
pub fn derive(evidence_root: &Path, graph: Option<&[String]>, version: &str) -> Qualification {
    derive_for(evidence_root, graph, version, Phase::Retained)
}

fn derive_for(
    evidence_root: &Path,
    graph: Option<&[String]>,
    version: &str,
    phase: Phase,
) -> Qualification {
    let provenance = read_json(&evidence_root.join(PROVENANCE_RECEIPT)).ok();
    let source = provenance
        .as_ref()
        .and_then(|value| SourceId::parse(value).ok());
    let ctx = Scope {
        root: evidence_root,
        provenance: provenance.as_ref(),
        source: source.as_ref(),
        graph,
        version,
    };
    type Check = fn(&Scope<'_>) -> Result<Vec<String>>;
    const CHECKS: [(&str, Check); 6] = [
        (CLEAN_SOURCE, clean_source),
        (ARCHIVES, original_and_served_archives),
        (LOCKED_RESOLUTION, locked_dependency_resolution),
        (INSTALL_JOURNAL, journaled_cargo_install),
        (COMPILER_IMAGE, compiler_image_matches_installed),
        (INSTALLED_STARTER, installed_cli_and_starter_execution),
    ];
    let mut predicates = Vec::with_capacity(REQUIRED.len());
    for (id, check) in CHECKS {
        predicates.push(match check(&ctx) {
            Ok(evidence) => Predicate {
                id: id.to_string(),
                derived: true,
                reason: None,
                evidence,
            },
            Err(error) => Predicate {
                id: id.to_string(),
                derived: false,
                reason: Some(format!("{error:#}")),
                evidence: Vec::new(),
            },
        });
    }
    let aggregate = match aggregate_receipt_derived(&ctx, &predicates, phase) {
        Ok(evidence) => Predicate {
            id: AGGREGATE.to_string(),
            derived: true,
            reason: None,
            evidence,
        },
        Err(error) => Predicate {
            id: AGGREGATE.to_string(),
            derived: false,
            reason: Some(format!("{error:#}")),
            evidence: Vec::new(),
        },
    };
    let qualified = predicates.iter().all(|predicate| predicate.derived) && aggregate.derived;
    predicates.push(aggregate);
    Qualification {
        schema_version: SCHEMA_VERSION,
        kind: KIND.to_string(),
        selected_version: version.to_string(),
        release_graph_authority: GRAPH_AUTHORITY.to_string(),
        package_first_qualified: qualified,
        predicates,
    }
}

struct Scope<'a> {
    root: &'a Path,
    provenance: Option<&'a Value>,
    source: Option<&'a SourceId>,
    graph: Option<&'a [String]>,
    version: &'a str,
}

impl Scope<'_> {
    fn provenance(&self) -> Result<&Value> {
        self.provenance
            .context("missing retained archive-provenance.json")
    }

    fn source(&self) -> Result<&SourceId> {
        self.source
            .context("archive-provenance.json carries no usable source identity")
    }

    fn ordered(&self) -> Result<Vec<String>> {
        strings_at(self.provenance()?, "/ordered_crates")
    }

    /// The installed CLI crate, when the observation exists. Its absence only
    /// refuses the predicates that need it.
    fn install_root(&self) -> Option<&str> {
        self.provenance
            .and_then(|value| pstr(value, "/installed_image_observation/requested_package").ok())
    }

    fn install_index(&self) -> Result<&str> {
        pstr(self.provenance()?, "/verified_install_index")
    }
}

struct SourceId {
    commit: String,
    tree: String,
    version: String,
}

impl SourceId {
    fn parse(value: &Value) -> Result<Self> {
        Ok(Self {
            commit: pstr(value, "/source/commit")?.to_owned(),
            tree: pstr(value, "/source/tree")?.to_owned(),
            version: pstr(value, "/selected_version")?.to_owned(),
        })
    }

    fn require_full_identity(&self) -> Result<()> {
        for (label, identity) in [("commit", &self.commit), ("tree", &self.tree)] {
            if identity.len() != 40 || !identity.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("source {label} is not a full Git identity: {identity:?}");
            }
        }
        Ok(())
    }

    fn matches_source_record(&self, record: &Value, scope: &str) -> Result<()> {
        let commit = pstr(record, "/source_commit")?;
        let tree = pstr(record, "/source_tree")?;
        let version = pstr(record, "/selected_version")?;
        if (commit, tree, version)
            != (
                self.commit.as_str(),
                self.tree.as_str(),
                self.version.as_str(),
            )
        {
            bail!(
                "{scope} was recorded for a different source identity ({commit}/{tree}/{version})"
            );
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Predicate 1: clean source and the exact release graph
// ---------------------------------------------------------------------------

fn clean_source(ctx: &Scope<'_>) -> Result<Vec<String>> {
    let provenance = ctx.provenance()?;
    let mut evidence = vec![PROVENANCE_RECEIPT.to_string()];
    if pstr(provenance, "/kind")? != "local-release-archive-preparation" {
        bail!("retained record is not an archive-preparation receipt");
    }
    let authority = pstr(provenance, "/release_graph_authority")?;
    if authority != GRAPH_AUTHORITY {
        bail!("receipt cites release graph authority {authority:?}, expected {GRAPH_AUTHORITY:?}");
    }
    let recorded = ctx.ordered()?;
    let graph = ctx
        .graph
        .context("release graph authority could not be reloaded")?;
    if recorded != graph {
        bail!(
            "receipt release graph has {} crate(s) that disagree with the reloaded {GRAPH_AUTHORITY}",
            recorded.len()
        );
    }
    let selected = pstr(provenance, "/selected_version")?;
    if selected != ctx.version {
        bail!(
            "receipt qualifies version {selected:?}, not the selected version {:?}",
            ctx.version
        );
    }
    let source = ctx.source()?;
    source.require_full_identity()?;
    if !pbool(provenance, "/source/clean_tracked_and_untracked")? {
        bail!("source was not a clean tracked/untracked working tree when it was exported");
    }
    if !pbool(provenance, "/source/checked_after_packaging")? {
        bail!("source identity was not re-checked after packaging");
    }
    if !pbool(provenance, "/source/gitlinks_outside_selected_packages")? {
        bail!("source gitlinks were not proven to be outside the selected packages");
    }
    if !pbool(provenance, "/archive_preparation_complete")? {
        bail!("archive preparation did not complete over the selected release graph");
    }
    for (pointer, expected) in [
        ("/source/archive", "source.tar"),
        ("/source/inventory", "source-files.json"),
    ] {
        let record = pointer_value(provenance, pointer)?;
        verify_artifact(ctx.root, record, expected)?;
        evidence.push(expected.to_string());
    }
    let roots = pobj(provenance, "/source/selected_package_roots")?;
    if roots.len() != graph.len() || !graph.iter().all(|name| roots.contains_key(name.as_str())) {
        bail!("recorded selected package roots do not cover the release graph");
    }
    for (name, value) in roots {
        let path = value
            .as_str()
            .with_context(|| format!("{name} has no package root"))?;
        plain_relative(path).with_context(|| format!("selected root for {name}"))?;
        evidence.push(format!("source/{path}"));
    }
    Ok(evidence)
}

// ---------------------------------------------------------------------------
// Predicate 2: original and served archives, index rows and transformations
// ---------------------------------------------------------------------------

fn original_and_served_archives(ctx: &Scope<'_>) -> Result<Vec<String>> {
    let provenance = ctx.provenance()?;
    let version = ctx.version;
    let ordered = ctx.ordered()?;
    let archives = parr(provenance, "/archives")?;
    if archives.len() != ordered.len() {
        bail!(
            "receipt retains {} archive(s) for {} selected crate(s)",
            archives.len(),
            ordered.len()
        );
    }
    let mut evidence = vec![PROVENANCE_RECEIPT.to_string()];
    let retained_lock = retained_lock_pair(ctx.root)?;
    let install_root = ctx.install_root();
    let mut seen = BTreeSet::new();
    for (name, archive) in ordered.iter().zip(archives) {
        if !seen.insert(name.as_str()) {
            bail!("duplicate archive record for {name}");
        }
        if pstr(archive, "/name")? != name || pstr(archive, "/version")? != version {
            bail!("archive record for {name} names a different package or version");
        }
        if pstr(archive, "/state")? != "indexed_from_served_manifest" {
            bail!("archive {name} was not finalized as an indexed served archive");
        }
        let member = format!("{name}-{version}");
        let original_path = format!("original/{member}.crate");
        let served_path = format!("registry/crates/{name}/{version}/download");
        verify_artifact(
            ctx.root,
            pointer_value(archive, "/original")?,
            &original_path,
        )?;
        verify_artifact(ctx.root, pointer_value(archive, "/served")?, &served_path)?;
        for (pointer, expected) in [
            (
                "/original_manifest",
                format!("metadata/{member}/Cargo.toml.original"),
            ),
            (
                "/served_manifest",
                format!("metadata/{member}/Cargo.toml.served"),
            ),
            (
                "/original_members",
                format!("metadata/{member}/original-files.json"),
            ),
            (
                "/served_members",
                format!("metadata/{member}/served-files.json"),
            ),
        ] {
            verify_artifact(ctx.root, pointer_value(archive, pointer)?, &expected)?;
            evidence.push(expected);
        }
        let served_sha = pstr(pointer_value(archive, "/served")?, "/sha256")?;
        let index_path = index_row_path(name);
        verify_artifact(
            ctx.root,
            pointer_value(archive, "/sparse_index")?,
            &index_path,
        )?;
        evidence.push(index_path.clone());
        let row = read_json(&ctx.root.join(&index_path))?;
        if (
            pstr(&row, "/name")?,
            pstr(&row, "/vers")?,
            pstr(&row, "/cksum")?,
        ) != (name.as_str(), version, served_sha)
        {
            bail!("sparse index row for {name} does not serve the retained archive checksum");
        }

        // Re-extract both archives and recompute the transformation.
        let original_root = ctx.root.join(&original_path);
        let served_root = ctx.root.join(&served_path);
        let before_inventory = archive_inventory(&original_root, &member)?;
        let after_inventory = archive_inventory(&served_root, &member)?;
        for (pointer, actual) in [
            ("/original_members", &before_inventory),
            ("/served_members", &after_inventory),
        ] {
            let recorded_path = pstr(pointer_value(archive, pointer)?, "/path")?;
            let recorded: BTreeMap<String, FileIdentity> =
                read_json(&ctx.root.join(recorded_path))?;
            if recorded != *actual {
                bail!("{recorded_path} no longer matches the archive it was extracted from");
            }
        }
        let changes = archive_changes(
            archive,
            name,
            &before_inventory,
            &after_inventory,
            &retained_lock,
            install_root,
        )?;
        evidence.push(original_path);
        evidence.push(served_path);
        evidence.extend(changes);
    }
    Ok(evidence)
}

/// Only an exact-version manifest rewrite, and — for the installed CLI root —
/// the prepared install-root lock, may differ between the two archives.
fn archive_changes(
    archive: &Value,
    name: &str,
    before: &BTreeMap<String, FileIdentity>,
    after: &BTreeMap<String, FileIdentity>,
    retained_lock: &Option<(String, String)>,
    install_root: Option<&str>,
) -> Result<Vec<String>> {
    if before.keys().ne(after.keys()) {
        bail!("served archive for {name} added or removed members");
    }
    // Bind the original CLI lock even if it needed no rewrite. It determines
    // which release archives the CLI itself must resolve and compile.
    if install_root == Some(name) {
        let (original, served) = retained_lock
            .as_ref()
            .context("missing retained install-root locks")?;
        if before.get("Cargo.lock").map(|file| &file.sha256) != Some(original)
            || after.get("Cargo.lock").map(|file| &file.sha256) != Some(served)
        {
            bail!("install-root locks do not match the original and served archives for {name}");
        }
    }
    let mut expected = Vec::new();
    for (member, previous) in before {
        let current = &after[member];
        if current == previous {
            continue;
        }
        if previous.unix_mode != current.unix_mode {
            bail!("served archive for {name} changed the mode of `{member}`");
        }
        let prepared_lock = match member.as_str() {
            "Cargo.toml" => false,
            "Cargo.lock" if install_root == Some(name) => true,
            "Cargo.lock" => bail!("{name} changed Cargo.lock but is not the install root"),
            other => bail!("served archive for {name} changed unapproved member `{other}`"),
        };
        expected.push(predicate_change(
            archive,
            member,
            previous,
            current,
            prepared_lock,
        )?);
    }
    let recorded = parr(archive, "/changes")?.len();
    if recorded != expected.len() {
        bail!(
            "{name} records {recorded} transformation(s) but {} member(s) differ",
            expected.len()
        );
    }
    Ok(expected)
}

fn predicate_change(
    archive: &Value,
    member: &str,
    before: &FileIdentity,
    after: &FileIdentity,
    prepared_lock: bool,
) -> Result<String> {
    let change = parr(archive, "/changes")?
        .iter()
        .find(|change| pstr(change, "/member").ok() == Some(member))
        .with_context(|| format!("no recorded transformation for `{member}`"))?;
    if (
        pstr(change, "/before_sha256")?,
        pstr(change, "/after_sha256")?,
    ) != (before.sha256.as_str(), after.sha256.as_str())
    {
        bail!("recorded bytes for the `{member}` transformation disagree with the archive");
    }
    let reason = pstr(change, "/reason")?;
    let expected_reason = if prepared_lock {
        "prepared install-root registry source and checksums"
    } else {
        "existing local-registry exact-version manifest rewrite"
    };
    if reason != expected_reason {
        bail!("`{member}` transformation cites an unexpected reason: {reason:?}");
    }
    Ok(member.to_string())
}

/// Digest of the two retained locks, when present. The install root must
/// bind both digests to the corresponding archive members.
fn retained_lock_pair(root: &Path) -> Result<Option<(String, String)>> {
    let original = root.join("install-lock/original.Cargo.lock");
    let served = root.join("install-lock/served.Cargo.lock");
    if !original.is_file() || !served.is_file() {
        return Ok(None);
    }
    Ok(Some((
        sha256(&fs::read(&original)?),
        sha256(&fs::read(&served)?),
    )))
}

// ---------------------------------------------------------------------------
// Predicate 3: actual locked dependency resolution of the served lock
// ---------------------------------------------------------------------------

fn locked_dependency_resolution(ctx: &Scope<'_>) -> Result<Vec<String>> {
    let source = ctx.source()?;
    let version = ctx.version;
    let ordered = ctx.ordered()?;
    let install_root = ctx
        .install_root()
        .context("install root crate is not recorded")?;
    if !ordered.iter().any(|name| name == install_root) {
        bail!("install root {install_root} is not in the release graph");
    }
    let index = ctx.install_index()?;
    let mut evidence = vec![PROVENANCE_RECEIPT.to_string()];
    let verified = read_json(&ctx.root.join("install-lock/verified.json"))
        .context("missing verified install-lock resolution")?;
    evidence.push("install-lock/verified.json".to_string());
    source.matches_source_record(
        pointer_value(&verified, "/source")?,
        "install-lock resolution",
    )?;
    if (
        pstr(&verified, "/root")?,
        pstr(&verified, "/version")?,
        pstr(&verified, "/registry")?,
    ) != (install_root, version, index)
    {
        bail!("install-lock resolution names a different root, version or registry");
    }
    let step = CommandEvidence::load(ctx, "install-lock", 1, "install-locked-metadata")?;
    let arguments = step.arguments()?;
    for required in ["metadata", "--locked", "--format-version", "1"] {
        if !arguments.iter().any(|argument| argument == required) {
            bail!("install-lock resolution argv never requested `{required}`");
        }
    }
    if step.exit_code()? != 0 {
        bail!("install-lock resolution did not exit zero");
    }
    if step.intent_sha256()? != pstr(&verified, "/intent_sha256")? {
        bail!("verified install-lock resolution does not bind the retained journal intent");
    }
    let InstallArchives {
        served_lock,
        original_lock,
        checksums: mut expected,
    } = install_archives(ctx, install_root)?;
    let metadata_bytes = fs::read(ctx.root.join("install-lock/metadata.json"))
        .context("missing locked metadata projection")?;
    if metadata_bytes != step.stdout {
        bail!("install-lock metadata does not match journaled stdout");
    }
    let (served_sha, original_sha, metadata_sha) = (
        sha256(&served_lock),
        sha256(&original_lock),
        sha256(&metadata_bytes),
    );
    for (pointer, actual) in [
        ("/served_lock_sha256", &served_sha),
        ("/original_lock_sha256", &original_sha),
        ("/locked_metadata_sha256", &metadata_sha),
    ] {
        if pstr(&verified, pointer)? != actual {
            bail!("retained install-lock file no longer matches {pointer}");
        }
    }
    evidence.extend(
        [
            "install-lock/served.Cargo.lock",
            "install-lock/original.Cargo.lock",
            "install-lock/metadata.json",
        ]
        .map(str::to_string),
    );

    // The served lock must resolve every selected dependency from the verified
    // local registry at its retained archive checksum — not from the workspace.
    let root_checksum = expected
        .remove(install_root)
        .with_context(|| format!("install root {install_root} has no served archive"))?;
    if pstr_and_map(&verified, "/dependency_checksums")? != expected {
        bail!("verified install-lock resolution does not bind the served dependency archives");
    }
    if pstr(&verified, "/external_root_archive_sha256")? != root_checksum {
        bail!("verified install-lock resolution does not bind the served install-root archive");
    }
    // Cargo may retain [[patch.unused]] for the release packages that
    // packaging offered but the CLI did not use. They are never lock rows.
    let unused = ordered
        .iter()
        .map(String::as_str)
        .filter(|&name| name != install_root && !expected.contains_key(name))
        .collect();
    verify_lock_rows(
        std::str::from_utf8(&served_lock).context("served lock is not UTF-8 TOML")?,
        install_root,
        version,
        version,
        index,
        &expected,
        &unused,
    )?;
    verify_locked_metadata(
        &metadata_bytes,
        install_root,
        version,
        index,
        &ordered,
        &expected,
    )?;
    Ok(evidence)
}

struct InstallArchives {
    original_lock: Vec<u8>,
    served_lock: Vec<u8>,
    checksums: BTreeMap<String, String>,
}

/// Replay the permitted rewrite of the original packaged CLI lock. Neither
/// metadata nor the build report gets to select its own expected packages.
/// Starter-only packages are checked separately against the release graph.
fn install_archives(ctx: &Scope<'_>, root: &str) -> Result<InstallArchives> {
    let original_lock = fs::read(ctx.root.join("install-lock/original.Cargo.lock"))
        .context("missing original install-root lock")?;
    let served_lock = fs::read(ctx.root.join("install-lock/served.Cargo.lock"))
        .context("missing served install-root lock")?;
    let mut archives = served_archive_checksums(ctx)?;
    let prepared = crate::local_registry::prepare_install_lock(
        std::str::from_utf8(&original_lock).context("invalid original install-root lock")?,
        root,
        ctx.version,
        ctx.install_index()?,
        &ctx.ordered()?,
        &archives,
    )?;
    if prepared.contents.as_bytes() != served_lock {
        bail!("served install-root lock differs from the prepared original lock");
    }
    let mut checksums = prepared.dependencies;
    let checksum = archives
        .remove(root)
        .with_context(|| format!("install root {root} has no served archive"))?;
    checksums.insert(root.to_owned(), checksum);
    Ok(InstallArchives {
        original_lock,
        served_lock,
        checksums,
    })
}

/// Check the resolved dependency graph Cargo produced under `--locked`: one
/// workspace root, every selected dependency from the verified registry at its
/// retained checksum, and no path package anywhere else.
fn verify_locked_metadata(
    raw: &[u8],
    install_root: &str,
    version: &str,
    registry: &str,
    ordered: &[String],
    expected: &BTreeMap<String, String>,
) -> Result<()> {
    let graph: Value = serde_json::from_slice(raw).context("parsing locked metadata projection")?;
    let root_id = pstr(&graph, "/resolve/root")?;
    if parr(&graph, "/workspace_members")? != [Value::String(root_id.to_owned())] {
        bail!("locked resolution has an unexpected workspace");
    }
    if parr(&graph, "/resolve/nodes")?.is_empty() {
        bail!("locked resolution has no resolved nodes");
    }
    let mut found_root = false;
    let mut selected = BTreeSet::new();
    for package in parr(&graph, "/packages")? {
        let name = pstr(package, "/name")?;
        let id = pstr(package, "/id")?;
        if id == root_id {
            if found_root
                || name != install_root
                || pstr(package, "/version")? != version
                || !pointer_value(package, "/source")?.is_null()
            {
                bail!("locked resolution root identity differs from the installed CLI");
            }
            found_root = true;
            continue;
        }
        match expected.get(name) {
            Some(_) => {
                if pstr(package, "/version")? != version
                    || pstr(package, "/source")? != registry
                    || !selected.insert(name)
                {
                    bail!("locked resolution selected an unverified package: {id}");
                }
            }
            None => {
                if ordered.iter().any(|selected| selected == name) || package["source"] == registry
                {
                    bail!("locked resolution selected a package outside the CLI lock: {id}");
                }
                if pointer_value(package, "/source")?.is_null() {
                    bail!("locked resolution contains a path package: {id}");
                }
            }
        }
    }
    if !found_root || selected.len() != expected.len() {
        bail!("locked resolution omits selected release packages");
    }
    Ok(())
}

/// Shared row check for a Cargo lock: the root row is source-less, selected
/// dependencies are pinned to the verified registry, and every other row
/// carries a checksum rather than a local path.
fn verify_lock_rows(
    text: &str,
    root_name: &str,
    root_version: &str,
    version: &str,
    registry: &str,
    expected: &BTreeMap<String, String>,
    unused: &BTreeSet<&str>,
) -> Result<()> {
    let lock: Lock = toml::from_str(text).context("parsing served Cargo lock")?;
    if lock.version != 4 {
        bail!("unsupported served lock version");
    }
    if let Some(patch) = &lock.patch {
        let mut remaining = unused.clone();
        if patch.unused.is_empty()
            || patch
                .unused
                .iter()
                .any(|row| row.version != version || !remaining.remove(row.name.as_str()))
            || !remaining.is_empty()
        {
            bail!("unexpected unused patch entries in the served lock");
        }
    }
    let mut seen = BTreeSet::new();
    let mut selected = BTreeSet::new();
    let mut has_root = false;
    for row in &lock.package {
        if unused.contains(row.name.as_str()) {
            bail!("starter-only package {} appears in the CLI lock", row.name);
        }
        if !seen.insert((
            row.name.as_str(),
            row.version.as_str(),
            row.source.as_deref(),
        )) {
            bail!("duplicate served lock row for {}", row.name);
        }
        if row.name == root_name {
            if has_root
                || row.version != root_version
                || row.source.is_some()
                || row.checksum.is_some()
            {
                bail!("served lock root identity differs from the expected package");
            }
            has_root = true;
            continue;
        }
        match expected.get(&row.name) {
            Some(checksum) => {
                if row.source.as_deref() != Some(registry)
                    || row.version != version
                    || row.checksum.as_ref() != Some(checksum)
                    || !selected.insert(row.name.clone())
                {
                    bail!(
                        "served lock dependency {} is not the verified registry archive",
                        row.name
                    );
                }
            }
            None => {
                if row.source.as_deref().is_none() {
                    bail!("served lock contains a path package: {}", row.name);
                }
                if !row.checksum.as_deref().is_some_and(|checksum| {
                    checksum.len() == 64 && checksum.bytes().all(|b| b.is_ascii_hexdigit())
                }) {
                    bail!(
                        "served lock dependency {} has no registry checksum",
                        row.name
                    );
                }
            }
        }
    }
    if !has_root || selected.len() != expected.len() {
        bail!("served lock omits selected release packages");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared evidence helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct FileIdentity {
    bytes: u64,
    sha256: String,
    unix_mode: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct Lock {
    version: u32,
    package: Vec<LockRow>,
    patch: Option<UnusedPatches>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnusedPatches {
    unused: Vec<UnusedPatch>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnusedPatch {
    name: String,
    version: String,
}

#[derive(Debug, Deserialize)]
struct LockRow {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&raw).with_context(|| format!("parsing {}", path.display()))
}

fn pointer_value<'a>(value: &'a Value, pointer: &str) -> Result<&'a Value> {
    value
        .pointer(pointer)
        .with_context(|| format!("missing retained field {pointer}"))
}

fn pstr<'a>(value: &'a Value, pointer: &str) -> Result<&'a str> {
    pointer_value(value, pointer)?
        .as_str()
        .with_context(|| format!("retained field {pointer} must be a string"))
}

fn pbool(value: &Value, pointer: &str) -> Result<bool> {
    pointer_value(value, pointer)?
        .as_bool()
        .with_context(|| format!("retained field {pointer} must be a boolean"))
}

fn parr<'a>(value: &'a Value, pointer: &str) -> Result<&'a [Value]> {
    pointer_value(value, pointer)?
        .as_array()
        .map(Vec::as_slice)
        .with_context(|| format!("retained field {pointer} must be an array"))
}

fn pobj<'a>(value: &'a Value, pointer: &str) -> Result<&'a serde_json::Map<String, Value>> {
    pointer_value(value, pointer)?
        .as_object()
        .with_context(|| format!("retained field {pointer} must be an object"))
}

fn strings_at(value: &Value, pointer: &str) -> Result<Vec<String>> {
    parr(value, pointer)?
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("retained field {pointer} must contain strings"))
        })
        .collect()
}

fn plain_relative(path: &str) -> Result<()> {
    if path.is_empty() || path.contains('\\') {
        bail!("{path:?} is not a plain relative path");
    }
    if !matches!(
        Path::new(path).components().next(),
        Some(Component::Normal(_))
    ) || !Path::new(path)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        bail!("{path:?} is not a plain relative path");
    }
    Ok(())
}

/// Artifact paths recorded under one receipt array, in order.
fn pstrs_at(value: &Value, pointer: &str) -> Result<Vec<String>> {
    parr(value, pointer)?
        .iter()
        .map(|artifact| Ok(pstr(artifact, "/path")?.to_owned()))
        .collect()
}

/// Verify one retained artifact record against the bytes now on disk.
fn verify_artifact(root: &Path, record: &Value, expected: &str) -> Result<()> {
    let path = pstr(record, "/path")?;
    if path != expected {
        bail!("retained artifact path {path:?} is not {expected:?}");
    }
    plain_relative(path)?;
    let full = root.join(path);
    let metadata = fs::symlink_metadata(&full).with_context(|| format!("missing {path}"))?;
    if !metadata.file_type().is_file() {
        bail!("{path} is not a regular file");
    }
    let bytes = pointer_value(record, "/bytes")?
        .as_u64()
        .with_context(|| format!("{path} has no retained byte count"))?;
    if metadata.len() != bytes {
        bail!(
            "{path} is {} bytes, retained record says {bytes}",
            metadata.len()
        );
    }
    if sha256_hex_file(&full)? != pstr(record, "/sha256")? {
        bail!("{path} changed after it was retained");
    }
    Ok(())
}

fn sha256_hex_file(path: &Path) -> Result<String> {
    let metadata =
        fs::symlink_metadata(path).with_context(|| format!("hashing {}", path.display()))?;
    if !metadata.file_type().is_file() {
        bail!("{} is not a regular file", path.display());
    }
    if metadata.len() > ARTIFACT_LIMIT {
        bail!("{} exceeds the retained artifact limit", path.display());
    }
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > ARTIFACT_LIMIT {
            bail!("{} changed while it was hashed", path.display());
        }
        hasher.update(&buffer[..count]);
    }
    if total != metadata.len() {
        bail!("{} changed while it was hashed", path.display());
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn file_inventory(root: &Path) -> Result<BTreeMap<String, FileIdentity>> {
    let mut inventory = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            bail!("{} is not a regular file", entry.path().display());
        }
        let metadata = entry.metadata()?;
        #[cfg(unix)]
        let unix_mode = {
            use std::os::unix::fs::PermissionsExt;
            Some(metadata.permissions().mode() & 0o7777)
        };
        #[cfg(not(unix))]
        let unix_mode = None;
        inventory.insert(
            relative_text(entry.path(), root)?,
            FileIdentity {
                bytes: metadata.len(),
                sha256: sha256_hex_file(entry.path())?,
                unix_mode,
            },
        );
    }
    Ok(inventory)
}

fn relative_text(path: &Path, root: &Path) -> Result<String> {
    Ok(path
        .strip_prefix(root)
        .with_context(|| format!("{} is outside {}", path.display(), root.display()))?
        .to_str()
        .context("retained evidence requires UTF-8 path names")?
        .replace('\\', "/"))
}

fn extract(archive: &Path, expected_root: &str) -> Result<tempfile::TempDir> {
    let extracted = tempfile::Builder::new()
        .prefix("adze-qualification-extract-")
        .tempdir()?;
    crate::local_registry::extract_package_to(archive, extracted.path(), expected_root)
        .with_context(|| format!("re-extracting {}", archive.display()))?;
    Ok(extracted)
}

/// Extract once per archive digest. The key is the archive's own bytes, so a
/// replaced archive is always re-extracted; only identical inputs are reused.
fn archive_inventory(
    archive: &Path,
    expected_root: &str,
) -> Result<BTreeMap<String, FileIdentity>> {
    use std::sync::{Mutex, OnceLock};
    type Cache = BTreeMap<(String, String), BTreeMap<String, FileIdentity>>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let key = (sha256_hex_file(archive)?, expected_root.to_owned());
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Some(hit) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
    {
        return Ok(hit.clone());
    }
    let extracted = extract(archive, expected_root)?;
    let inventory = file_inventory(&extracted.path().join(expected_root))?;
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, inventory.clone());
    Ok(inventory)
}

fn index_row_path(name: &str) -> String {
    let path = crate::local_registry::sparse_index_file(Path::new("registry/index"), name);
    path.to_str()
        .expect("sparse index layout is ASCII")
        .replace('\\', "/")
}

/// Served archive checksum per selected crate, taken from the retained records.
fn served_archive_checksums(ctx: &Scope<'_>) -> Result<BTreeMap<String, String>> {
    let ordered = ctx.ordered()?;
    let archives = parr(ctx.provenance()?, "/archives")?;
    if archives.len() != ordered.len() {
        bail!("archive inventory does not cover the release graph");
    }
    ordered
        .iter()
        .zip(archives)
        .map(|(name, archive)| {
            if pstr(archive, "/name")? != name {
                bail!("archive inventory does not cover the release graph");
            }
            Ok((
                name.clone(),
                pstr(pointer_value(archive, "/served")?, "/sha256")?.to_owned(),
            ))
        })
        .collect()
}

/// One journal entry with its intent, completion and raw channels verified.
struct CommandEvidence {
    intent: Value,
    completion: Value,
    completion_sha256: String,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Text is usable only when it round-trips to the journal's native units.
fn native_text(value: &Value) -> Result<&str> {
    let text = pstr(value, "/display")?;
    if *value != serde_json::to_value(NativeString::from_os(OsStr::new(text)))? {
        bail!("journaled display text disagrees with the recorded native units");
    }
    Ok(text)
}

impl CommandEvidence {
    fn load(ctx: &Scope<'_>, journal: &str, slot: usize, expected_name: &str) -> Result<Self> {
        let directory = journal_entry(ctx.root, journal, slot)?;
        let intent_path = directory.join("intent.json");
        let completion_path = directory.join("completion.json");
        let intent_bytes =
            fs::read(&intent_path).with_context(|| format!("reading {}", intent_path.display()))?;
        let intent: Value = serde_json::from_slice(&intent_bytes)
            .with_context(|| format!("parsing {}", intent_path.display()))?;
        let completion_bytes = fs::read(&completion_path)
            .with_context(|| format!("reading {}", completion_path.display()))?;
        let completion: Value = serde_json::from_slice(&completion_bytes)
            .with_context(|| format!("parsing {}", completion_path.display()))?;
        for record in [&intent, &completion] {
            if pointer_value(record, "/id")?.as_u64() != Some(slot as u64) {
                bail!("{journal} command {slot} has a different journal ID");
            }
        }
        if pstr(&intent, "/state")? != "intent_recorded" {
            bail!("{journal} command {slot} intent is not an intent record");
        }
        if pstr(&intent, "/request/name")? != expected_name {
            bail!(
                "{journal} command {slot} recorded `{}`, expected `{expected_name}`",
                pstr(&intent, "/request/name")?
            );
        }
        ctx.source()?.matches_source_record(
            pointer_value(&intent, "/source")?,
            &format!("{journal} command {slot}"),
        )?;
        if pstr(&completion, "/state")? != "observation_recorded" {
            bail!("{journal} command {slot} has no completion observation");
        }
        if !pointer_value(&completion, "/observed_failure")?.is_null() {
            bail!("{journal} command {slot} recorded a capture or recording failure");
        }
        let intent_sha = sha256(&intent_bytes);
        if pstr(&completion, "/intent_sha256")? != intent_sha {
            bail!("{journal} command {slot} completion does not bind its retained intent");
        }
        let read_channel = |channel: &str| -> Result<Vec<u8>> {
            let file = format!("{channel}.bin");
            let path = directory.join(&file);
            let bytes = fs::read(&path).with_context(|| format!("missing {journal} {file}"))?;
            let record = pointer_value(&completion, &format!("/{channel}"))?;
            if pstr(record, "/path")? != format!("commands/{slot:08}/{file}") {
                bail!("{journal} command {slot} records a different {channel} path");
            }
            if pbool(record, "/capture_limit_exceeded")? || pbool(record, "/truncated_by_journal")?
            {
                bail!("{journal} command {slot} retained incomplete {channel}");
            }
            for length in ["/observed_bytes", "/retained_bytes"] {
                if pointer_value(record, length)?.as_u64() != Some(bytes.len() as u64) {
                    bail!("{journal} command {slot} records a different {channel} {length}");
                }
            }
            if pstr(record, "/sha256")? != sha256(&bytes) {
                bail!("{journal} command {slot} {channel} changed after it was retained");
            }
            Ok(bytes)
        };
        Ok(Self {
            stdout: read_channel("stdout")?,
            stderr: read_channel("stderr")?,
            completion_sha256: sha256(&completion_bytes),
            intent,
            completion,
        })
    }

    fn into_operation(self, journal: &str) -> Result<WholeRunOperation> {
        let code = i32::try_from(self.exit_code()?).context("unexpected process exit code")?;
        Ok(WholeRunOperation {
            journal: journal.to_owned(),
            name: pstr(&self.intent, "/request/name")?.to_owned(),
            intent_sha256: self.intent_sha256()?.to_owned(),
            completion_sha256: self.completion_sha256,
            exit_code: Some(code),
            success: code == 0,
            stdout: channel_digest(&self.stdout),
            stderr: channel_digest(&self.stderr),
        })
    }

    fn intent_sha256(&self) -> Result<&str> {
        pstr(&self.completion, "/intent_sha256")
    }

    fn exit_code(&self) -> Result<i64> {
        pointer_value(&self.completion, "/natural_status/code")?
            .as_i64()
            .context("journal completion has no portable exit code")
    }

    fn arguments(&self) -> Result<Vec<String>> {
        parr(&self.intent, "/request/arguments")?
            .iter()
            .map(|argument| {
                native_text(argument)
                    .map(str::to_owned)
                    .context("journaled argument is not representable as text")
            })
            .collect()
    }

    fn program(&self) -> Result<&str> {
        native_text(pointer_value(&self.intent, "/request/program")?)
    }

    fn cwd(&self) -> Result<&Path> {
        native_text(pointer_value(&self.intent, "/request/cwd")?).map(Path::new)
    }
}

/// Enumerate one journal's command slots, refusing gaps, extras and surprises.
/// `journal` is the journal directory relative to the evidence root; the starter
/// journey owns the root-level `commands` directory.
fn journal_entry(root: &Path, journal: &str, slot: usize) -> Result<std::path::PathBuf> {
    let label = if journal.is_empty() {
        "starter journey"
    } else {
        journal
    };
    let commands = root.join(journal).join("commands");
    let metadata = fs::symlink_metadata(&commands)
        .with_context(|| format!("missing {label} journal at {}", commands.display()))?;
    if !metadata.file_type().is_dir() {
        bail!("{label} journal is not a directory");
    }
    let mut entries = fs::read_dir(&commands)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    let expected = if journal.is_empty() {
        STARTER_PLAN.len()
    } else {
        1
    };
    if entries.len() != expected {
        bail!(
            "{label} journal contains {} entries, expected {expected}",
            entries.len()
        );
    }
    let directory = entries
        .get(slot.saturating_sub(1))
        .with_context(|| format!("{label} journal is missing command {slot}"))?;
    let name = directory.file_name().and_then(|name| name.to_str());
    if name != Some(format!("{slot:08}").as_str()) {
        bail!("{label} journal slot {slot} is not its planned entry");
    }
    if !fs::symlink_metadata(directory)?.file_type().is_dir() {
        bail!("{label} journal slot {slot} is not a directory");
    }
    let files: BTreeSet<String> = fs::read_dir(directory)?
        .map(|entry| {
            entry?
                .file_name()
                .into_string()
                .map_err(|_| std::io::Error::other("non-UTF-8 journal file name"))
        })
        .collect::<std::io::Result<_>>()?;
    let expected: BTreeSet<String> = ["completion.json", "intent.json", "stderr.bin", "stdout.bin"]
        .map(str::to_owned)
        .into();
    if files != expected {
        bail!("{label} journal slot {slot} has unexpected or missing files");
    }
    Ok(directory.clone())
}

// ---------------------------------------------------------------------------
// Predicate 4: journaled Cargo installation
// ---------------------------------------------------------------------------

fn journaled_cargo_install(ctx: &Scope<'_>) -> Result<Vec<String>> {
    let version = ctx.version;
    let install_root = ctx
        .install_root()
        .context("install root crate is not recorded")?;
    let mut evidence = vec![PROVENANCE_RECEIPT.to_string()];
    let verified = read_json(&ctx.root.join("install/verified-build.json"))
        .context("missing verified install build report")?;
    evidence.push("install/verified-build.json".to_string());
    ctx.source()?
        .matches_source_record(pointer_value(&verified, "/source")?, "install build report")?;
    let step = CommandEvidence::load(ctx, "install", 1, "cargo-install-cli")?;
    if step.exit_code()? != 0 {
        bail!("journaled cargo install did not exit zero");
    }
    let arguments = step.arguments()?;
    for required in [
        "install",
        "--locked",
        "--message-format=json",
        "--registry",
        "--bin",
    ] {
        if !arguments.iter().any(|argument| argument == required) {
            bail!("journaled cargo install argv is missing `{required}`");
        }
    }
    if !argument_pairs(&arguments, "--registry")?.contains(&crate::local_registry::REGISTRY_NAME) {
        bail!("journaled cargo install did not select the isolated registry");
    }
    if !argument_pairs(&arguments, "--version")?.contains(&version) {
        bail!("journaled cargo install requested a different version");
    }
    let bin = pstr(
        pointer_value(&verified, "/binary_artifact")?,
        "/target/name",
    )?;
    if !argument_pairs(&arguments, "--bin")?.contains(&bin) {
        bail!("journaled cargo install did not request the verified binary target");
    }
    if step.intent_sha256()? != pstr(&verified, "/intent_sha256")? {
        bail!("verified install build report does not bind the retained install intent");
    }
    if sha256(&step.stdout) != pstr(&verified, "/stdout_sha256")? {
        bail!("retained install stdout no longer matches the verified build report");
    }
    let metadata = fs::read(ctx.root.join("install-lock/metadata.json"))
        .context("missing locked metadata projection")?;
    if pstr(&verified, "/locked_metadata_sha256")? != sha256(&metadata) {
        bail!("install build report does not bind the verified locked resolution");
    }
    let expected = install_archives(ctx, install_root)?.checksums;
    if pstr_and_map(&verified, "/verified_package_archives")? != expected {
        bail!("install build report compiled different package bytes than the registry serves");
    }
    let build = crate::local_registry::parse_compiler_output(
        &step.stdout,
        &serde_json::from_slice(&metadata).context("reading locked install metadata")?,
        ctx.install_index()?,
        install_root,
        version,
        bin,
        |name, relative, _| {
            let checksum = expected
                .get(name)
                .with_context(|| format!("unexpected compiler input package {name}"))?;
            let path = format!("registry/crates/{name}/{version}/download");
            plain_relative(&path)?;
            let archive = ctx.root.join(path);
            if sha256_hex_file(&archive)? != *checksum {
                bail!("served compiler input changed for {name}");
            }
            let members = archive_inventory(&archive, &format!("{name}-{version}"))?;
            let member = relative
                .to_str()
                .context("non-UTF-8 Cargo target path")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            if !members.contains_key(&member) {
                bail!("compiler target {member} missing from the served archive for {name}");
            }
            Ok(())
        },
    )?;
    if build.manifests.keys().ne(expected.keys()) {
        bail!("compiler output omits a required CLI input");
    }
    if &build.root != pointer_value(&verified, "/binary_artifact")? {
        bail!("install build report records a different binary compiler artifact");
    }
    if pointer_value(&verified, "/compiler_units")?.as_u64() != Some(u64::try_from(build.units)?) {
        bail!("install build report records a different compiler unit count");
    }
    evidence.push("install/commands/00000001/intent.json".to_string());
    evidence.push("install/commands/00000001/completion.json".to_string());
    evidence.push("install/commands/00000001/stdout.bin".to_string());
    evidence.push("install/cargo-tracking.json".to_string());
    let tracking: Value = read_json(&ctx.root.join("install/cargo-tracking.json"))?;
    let installs = tracking
        .pointer("/installs")
        .and_then(Value::as_object)
        .context("Cargo install tracking record has no installs")?;
    let key = format!("{install_root} {version} ({})", ctx.install_index()?);
    if installs.len() != 1 {
        bail!("Cargo install tracking records more than one installation");
    }
    let record = installs
        .get(&key)
        .context("Cargo install tracking names a different package identity")?;
    if pstr(&verified, "/installed_package")? != key {
        bail!("verified install build report does not bind the tracking identity");
    }
    let entry = verified
        .pointer("/tracking")
        .context("verified install build report has no tracking record")?;
    if entry != record {
        bail!("tracking record changed after the install build report was written");
    }
    let expected_bin = format!("{bin}{}", std::env::consts::EXE_SUFFIX);
    let bins = strings_at(record, "/bins")?;
    if bins != [expected_bin] || pstr(record, "/profile")? != "release" {
        bail!("Cargo install tracking does not describe this release binary");
    }
    if pstr(record, "/version_req")? != format!("={version}") {
        bail!("Cargo install tracking does not pin the selected version");
    }
    Ok(evidence)
}

fn pstr_and_map(value: &Value, pointer: &str) -> Result<BTreeMap<String, String>> {
    pointer_value(value, pointer)?
        .as_object()
        .with_context(|| format!("retained field {pointer} must be an object"))?
        .iter()
        .map(|(name, checksum)| {
            Ok((
                name.clone(),
                checksum
                    .as_str()
                    .with_context(|| format!("{pointer} entry for {name} is not a string"))?
                    .to_owned(),
            ))
        })
        .collect()
}

/// Values following each occurrence of `flag` in a journaled argv.
fn argument_pairs<'a>(arguments: &'a [String], flag: &str) -> Result<Vec<&'a str>> {
    let mut values = Vec::new();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        if argument == flag {
            values.push(
                rest.next()
                    .with_context(|| format!("argv `{flag}` has no value"))?
                    .as_str(),
            );
        }
    }
    if values.is_empty() {
        bail!("argv never supplies `{flag}`");
    }
    Ok(values)
}

// ---------------------------------------------------------------------------
// Predicate 5: compiler-produced image equals the installed image
// ---------------------------------------------------------------------------

fn compiler_image_matches_installed(ctx: &Scope<'_>) -> Result<Vec<String>> {
    let provenance = ctx.provenance()?;
    let verified = read_json(&ctx.root.join("install/verified-build.json"))
        .context("missing verified install build report")?;
    let evidence = vec![
        "install/verified-build.json".to_string(),
        "install/compiler-image.bin".to_string(),
    ];
    let retained = pointer_value(&verified, "/retained")?;
    verify_artifact(ctx.root, retained, "install/compiler-image.bin")?;
    let retained_sha = pstr(retained, "/sha256")?;
    let retained_bytes = pointer_value(retained, "/bytes")?
        .as_u64()
        .context("retained compiler image has no byte count")?;
    let installed = pointer_value(&verified, "/installed")?;
    if pstr(installed, "/sha256")? != retained_sha {
        bail!("installed CLI bytes differ from the retained compiler image");
    }
    if pointer_value(installed, "/size_bytes")?.as_u64() != Some(retained_bytes) {
        bail!("installed CLI length differs from the retained compiler image");
    }
    let observed = pbool(
        provenance,
        "/installed_image_observation/matched_after_init_exit_zero",
    )?;
    if !observed {
        bail!("installed CLI bytes were not re-observed after a zero-status init");
    }
    let observation = pointer_value(provenance, "/installed_image_observation/observed_image")?;
    if pstr(observation, "/sha256")? != retained_sha
        || pointer_value(observation, "/size_bytes")?.as_u64() != Some(retained_bytes)
    {
        bail!("install-time CLI observation disagrees with the retained compiler image");
    }
    let target = pointer_value(&verified, "/binary_artifact/target")?;
    if pstr(target, "/kind/0")? != "bin" {
        bail!("compiler artifact is not the installed binary target");
    }
    let bin = pstr(target, "/name")?;
    let relative = pstr(
        provenance,
        "/installed_image_observation/install_root_relative_path",
    )?;
    if relative != format!("bin/{bin}{}", std::env::consts::EXE_SUFFIX) {
        bail!("observed install path is not the recorded binary basename");
    }
    let reported = Path::new(pstr(&verified, "/binary_artifact/executable")?);
    let image_path = Path::new(pstr(&verified, "/matching_deps_image")?);
    let deps = image_path
        .parent()
        .context("missing compiler image parent")?;
    if !image_path.is_absolute()
        || deps.file_name() != Some(OsStr::new("deps"))
        || image_path.extension() != reported.extension()
    {
        bail!("matching compiler image is not a retained dependency image");
    }
    if !same_recorded_directory(
        deps.parent()
            .context("missing compiler release directory")?,
        reported
            .parent()
            .context("missing reported release directory")?,
    ) {
        bail!("reported executable and matching image have different release directories");
    }
    let stem = image_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .context("matching compiler image has no file stem")?;
    let suffix = stem
        .strip_prefix(bin)
        .and_then(|suffix| suffix.strip_prefix('-'))
        .context("matching compiler image has an unexpected name")?;
    if suffix.len() != 16 || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("matching compiler image has an unexpected metadata hash");
    }
    Ok(evidence)
}

// ---------------------------------------------------------------------------
// Predicate 6: installed CLI execution and outside-checkout starter execution
// ---------------------------------------------------------------------------

// A live Windows command can use the verified plain spelling of a canonical
// directory. The temporary trees are gone when the receipt is re-read.
fn same_recorded_directory(expected: &Path, cwd: &Path) -> bool {
    if expected == cwd {
        return true;
    }
    #[cfg(windows)]
    if let Some(candidate) = expected
        .to_str()
        .and_then(crate::local_release_command::plain_windows_candidate)
    {
        return candidate == cwd
            && candidate.components().all(|part| {
                part.as_os_str()
                    .to_str()
                    .is_some_and(|text| !text.ends_with(['.', ' ']))
            });
    }
    false
}

fn installed_cli_and_starter_execution(ctx: &Scope<'_>) -> Result<Vec<String>> {
    let provenance = ctx.provenance()?;
    let version = ctx.version;
    let ordered = ctx.ordered()?;
    let install_root = ctx
        .install_root()
        .context("install root crate is not recorded")?;
    let bin = pstr(
        provenance,
        "/installed_image_observation/install_root_relative_path",
    )?
    .strip_prefix("bin/")
    .context("installed CLI path is not under bin")?;
    let mut evidence = vec![PROVENANCE_RECEIPT.to_string()];

    let install = CommandEvidence::load(ctx, "install", 1, "cargo-install-cli")?;
    if install.exit_code()? != 0 {
        bail!("whole-run receipt requires a successful CLI installation");
    }
    let cargo = install.program()?.to_owned();
    let install_arguments = install.arguments()?;
    let roots = argument_pairs(&install_arguments, "--root")?;
    let [root] = roots.as_slice() else {
        bail!("cargo install must supply exactly one --root");
    };
    let root = Path::new(root);
    let init = CommandEvidence::load(ctx, "init", 1, "installed-cli-init")?;
    if init.exit_code()? != 0 {
        bail!("installed CLI did not exit zero while generating the starter");
    }
    if !root.is_absolute()
        || Path::new(bin).file_name() != Some(OsStr::new(bin))
        || Path::new(init.program()?) != root.join("bin").join(bin)
    {
        bail!("init was not executed from the installed binary path");
    }
    let init_arguments = init.arguments()?;
    let [action, project_name, flag, parent] = init_arguments.as_slice() else {
        bail!("init argv does not match the installed CLI plan");
    };
    if action != "init"
        || flag != "--output"
        || !Path::new(parent).is_absolute()
        || Path::new(project_name).file_name() != Some(OsStr::new(project_name))
    {
        bail!("init argv is not the recorded installed-CLI invocation");
    }
    if !same_recorded_directory(Path::new(parent), init.cwd()?) {
        bail!("init working directory is not the recorded starter parent");
    }
    let project = Path::new(parent).join(project_name);
    evidence.push("init/commands/00000001/intent.json".to_string());
    evidence.push("init/commands/00000001/completion.json".to_string());

    let effective = fs::read(ctx.root.join("starter-inputs/effective-Cargo.toml"))
        .context("missing retained effective starter manifest")?;
    let manifest = std::str::from_utf8(&effective).context("starter manifest is not UTF-8")?;
    starter_manifest_is_isolated(manifest, &ordered, version)?;
    evidence.push("starter-inputs/effective-Cargo.toml".to_string());

    // Install and init each own a one-command journal. The three starter
    // commands use slots 1..=3 at the evidence root.
    let mut operations = vec![
        install.into_operation("install")?,
        init.into_operation("init")?,
    ];
    evidence.push("install/commands/00000001/completion.json".to_owned());
    let mut commands = Vec::with_capacity(STARTER_PLAN.len());
    for (slot, (name, expected_args)) in STARTER_PLAN.into_iter().enumerate() {
        let step = CommandEvidence::load(ctx, "", slot + 1, name)?;
        let code = step.exit_code()?;
        if code
            != if name == "starter-parse-invalid" {
                1
            } else {
                0
            }
        {
            bail!("starter command `{name}` exited {code}");
        }
        if step.program()? != cargo {
            bail!("starter command `{name}` used a different Cargo program");
        }
        if !same_recorded_directory(&project, step.cwd()?) {
            bail!("starter command `{name}` used a different working directory");
        }
        let arguments = step.arguments()?;
        if arguments != expected_args {
            bail!("starter command `{name}` arguments do not match the plan");
        }
        commands.push(CapturedCommand {
            name: name.to_owned(),
            argv: std::iter::once(cargo.clone()).chain(arguments).collect(),
            exit_code: i32::try_from(code)?,
            stdout: std::str::from_utf8(&step.stdout)
                .context("starter stdout is not UTF-8")?
                .to_owned(),
            stderr: std::str::from_utf8(&step.stderr)
                .context("starter stderr is not UTF-8")?
                .to_owned(),
        });
        operations.push(step.into_operation("starter")?);
        evidence.push(format!("commands/{:08}/completion.json", slot + 1));
    }
    verify_whole_run_operations(ctx.root, operations)?;
    evidence.push("whole-run-receipt.json".to_owned());
    crate::local_release_receipt::validate_starter_proof(&commands)?;

    let resolution = read_json(&ctx.root.join("starter-resolution/verified.json"))
        .context("missing verified starter resolution")?;
    let resolution_step =
        CommandEvidence::load(ctx, "starter-resolution", 1, "starter-locked-metadata")?;
    if resolution_step.exit_code()? != 0 {
        bail!("starter resolution did not exit zero");
    }
    if resolution_step.program()? != cargo {
        bail!("starter resolution used a different Cargo program");
    }
    if !same_recorded_directory(&project, resolution_step.cwd()?) {
        bail!("starter resolution used a different working directory");
    }
    if resolution_step.arguments()? != ["metadata", "--locked", "--format-version", "1"] {
        bail!("starter resolution arguments do not match the locked metadata plan");
    }
    if resolution_step.intent_sha256()? != pstr(&resolution, "/intent_sha256")? {
        bail!("starter resolution does not bind the retained journal intent");
    }
    if pstr(&resolution, "/metadata_sha256")? != sha256(&resolution_step.stdout) {
        bail!("starter metadata does not match journaled stdout");
    }
    ctx.source()?
        .matches_source_record(pointer_value(&resolution, "/source")?, "starter resolution")?;
    if pstr(&resolution, "/registry")? != ctx.install_index()?
        || pstr(&resolution, "/installed_cli")? != install_root
    {
        bail!("starter resolution names a different registry or installed CLI");
    }
    let lock_digest = pstr(&resolution, "/lock_sha256")?;
    let retained_lock = ctx
        .root
        .join(format!("starter-inputs/lock-{lock_digest}.lock"));
    if sha256(
        &fs::read(&retained_lock).with_context(|| {
            format!("missing retained starter lock {}", retained_lock.display())
        })?,
    ) != lock_digest
    {
        bail!("retained starter lock does not match its recorded digest");
    }
    if pstr(&resolution, "/manifest_sha256")? != sha256(&effective) {
        bail!("starter resolution does not bind the retained effective manifest");
    }
    let expected = served_archive_checksums(ctx)?;
    let resolved = pstr_and_map(&resolution, "/verified_package_archives")?;
    let mut expected_dependencies = expected.clone();
    expected_dependencies.remove(install_root);
    if resolved != expected_dependencies {
        bail!("starter resolution did not verify every selected dependency archive");
    }
    let (package_name, project_version) = starter_project_identity(manifest)?;
    if *project_name != package_name {
        bail!("starter manifest name disagrees with the installed init request");
    }
    let lock_text = fs::read_to_string(&retained_lock)?;
    verify_lock_rows(
        &lock_text,
        &package_name,
        &project_version,
        version,
        ctx.install_index()?,
        &expected_dependencies,
        &BTreeSet::new(),
    )?;
    // Third-party rows may legitimately come from crates.io; the selected
    // release rows must never do so.
    let lock: Lock = toml::from_str(&lock_text)?;
    for row in &lock.package {
        if expected_dependencies.contains_key(&row.name)
            && row.source.as_deref() != Some(ctx.install_index()?)
        {
            bail!(
                "starter lock resolves {} outside the isolated registry",
                row.name
            );
        }
    }
    evidence.push("starter-resolution/verified.json".to_string());
    evidence.push(format!("starter-inputs/lock-{lock_digest}.lock"));
    Ok(evidence)
}

/// Reject any dependency that could resolve from the source checkout instead of
/// the served registry.
fn starter_manifest_is_isolated(manifest: &str, ordered: &[String], version: &str) -> Result<()> {
    const TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    let value: toml::Value = manifest
        .parse()
        .context("parsing retained effective starter manifest")?;
    let table = value
        .as_table()
        .context("starter manifest root is not a table")?;
    // The generated starter has an empty [workspace] to opt out of any
    // ancestor checkout. Members and inherited workspace settings stay out.
    if table.get("workspace").is_some_and(|entry| {
        !entry
            .as_table()
            .is_some_and(|workspace| workspace.is_empty())
    }) || table
        .get("package")
        .and_then(|package| package.get("workspace"))
        .is_some()
    {
        bail!("effective starter manifest inherits or configures a workspace");
    }
    for forbidden in ["patch", "replace"] {
        if table.contains_key(forbidden) {
            bail!("effective starter manifest keeps a `[{forbidden}]` override");
        }
    }
    let check = |dependencies: &toml::map::Map<String, toml::Value>| -> Result<()> {
        for (name, spec) in dependencies {
            if let Some(requirement) = spec.as_str() {
                if ordered.contains(name) {
                    bail!("starter dependency `{name}` lacks an isolated registry pin");
                }
                semver::VersionReq::parse(requirement)
                    .with_context(|| format!("invalid version requirement for `{name}`"))?;
                continue;
            }
            let spec = spec
                .as_table()
                .with_context(|| format!("starter dependency `{name}` is not a table"))?;
            if spec.contains_key("path") {
                bail!("starter dependency `{name}` still resolves from a source-checkout path");
            }
            if spec.contains_key("git") {
                bail!("starter dependency `{name}` resolves from Git");
            }
            if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                bail!("starter dependency `{name}` inherits a workspace");
            }
            let actual = spec
                .get("package")
                .and_then(toml::Value::as_str)
                .unwrap_or(name);
            if !ordered.iter().any(|crate_name| crate_name == actual) {
                continue;
            }
            if spec.get("version").and_then(toml::Value::as_str) != Some(&format!("={version}")) {
                bail!("starter dependency `{name}` is not pinned to the selected version");
            }
            if spec.get("registry").and_then(toml::Value::as_str)
                != Some(crate::local_registry::REGISTRY_NAME)
            {
                bail!("starter dependency `{name}` is not pinned to the isolated registry");
            }
        }
        Ok(())
    };
    for name in TABLES {
        if let Some(dependencies) = table.get(name).and_then(toml::Value::as_table) {
            check(dependencies)?;
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for (target, entries) in targets {
            let entries = entries
                .as_table()
                .with_context(|| format!("starter target `{target}` is not a table"))?;
            for name in TABLES {
                if let Some(dependencies) = entries.get(name).and_then(toml::Value::as_table) {
                    check(dependencies)?;
                }
            }
        }
    }
    Ok(())
}

/// `[package]` name and version of the generated starter project.
fn starter_project_identity(manifest: &str) -> Result<(String, String)> {
    let value: toml::Value = manifest
        .parse()
        .context("parsing retained effective starter manifest")?;
    let package = value
        .get("package")
        .and_then(toml::Value::as_table)
        .context("effective starter manifest has no [package]")?;
    let field = |name: &str| {
        package
            .get(name)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .with_context(|| format!("effective starter manifest has no package.{name}"))
    };
    Ok((field("name")?, field("version")?))
}

// ---------------------------------------------------------------------------
// Predicate 7: the aggregate is computed from the above, not declared
// ---------------------------------------------------------------------------

fn aggregate_receipt_derived(
    ctx: &Scope<'_>,
    raw: &[Predicate],
    phase: Phase,
) -> Result<Vec<String>> {
    let provenance = ctx.provenance()?;
    let mut evidence = vec![PROVENANCE_RECEIPT.to_string()];
    let ids: BTreeSet<&str> = raw.iter().map(|predicate| predicate.id.as_str()).collect();
    if ids.len() != raw.len() || raw.len() + 1 != REQUIRED.len() {
        bail!("qualification did not evaluate every required predicate exactly once");
    }
    if raw.iter().any(|predicate| predicate.id == AGGREGATE) {
        bail!("aggregate predicate was evaluated before its inputs");
    }
    // The report must account for the complete input set, even when every
    // file on disk still exists. A recorded path can satisfy only one role.
    let resolution = read_json(&ctx.root.join("starter-resolution/verified.json"))?;
    let digest = pstr(&resolution, "/lock_sha256")?;
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("invalid starter lock digest in the resolution report");
    }
    let lock_path = format!("starter-inputs/lock-{digest}.lock");
    let starter = starter_journal_paths();
    let mut seen = BTreeSet::new();
    for (pointer, expected) in [
        (
            "/install_lock_artifacts",
            vec![
                "install-lock/original.Cargo.lock",
                "install-lock/served.Cargo.lock",
                "install-lock/commands/00000001/intent.json",
                "install-lock/commands/00000001/stdout.bin",
                "install-lock/commands/00000001/stderr.bin",
                "install-lock/commands/00000001/completion.json",
                "install-lock/metadata.json",
                "install-lock/verified.json",
            ],
        ),
        (
            "/install_build_artifacts",
            vec![
                "install/compiler-image.bin",
                "install/verified-build.json",
                "install/cargo-tracking.json",
                "install/commands/00000001/intent.json",
                "install/commands/00000001/stdout.bin",
                "install/commands/00000001/stderr.bin",
                "install/commands/00000001/completion.json",
            ],
        ),
        (
            "/starter_resolution_artifacts",
            vec![
                "starter-resolution/verified.json",
                "starter-inputs/effective-Cargo.toml",
                lock_path.as_str(),
                "starter-resolution/commands/00000001/intent.json",
                "starter-resolution/commands/00000001/stdout.bin",
                "starter-resolution/commands/00000001/stderr.bin",
                "starter-resolution/commands/00000001/completion.json",
            ],
        ),
        (
            "/starter_journal_artifacts",
            starter.iter().map(String::as_str).collect(),
        ),
    ] {
        let mut missing = expected.into_iter().collect::<BTreeSet<_>>();
        for artifact in parr(provenance, pointer)? {
            let path = pstr(artifact, "/path")?;
            if !seen.insert(path) || !missing.remove(path) {
                bail!("{pointer} contains an unexpected or duplicate path: {path}");
            }
            verify_artifact(ctx.root, artifact, path)?;
            evidence.push(path.to_owned());
        }
        if let Some(path) = missing.first() {
            bail!("{pointer} omits required evidence: {path}");
        }
    }
    if pstrs_at(provenance, "/starter_journal_artifacts")? != starter {
        bail!("retained starter journal inventory does not match the journey plan");
    }
    let raw_all = raw.iter().all(|predicate| predicate.derived);
    let declared = pbool(provenance, "/package_first_qualified")?;
    // The first derivation precedes both writes. On every subsequent read
    // the checkpoint and its standalone qualification must be the same record.
    let copy = ctx.root.join(QUALIFICATION_FILE);
    let status = pstr(provenance, "/harness_status")?;
    if pstr(provenance, "/stage")? != "qualification"
        || !pointer_value(provenance, "/error")?.is_null()
    {
        bail!("release harness did not reach qualification without error");
    }
    match phase {
        Phase::BeforeWrite => {
            if declared {
                bail!("receipt declares package-first qualification without a computed aggregate");
            }
            if status != "in_progress"
                || provenance.get("qualification").is_some()
                || copy.try_exists()?
            {
                bail!("initial qualification requires a fresh, in-progress checkpoint");
            }
        }
        Phase::Retained => {
            if !matches!(
                (status, declared),
                ("in_progress", _)
                    | ("completed_qualified", true)
                    | ("completed_unqualified", false)
            ) {
                bail!("release harness status contradicts the retained qualification");
            }
            let stored = pointer_value(provenance, "/qualification")?;
            let metadata =
                fs::symlink_metadata(&copy).context("missing standalone qualification")?;
            if !metadata.is_file() || metadata.len() > ARTIFACT_LIMIT {
                bail!("invalid standalone qualification file");
            }
            let standalone: Value = read_json(&copy)?;
            if &standalone != stored {
                bail!("standalone qualification differs from the retained aggregate");
            }
            let stored: Qualification = serde_json::from_value(standalone)
                .context("retained qualification block is not a qualification record")?;
            if !stored.well_formed() || !stored.derived(AGGREGATE) {
                bail!("retained aggregate requires a complete, consistent qualification");
            }
            if stored.selected_version != ctx.version {
                bail!("retained aggregate was computed for a different selected version");
            }
            for predicate in raw {
                let recorded = stored
                    .predicate(&predicate.id)
                    .with_context(|| format!("retained aggregate omits `{}`", predicate.id))?;
                if recorded.derived != predicate.derived {
                    bail!(
                        "retained aggregate disagrees with current evidence for `{}`",
                        predicate.id
                    );
                }
            }
            if stored.package_first_qualified != raw_all || declared != raw_all {
                bail!("retained aggregate is not the value these predicates compute");
            }
        }
    }
    Ok(evidence)
}

#[cfg(test)]
#[path = "local_release_predicates_tests.rs"]
mod tests;
