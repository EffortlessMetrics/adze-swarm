//! Durable source/archive/index evidence for the local release harness (#1065).
//!
//! Optional installed-image byte observations are not install-resolution,
//! compiler provenance, or immutable execution evidence. This record remains
//! unqualified even if the existing installed starter succeeds.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use tempfile::TempDir;

use crate::local_release_command::plain_canonical_path;

use super::{
    installed_image::{InstalledImage, receipt_path},
    sha256_hex_file,
};

#[path = "local_registry_install_build.rs"]
mod install_build;
pub(crate) use install_build::parse_compiler_output;
#[path = "local_registry_starter_resolution.rs"]
mod starter_resolution;

const RECEIPT: &str = "archive-provenance.json";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct Artifact {
    path: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
struct FileIdentity {
    bytes: u64,
    sha256: String,
    unix_mode: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct Gitlink {
    path: String,
    commit: String,
    disposition: &'static str,
}

#[derive(Debug, Serialize)]
struct Source {
    commit: String,
    tree: String,
    clean_tracked_and_untracked: bool,
    ignored_files: &'static str,
    gitlinks: Vec<Gitlink>,
    gitlinks_outside_selected_packages: bool,
    selected_package_roots: BTreeMap<String, String>,
    archive: Artifact,
    inventory: Artifact,
    checked_after_packaging: bool,
}

#[derive(Debug, Serialize)]
struct MemberChange {
    member: String,
    before_sha256: String,
    after_sha256: String,
    reason: &'static str,
}

#[derive(Debug, Serialize)]
struct Archive {
    name: String,
    version: String,
    state: &'static str,
    transformation: &'static str,
    inventory_scope: &'static str,
    original: Option<Artifact>,
    served: Option<Artifact>,
    original_manifest: Option<Artifact>,
    served_manifest: Option<Artifact>,
    original_members: Option<Artifact>,
    served_members: Option<Artifact>,
    changes: Vec<MemberChange>,
    cargo_metadata: Option<Artifact>,
    cargo_metadata_stderr: Option<Artifact>,
    cargo_metadata_exit_code: Option<i32>,
    sparse_index: Option<Artifact>,
    metadata_claim: &'static str,
    lock_claim: &'static str,
}

#[derive(Debug, Serialize)]
struct InstalledImageObservation {
    requested_package: String,
    requested_version: String,
    install_root_relative_path: String,
    observed_image: InstalledImage,
    matched_after_init_exit_zero: bool,
    scope: &'static str,
}

#[derive(Debug, Serialize)]
struct Receipt {
    schema_version: &'static str,
    kind: &'static str,
    package_first_qualified: bool,
    /// Last derivation over this evidence root. `None` before qualification.
    #[serde(skip_serializing_if = "Option::is_none")]
    qualification: Option<crate::local_release_predicates::Qualification>,
    harness_status: &'static str,
    stage: String,
    error: Option<String>,
    selected_version: String,
    release_graph_authority: &'static str,
    ordered_crates: Vec<String>,
    archive_preparation_complete: bool,
    /// Set after the verified registry view and fresh install home are ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    verified_install_index: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    install_lock_artifacts: Vec<Artifact>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    install_build_artifacts: Vec<Artifact>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    starter_resolution_artifacts: Vec<Artifact>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    starter_journal_artifacts: Vec<Artifact>,
    source: Option<Source>,
    archives: Vec<Archive>,
    #[serde(skip_serializing_if = "Option::is_none")]
    installed_image_observation: Option<InstalledImageObservation>,
    pending_claims: [&'static str; 5],
}

pub(super) struct Provenance {
    root: PathBuf,
    source_root: PathBuf,
    snapshot_inventory: BTreeMap<String, FileIdentity>,
    receipt: Receipt,
}

pub(super) struct PreparedArchive {
    pub extracted: TempDir,
    pub manifest_path: PathBuf,
    pub download: PathBuf,
    pub checksum: String,
    pub slot: usize,
    inventory: BTreeMap<String, FileIdentity>,
}

impl PreparedArchive {
    pub(super) fn verify_extraction(&self) -> Result<()> {
        let root = self
            .manifest_path
            .parent()
            .context("served manifest has no parent")?;
        if file_inventory(root)? != self.inventory {
            bail!("served extraction changed before metadata could be bound to its archive");
        }
        Ok(())
    }
}

impl Provenance {
    pub(super) fn create(
        source_root: &Path,
        artifacts_out: Option<&Path>,
        version: &str,
        ordered_crates: &[String],
    ) -> Result<Self> {
        // Compare canonical paths before choosing tool-facing spellings. A
        // descendant can require a verbatim prefix even if its parent does not.
        let source_root = fs::canonicalize(source_root).context("canonicalizing source root")?;
        let root = if let Some(requested) = artifacts_out {
            let absolute = if requested.is_absolute() {
                requested.to_path_buf()
            } else {
                std::env::current_dir()?.join(requested)
            };
            let parent =
                fs::canonicalize(absolute.parent().context("artifact path has no parent")?)
                    .context("artifact parent must already exist")?;
            let name = absolute
                .file_name()
                .context("artifact path has no directory name")?;
            let root = parent.join(name);
            if root.starts_with(&source_root) {
                bail!("release artifacts must be outside the source workspace");
            }
            fs::create_dir(&root)
                .context("artifact directory must be new and exclusively owned")?;
            root
        } else {
            let owned = tempfile::Builder::new()
                .prefix("adze-release-artifacts-")
                .tempdir()
                .context("creating persistent release artifact directory")?;
            let canonical = fs::canonicalize(owned.path())?;
            if canonical.starts_with(&source_root) {
                bail!("temporary release artifacts must be outside the source workspace");
            }
            // Retain the directory and use its canonical path below.
            let _ = owned.keep();
            canonical
        };
        let result = Self {
            root: plain_canonical_path(root),
            source_root: plain_canonical_path(source_root),
            snapshot_inventory: BTreeMap::new(),
            receipt: Receipt {
                schema_version: "3",
                kind: "local-release-archive-preparation",
                package_first_qualified: false,
                qualification: None,
                harness_status: "in_progress",
                stage: "source_preflight".into(),
                error: None,
                selected_version: version.into(),
                release_graph_authority: crate::release_graph::ARTIFACT_PATH,
                ordered_crates: ordered_crates.to_vec(),
                archive_preparation_complete: false,
                verified_install_index: None,
                install_lock_artifacts: Vec::new(),
                install_build_artifacts: Vec::new(),
                starter_resolution_artifacts: Vec::new(),
                starter_journal_artifacts: Vec::new(),
                source: None,
                archives: Vec::new(),
                installed_image_observation: None,
                pending_claims: [
                    "all third-party source inputs and build behavior beyond observed Cargo units",
                    "complete executed command, capture, toolchain and environment provenance",
                    "immutable execution custody beyond retained compiler and installed bytes",
                    "declared packaged target/test-source closure",
                    "same-source Linux/Windows package-first qualification",
                ],
            },
        };
        println!("persistent release artifacts: {}", result.root.display());
        result.checkpoint()?;
        Ok(result)
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn source_commit(&self) -> Result<&str> {
        Ok(&self
            .receipt
            .source
            .as_ref()
            .context("source not captured")?
            .commit)
    }

    pub(super) fn command_source(&self) -> Result<crate::local_release_command::SourceBinding> {
        let source = self
            .receipt
            .source
            .as_ref()
            .context("source not captured")?;
        Ok(crate::local_release_command::SourceBinding {
            source_commit: source.commit.clone(),
            source_tree: source.tree.clone(),
            selected_version: self.receipt.selected_version.clone(),
        })
    }

    pub(super) fn stage(&mut self, stage: impl Into<String>) -> Result<()> {
        self.receipt.stage = stage.into();
        self.checkpoint()
    }

    pub(super) fn failed(&mut self, error: &anyhow::Error) -> Result<()> {
        self.receipt.harness_status = "failed";
        self.receipt.package_first_qualified = false;
        self.receipt.error = Some(format!("{error:#}"));
        self.checkpoint()
    }

    pub(super) fn finished(&mut self) -> Result<()> {
        let qualified = self
            .receipt
            .qualification
            .as_ref()
            .is_some_and(|qualification| qualification.package_first_qualified);
        self.receipt.package_first_qualified = qualified;
        self.receipt.harness_status = if qualified {
            "completed_qualified"
        } else {
            "completed_unqualified"
        };
        self.checkpoint()
    }

    /// Derive every package-first predicate from the retained evidence and
    /// record the aggregate. The value is computed here, never declared.
    pub(super) fn qualify(&mut self) -> Result<crate::local_release_predicates::Qualification> {
        self.verify_archive_artifacts()?;
        self.stage("qualification")?;
        self.record_starter_journal()?;
        let graph = crate::release_graph::ordered_crate_names(&self.source_root)?;
        let qualification = crate::local_release_predicates::derive_initial(
            &self.root,
            Some(&graph),
            &self.receipt.selected_version,
        );
        self.write_json(
            crate::local_release_predicates::QUALIFICATION_FILE,
            &qualification,
        )?;
        self.receipt.package_first_qualified = qualification.package_first_qualified;
        self.receipt.qualification = Some(qualification.clone());
        self.checkpoint()?;
        Ok(qualification)
    }

    /// Anchor the starter journey journal to this receipt before deriving. The
    /// journal lives at the evidence root because `StarterInputs` owns that
    /// directory; recording its digests here makes the journey part of the
    /// retained record rather than only of its own journal.
    fn record_starter_journal(&mut self) -> Result<()> {
        let artifacts = crate::local_release_predicates::starter_journal_paths()
            .iter()
            .map(|path| self.artifact(&self.root.join(path)))
            .collect::<Result<Vec<_>>>()
            .context("retaining the starter journey journal")?;
        self.receipt.starter_journal_artifacts = artifacts;
        self.checkpoint()
    }

    /// Re-derive after the journey receipt was written. Any change since the
    /// recorded aggregate refuses completion instead of retaining a stale claim.
    pub(super) fn verify_qualification(&self) -> Result<()> {
        let recorded = self
            .receipt
            .qualification
            .as_ref()
            .context("release qualification was never derived")?;
        let retained = self
            .receipt
            .starter_journal_artifacts
            .iter()
            .map(|artifact| {
                self.artifact(&self.root.join(&artifact.path))
                    .map(|current| current == *artifact)
            })
            .collect::<Result<Vec<_>>>()
            .context("re-reading the retained starter journey journal")?;
        if retained.iter().any(|unchanged| !unchanged) {
            bail!("retained starter journey journal changed after qualification");
        }
        let graph = crate::release_graph::ordered_crate_names(&self.source_root)?;
        let current = crate::local_release_predicates::derive(
            &self.root,
            Some(&graph),
            &self.receipt.selected_version,
        );
        if !current.agrees_with(recorded) {
            bail!("retained release qualification no longer matches its evidence");
        }
        Ok(())
    }

    fn checkpoint(&self) -> Result<()> {
        let mut pending = tempfile::NamedTempFile::new_in(&self.root)
            .context("creating archive provenance checkpoint")?;
        serde_json::to_writer_pretty(&mut pending, &self.receipt)?;
        pending.write_all(b"\n")?;
        pending.as_file().sync_all()?;
        pending
            .persist(self.root.join(RECEIPT))
            .context("committing archive provenance checkpoint")?;
        Ok(())
    }

    fn artifact(&self, path: &Path) -> Result<Artifact> {
        Ok(Artifact {
            path: relative_name(path, &self.root)?,
            bytes: fs::metadata(path)?.len(),
            sha256: sha256_hex_file(path)?,
        })
    }

    fn write_json(&self, relative: &str, value: &impl Serialize) -> Result<Artifact> {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().context("missing artifact parent")?)?;
        let mut file = File::create(&path)?;
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        self.artifact(&path)
    }

    pub(super) fn snapshot(&mut self) -> Result<PathBuf> {
        let (commit, tree) = clean_source_identity(&self.source_root)?;
        self.stage("source_snapshot")?;
        let archive_path = self.root.join("source.tar");
        let archive_file =
            File::create(&archive_path).context("creating exported source archive")?;
        let status = Command::new("git")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args(["-c", "core.autocrlf=false", "-c", "core.eol=lf"])
            .args(["archive", "--format=tar"])
            .stdout(archive_file)
            .arg(&commit)
            .current_dir(&self.source_root)
            .status()
            .context("exporting exact source commit")?;
        if !status.success() {
            bail!("git archive failed with status {status}");
        }
        let snapshot = self.root.join("source");
        fs::create_dir(&snapshot)?;
        run_archive_helper("extract-source", &archive_path, Some(&snapshot), None)?;
        self.snapshot_inventory = file_inventory(&snapshot)?;
        let gitlinks = verify_export(
            &self.source_root,
            &tree,
            &snapshot,
            &self.snapshot_inventory,
        )?;
        let inventory = self.write_json("source-files.json", &self.snapshot_inventory)?;
        self.receipt.source = Some(Source {
            commit,
            tree,
            clean_tracked_and_untracked: true,
            ignored_files: "excluded by git archive; no working-tree files copied",
            gitlinks,
            gitlinks_outside_selected_packages: false,
            selected_package_roots: BTreeMap::new(),
            archive: self.artifact(&archive_path)?,
            inventory,
            checked_after_packaging: false,
        });
        self.checkpoint()?;
        Ok(snapshot)
    }

    pub(super) fn check_package_roots(
        &mut self,
        snapshot: &Path,
        package_roots: &BTreeMap<String, PathBuf>,
    ) -> Result<()> {
        let source = self
            .receipt
            .source
            .as_mut()
            .context("source not captured")?;
        source.gitlinks_outside_selected_packages = false;
        source.selected_package_roots.clear();
        let snapshot = fs::canonicalize(snapshot)?;
        for (name, root) in package_roots {
            let root = fs::canonicalize(root)?;
            let relative = root.strip_prefix(&snapshot).with_context(|| {
                format!("selected package `{name}` is outside the source snapshot")
            })?;
            for gitlink in &source.gitlinks {
                let path = Path::new(&gitlink.path);
                if path.starts_with(relative) || relative.starts_with(path) {
                    bail!(
                        "selected package `{name}` intersects unexported gitlink `{}`",
                        gitlink.path
                    );
                }
            }
            source
                .selected_package_roots
                .insert(name.clone(), path_text(relative)?);
        }
        source.gitlinks_outside_selected_packages = true;
        self.checkpoint()
    }

    pub(super) fn verify_source(&mut self, snapshot: &Path) -> Result<()> {
        let (commit, tree) = clean_source_identity(&self.source_root)?;
        let source = self
            .receipt
            .source
            .as_ref()
            .context("source not captured")?;
        if (commit.as_str(), tree.as_str()) != (source.commit.as_str(), source.tree.as_str()) {
            bail!("source commit/tree changed during archive preparation");
        }
        if file_inventory(snapshot)? != self.snapshot_inventory {
            bail!("owned source snapshot changed during archive preparation");
        }
        if self.artifact(&self.root.join(&source.archive.path))? != source.archive {
            bail!("preserved source archive changed during preparation");
        }
        self.receipt
            .source
            .as_mut()
            .expect("checked source")
            .checked_after_packaging = true;
        self.checkpoint()
    }

    pub(super) fn prepare_archive(
        &mut self,
        name: &str,
        version: &str,
        packaged: &Path,
        install_index: Option<&str>,
        transform: impl FnOnce(&Path, Option<&str>) -> Result<()>,
    ) -> Result<PreparedArchive> {
        let archive_root = format!("{name}-{version}");
        single_component(&archive_root)?;
        let slot = self.receipt.archives.len();
        self.receipt.archives.push(Archive {
            name: name.into(), version: version.into(), state: "preserving_original",
            transformation: "existing exact-version local-registry manifest rewrite; tar/gzip repack if changed",
            inventory_scope: "regular-file contents and Unix modes on Unix; container metadata is not compared",
            original: None, served: None, original_manifest: None, served_manifest: None,
            original_members: None, served_members: None, changes: Vec::new(),
            cargo_metadata: None, cargo_metadata_stderr: None,
            cargo_metadata_exit_code: None, sparse_index: None,
            metadata_claim: "not yet interpreted from the served manifest",
            lock_claim: "preserved archive contents only; no resolution or locked-install claim",
        });
        self.stage(format!("archive:{name}:preserve"))?;
        let original = self
            .root
            .join("original")
            .join(format!("{archive_root}.crate"));
        copy_new(packaged, &original)?;
        self.receipt.archives[slot].original = Some(self.artifact(&original)?);
        self.checkpoint()?;
        let before = extract_archive(&original, &archive_root)?;
        let before_root = before.path().join(&archive_root);
        let before_files = file_inventory(&before_root)?;
        let original_members = self.write_json(
            &format!("metadata/{archive_root}/original-files.json"),
            &before_files,
        )?;
        let original_manifest_path = self
            .root
            .join(format!("metadata/{archive_root}/Cargo.toml.original"));
        copy_new(&before_root.join("Cargo.toml"), &original_manifest_path)?;
        let original_manifest = self.artifact(&original_manifest_path)?;
        self.receipt.archives[slot].original_members = Some(original_members);
        self.receipt.archives[slot].original_manifest = Some(original_manifest);
        self.receipt.archives[slot].state = "transforming_copy";
        self.stage(format!("archive:{name}:transform"))?;
        let download = self
            .root
            .join("registry/crates")
            .join(name)
            .join(version)
            .join("download");
        copy_new(&original, &download)?;
        let lock = if let Some(index) = install_index {
            let finalized = self.receipt.archives[..slot]
                .iter()
                .map(|a| {
                    anyhow::ensure!(
                        a.state == "indexed_from_served_manifest" && a.version == version,
                        "dependency archive not finalized: {}",
                        a.name
                    );
                    Ok((
                        a.name.clone(),
                        a.served
                            .as_ref()
                            .context("missing finalized archive")?
                            .sha256
                            .clone(),
                    ))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            Some(super::install_lock::prepare(
                &fs::read_to_string(before_root.join("Cargo.lock"))
                    .context("reading original install root Cargo.lock")?,
                name,
                version,
                index,
                &self.receipt.ordered_crates,
                &finalized,
            )?)
        } else {
            None
        };
        transform(&download, lock.as_ref().map(|l| l.contents.as_str()))?;
        let extracted = extract_archive(&download, &archive_root)?;
        let served_root = extracted.path().join(&archive_root);
        let after_files = file_inventory(&served_root)?;
        if let Some(lock) = &lock {
            anyhow::ensure!(
                fs::read(served_root.join("Cargo.lock"))? == lock.contents.as_bytes(),
                "served CLI archive lacks the exact prepared lock"
            );
        }
        let changes = approved_changes(&before_files, &after_files, lock.is_some())?;
        let served_members = self.write_json(
            &format!("metadata/{archive_root}/served-files.json"),
            &after_files,
        )?;
        let served_manifest_path = self
            .root
            .join(format!("metadata/{archive_root}/Cargo.toml.served"));
        copy_new(&served_root.join("Cargo.toml"), &served_manifest_path)?;
        let served_manifest = self.artifact(&served_manifest_path)?;
        let served = self.artifact(&download)?;
        let checksum = served.sha256.clone();
        let record = &mut self.receipt.archives[slot];
        if lock.is_some() {
            record.transformation = "exact-version registry manifest and install-root lock prepared from finalized dependency archives";
            record.lock_claim = "prepared served lock bytes verified against finalized dependency archive identities";
        }
        record.served_members = Some(served_members);
        record.served_manifest = Some(served_manifest);
        record.served = Some(served);
        record.changes = changes;
        record.state = "transformed_members_verified";
        self.checkpoint()?;
        self.verify_archive_artifacts()?;
        Ok(PreparedArchive {
            manifest_path: served_root.join("Cargo.toml"),
            extracted,
            download,
            checksum,
            slot,
            inventory: after_files,
        })
    }

    pub(super) fn record_metadata(
        &mut self,
        slot: usize,
        output: &std::process::Output,
    ) -> Result<()> {
        let archive = &self.receipt.archives[slot];
        let path = self.root.join(format!(
            "metadata/{}-{}/cargo-metadata.json",
            archive.name, archive.version
        ));
        fs::write(&path, &output.stdout)?;
        self.receipt.archives[slot].cargo_metadata = Some(self.artifact(&path)?);
        let stderr_path = path.with_extension("stderr");
        fs::write(&stderr_path, &output.stderr)?;
        self.receipt.archives[slot].cargo_metadata_stderr = Some(self.artifact(&stderr_path)?);
        self.receipt.archives[slot].cargo_metadata_exit_code = output.status.code();
        self.checkpoint()
    }

    pub(super) fn metadata_validated(&mut self, slot: usize) -> Result<()> {
        self.receipt.archives[slot].metadata_claim = "actual cargo metadata --no-deps: exact served root manifest interpretation; resolve absent";
        self.checkpoint()
    }

    pub(super) fn record_index(&mut self, slot: usize, index: &Path) -> Result<()> {
        self.receipt.archives[slot].sparse_index = Some(self.artifact(index)?);
        self.receipt.archives[slot].state = "indexed_from_served_manifest";
        self.checkpoint()
    }

    pub(super) fn verify_archive_artifacts(&self) -> Result<()> {
        if let Some(source) = &self.receipt.source {
            for recorded in [&source.archive, &source.inventory] {
                if self.artifact(&self.root.join(&recorded.path))? != *recorded {
                    bail!("preserved source artifact changed: {}", recorded.path);
                }
            }
        }
        for recorded in self
            .receipt
            .install_build_artifacts
            .iter()
            .chain(&self.receipt.starter_resolution_artifacts)
        {
            self.required_install_artifact(Some(recorded), &recorded.path)?;
        }
        for recorded in &self.receipt.install_lock_artifacts {
            anyhow::ensure!(
                self.artifact(&self.root.join(&recorded.path))? == *recorded,
                "preserved install lock evidence changed: {}",
                recorded.path
            );
        }
        for archive in &self.receipt.archives {
            for recorded in [
                &archive.original,
                &archive.served,
                &archive.original_manifest,
                &archive.served_manifest,
                &archive.original_members,
                &archive.served_members,
                &archive.cargo_metadata,
                &archive.cargo_metadata_stderr,
                &archive.sparse_index,
            ]
            .into_iter()
            .flatten()
            {
                if self.artifact(&self.root.join(&recorded.path))? != *recorded {
                    bail!("preserved release artifact changed: {}", recorded.path);
                }
            }
        }
        Ok(())
    }

    /// Join the in-memory packaging receipt to canonical archive and index roles.
    /// Install consumes private copies; the retained evidence remains independently checkable.
    pub(super) fn stage_install_archives(
        &self,
        published: &[super::PublishedCrate],
        site: &Path,
    ) -> Result<()> {
        let receipt = &self.receipt;
        let names = &receipt.ordered_crates;
        anyhow::ensure!(
            receipt.archive_preparation_complete
                && receipt
                    .source
                    .as_ref()
                    .is_some_and(|s| s.checked_after_packaging)
                && !names.is_empty()
                && names.len() == published.len()
                && names.len() == receipt.archives.len(),
            "incomplete install archive inventory"
        );
        for ((name, archive), package) in names.iter().zip(&receipt.archives).zip(published) {
            let version = &receipt.selected_version;
            anyhow::ensure!(
                name == &archive.name
                    && name == &package.name
                    && version == &archive.version
                    && version == &package.version
                    && archive.state == "indexed_from_served_manifest",
                "install archive identity disagrees for {name}"
            );
            single_component(name)?;
            single_component(version)?;
            anyhow::ensure!(name.is_ascii(), "invalid sparse-index name {name}");
            let original_path = format!("original/{name}-{version}.crate");
            let served_path = format!("registry/crates/{name}/{version}/download");
            let index_path = super::sparse_index_file(Path::new("registry/index"), name);
            self.required_install_artifact(archive.original.as_ref(), &original_path)?;
            let served = self.required_install_artifact(archive.served.as_ref(), &served_path)?;
            let index = self.required_install_artifact(
                archive.sparse_index.as_ref(),
                &path_text(&index_path)?,
            )?;
            for record in [served, index] {
                let dest = site.join(Path::new(&record.path).strip_prefix("registry")?);
                copy_new(&self.root.join(&record.path), &dest)?;
                anyhow::ensure!(
                    sha256_hex_file(&dest)? == record.sha256,
                    "install copy changed: {}",
                    record.path
                );
            }
            let index_copy = site.join(index_path.strip_prefix("registry")?);
            #[derive(serde::Deserialize)]
            struct IndexIdentity {
                name: String,
                vers: String,
                cksum: String,
            }
            let row: IndexIdentity = serde_json::from_reader(File::open(index_copy)?)
                .with_context(|| format!("invalid sparse-index identity for {name}"))?;
            anyhow::ensure!(
                row.name == *name
                    && row.vers == *version
                    && row.cksum == served.sha256
                    && package.checksum == served.sha256,
                "sparse index or published checksum disagrees with served archive {name}-{version}"
            );
        }
        self.verify_archive_artifacts()
    }

    pub(super) fn record_install_index(&mut self, url: &str) -> Result<()> {
        self.receipt.install_lock_artifacts = [
            "original.Cargo.lock",
            "served.Cargo.lock",
            "commands/00000001/intent.json",
            "commands/00000001/stdout.bin",
            "commands/00000001/stderr.bin",
            "commands/00000001/completion.json",
            "metadata.json",
            "verified.json",
        ]
        .iter()
        .map(|name| self.artifact(&self.root.join("install-lock").join(name)))
        .collect::<Result<_>>()?;
        self.receipt.verified_install_index = Some(url.to_owned());
        self.stage("cargo_install_unqualified")
    }

    fn required_install_artifact<'a>(
        &self,
        record: Option<&'a Artifact>,
        expected: &str,
    ) -> Result<&'a Artifact> {
        let record = record.with_context(|| format!("missing install artifact {expected}"))?;
        anyhow::ensure!(
            record.path == expected,
            "wrong install artifact path for {expected}"
        );
        let path = self.root.join(expected);
        anyhow::ensure!(
            fs::symlink_metadata(&path)?.is_file(),
            "expected regular file {expected}"
        );
        anyhow::ensure!(
            self.artifact(&path)? == *record,
            "install artifact changed: {expected}"
        );
        Ok(record)
    }

    pub(super) fn record_installed_image(
        &mut self,
        package: &str,
        version: &str,
        relative_path: &Path,
        image: &InstalledImage,
    ) -> Result<()> {
        if self.receipt.installed_image_observation.is_some() {
            bail!("installed CLI image observation was already recorded");
        }
        self.receipt.installed_image_observation = Some(InstalledImageObservation {
            requested_package: package.into(),
            requested_version: version.into(),
            install_root_relative_path: receipt_path(relative_path)?,
            observed_image: image.clone(),
            matched_after_init_exit_zero: false,
            scope: "owned path byte samples only; neither compiler provenance nor immutable execution custody",
        });
        self.checkpoint()
    }

    pub(super) fn record_installed_image_checked_after_init(
        &mut self,
        image: &InstalledImage,
    ) -> Result<()> {
        let record = self
            .receipt
            .installed_image_observation
            .as_mut()
            .context("missing install-time CLI image observation")?;
        if record.observed_image != *image || record.matched_after_init_exit_zero {
            bail!("init image check disagrees with the existing installed CLI observation");
        }
        record.matched_after_init_exit_zero = true;
        self.checkpoint()
    }

    pub(super) fn archives_prepared(&mut self) -> Result<()> {
        if self.receipt.archives.len() != self.receipt.ordered_crates.len()
            || self
                .receipt
                .archives
                .iter()
                .any(|a| a.state != "indexed_from_served_manifest")
        {
            bail!("archive preparation did not cover the complete selected release graph");
        }
        self.verify_archive_artifacts()?;
        self.receipt.archive_preparation_complete = true;
        self.stage("archives_prepared")
    }
}

fn path_text(path: &Path) -> Result<String> {
    Ok(path
        .to_str()
        .context("release evidence requires UTF-8 path names")?
        .replace('\\', "/"))
}

fn relative_name(path: &Path, root: &Path) -> Result<String> {
    path_text(
        path.strip_prefix(root)
            .context("artifact is outside owned evidence root")?,
    )
}

fn single_component(name: &str) -> Result<()> {
    let mut components = Path::new(name).components();
    if !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
        || name.contains('\\')
    {
        bail!("invalid release artifact component `{name}`");
    }
    Ok(())
}

fn copy_new(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest.parent().context("copy destination has no parent")?)?;
    let before = sha256_hex_file(source)?;
    let mut input = File::open(source)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)?;
    std::io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    if sha256_hex_file(source)? != before || sha256_hex_file(dest)? != before {
        bail!("archive changed while preserving {}", source.display());
    }
    Ok(())
}

fn git_output(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    git_output_with_stdin(root, args, Stdio::null())
}

fn git_output_with_stdin(root: &Path, args: &[&str], stdin: Stdio) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args(args)
        .stdin(stdin)
        .current_dir(root)
        .output()?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(output.stdout)
}

fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git_output(root, args)?)?
        .trim()
        .to_string())
}

fn clean_source_identity(root: &Path) -> Result<(String, String)> {
    let top = git_text(root, &["rev-parse", "--show-toplevel"])?;
    if fs::canonicalize(top)? != fs::canonicalize(root)? {
        bail!("source root must be the Git working-tree root");
    }
    let status = git_output(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    if !status.is_empty() {
        bail!("release qualification requires clean tracked, submodule and untracked source state");
    }
    let commit = git_text(root, &["rev-parse", "HEAD"])?;
    let tree = git_text(root, &["rev-parse", &format!("{commit}^{{tree}}")])?;
    Ok((commit, tree))
}

fn verify_export(
    root: &Path,
    tree: &str,
    snapshot: &Path,
    inventory: &BTreeMap<String, FileIdentity>,
) -> Result<Vec<Gitlink>> {
    let raw = git_output(root, &["ls-tree", "-r", "-z", tree])?;
    let mut gitlinks = Vec::new();
    let mut blobs = BTreeMap::new();
    for entry in raw
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let entry = std::str::from_utf8(entry).context("non-UTF-8 Git tree path")?;
        let (header, path) = entry
            .split_once('\t')
            .context("invalid git ls-tree record")?;
        let fields: Vec<_> = header.split_whitespace().collect();
        if fields.len() != 3 {
            bail!("invalid git ls-tree header");
        }
        match (fields[0], fields[1]) {
            ("160000", "commit") => gitlinks.push(Gitlink {
                path: path.into(),
                commit: fields[2].into(),
                disposition: "not recursively exported; must be outside selected package roots",
            }),
            ("100644" | "100755", "blob") => {
                if !inventory.contains_key(path) {
                    bail!("source export missing tracked file {path:?}");
                }
                blobs.insert(path, fields[2]);
            }
            _ => bail!("unsupported Git source entry {header} at {path:?}"),
        }
    }
    if let Some(path) = inventory.keys().find(|p| !blobs.contains_key(p.as_str())) {
        bail!("unexpected file in source export {path:?}");
    }

    // Git archive still applies attributes. Hash raw bytes in the source repo's
    // object format. File-backed stdin avoids blocking on a full stdout pipe.
    let mut paths = tempfile::tempfile()?;
    for path in blobs.keys() {
        let absolute = snapshot.join(path);
        let name = absolute.to_str().context("non-UTF-8 snapshot path")?;
        // --stdin-paths reads one optionally C-quoted path per line.
        let quoted = name
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        writeln!(paths, "\"{quoted}\"")?;
    }
    paths.rewind()?;
    let output = git_output_with_stdin(
        root,
        &["hash-object", "--no-filters", "--stdin-paths"],
        paths.into(),
    )?;
    let mut actual = std::str::from_utf8(&output)?.lines();
    for (path, expected) in blobs {
        let id = actual.next().context("missing git hash-object output")?;
        if id != expected {
            bail!("source export blob mismatch at {path:?}: expected {expected}, got {id}");
        }
    }
    if actual.next().is_some() {
        bail!("extra git hash-object output");
    }
    Ok(gitlinks)
}

fn file_inventory(root: &Path) -> Result<BTreeMap<String, FileIdentity>> {
    let mut result = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            bail!(
                "release snapshot/archive contains unsupported non-file entry {}",
                entry.path().display()
            );
        }
        let metadata = entry.metadata()?;
        #[cfg(unix)]
        let unix_mode = {
            use std::os::unix::fs::PermissionsExt;
            Some(metadata.permissions().mode() & 0o7777)
        };
        #[cfg(not(unix))]
        let unix_mode = None;
        result.insert(
            relative_name(entry.path(), root)?,
            FileIdentity {
                bytes: metadata.len(),
                sha256: sha256_hex_file(entry.path())?,
                unix_mode,
            },
        );
    }
    Ok(result)
}

const ARCHIVE_HELPER: &str = include_str!("local_release_archive.py");

fn run_archive_helper(
    operation: &str,
    archive: &Path,
    destination: Option<&Path>,
    expected_root: Option<&str>,
) -> Result<std::process::Output> {
    for interpreter in ["python3", "python"] {
        let mut command = Command::new(interpreter);
        command
            .args(["-c", ARCHIVE_HELPER, operation])
            .arg(archive)
            .env("PYTHONUTF8", "1");
        if let Some(destination) = destination {
            command.arg(destination);
        }
        if let Some(expected_root) = expected_root {
            command.arg(expected_root);
        }
        match command.output() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("starting release archive validator"),
            Ok(output) => {
                if !output.status.success() {
                    bail!(
                        "release archive helper {operation} failed with status {}: {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
                return Ok(output);
            }
        }
    }
    bail!("release archive validation requires Python 3.8+ (python3 or python)")
}

pub(super) fn archive_manifest_member(archive: &Path) -> Result<String> {
    let output = run_archive_helper("inspect-package", archive, None, None)?;
    let manifest = String::from_utf8(output.stdout).context("non-UTF-8 archive helper output")?;
    let manifest = manifest.trim_end_matches('\n');
    if manifest.is_empty() || manifest.contains('\n') || manifest.contains('\r') {
        bail!("archive validator returned an invalid root manifest name");
    }
    Ok(manifest.to_string())
}

pub(crate) fn extract_package_to(
    archive: &Path,
    destination: &Path,
    expected_root: &str,
) -> Result<()> {
    run_archive_helper(
        "extract-package",
        archive,
        Some(destination),
        Some(expected_root),
    )?;
    Ok(())
}

fn extract_archive(archive: &Path, expected_root: &str) -> Result<TempDir> {
    let extracted = tempfile::Builder::new()
        .prefix("adze-release-extract-")
        .tempdir()?;
    extract_package_to(archive, extracted.path(), expected_root)?;
    Ok(extracted)
}

#[cfg(test)]
fn manifest_only_changes(
    before: &BTreeMap<String, FileIdentity>,
    after: &BTreeMap<String, FileIdentity>,
) -> Result<Vec<MemberChange>> {
    approved_changes(before, after, false)
}

fn approved_changes(
    before: &BTreeMap<String, FileIdentity>,
    after: &BTreeMap<String, FileIdentity>,
    prepared_lock: bool,
) -> Result<Vec<MemberChange>> {
    if before.keys().ne(after.keys()) {
        bail!("local-registry transformation added or removed archive members");
    }
    let mut changes = Vec::new();
    for (member, previous) in before {
        let current = &after[member];
        if current != previous {
            let lock = prepared_lock && member == "Cargo.lock";
            if (!lock && member != "Cargo.toml") || previous.unix_mode != current.unix_mode {
                bail!("local-registry transformation changed unapproved member `{member}`");
            }
            changes.push(MemberChange {
                member: member.clone(),
                before_sha256: previous.sha256.clone(),
                after_sha256: current.sha256.clone(),
                reason: if lock {
                    "prepared install-root registry source and checksums"
                } else {
                    "existing local-registry exact-version manifest rewrite"
                },
            });
        }
    }
    Ok(changes)
}

#[cfg(test)]
#[path = "local_registry_provenance_tests.rs"]
mod tests;
