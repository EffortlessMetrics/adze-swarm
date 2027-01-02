//! Isolated sparse-file local registry helpers for #856 PR2.
//!
//! Packages ledger-published crates in dependency order, writes them into a
//! temporary sparse registry, and verifies packaged manifests do not retain
//! workspace path dependencies.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

#[path = "local_registry_install_lock.rs"]
mod install_lock;
#[path = "local_registry_installed_image.rs"]
mod installed_image;
#[path = "local_registry_provenance.rs"]
mod provenance;
#[path = "local_registry_starter.rs"]
mod starter;
#[path = "local_registry_starter_inputs.rs"]
mod starter_inputs;

use crate::local_release_command::{
    CapturePolicy, CommandJournal, EnvironmentChange, JournalLimits, JournalSlice,
    RecordedObservation, ReleaseCommand,
};
use installed_image::InstalledImage;

pub(crate) use install_lock::prepare as prepare_install_lock;
/// Re-extract one retained package archive with the production archive helper.
pub(crate) use provenance::extract_package_to;
pub(crate) use provenance::parse_compiler_output;
pub(crate) use starter::PLAN as STARTER_PLAN;

pub const REGISTRY_NAME: &str = "adze-local";

pub struct PublishedCrate {
    pub name: String,
    pub version: String,
    pub checksum: String,
}

pub struct LocalCliInstall {
    install_root: TempDir,
    binary_path: PathBuf,
    image: InstalledImage,
    cargo: Option<Arc<RecordedObservation>>,
}

impl LocalCliInstall {
    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    fn verify_image(&self) -> Result<()> {
        self.image
            .verify(self.install_root.path(), &self.binary_path)
    }
}

pub struct StarterProject {
    inputs: starter_inputs::StarterInputs,
    install: Arc<RecordedObservation>,
    init: RecordedObservation,
    pub _parent: TempDir,
    pub project_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedCommand {
    pub name: String,
    pub argv: Vec<String>,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CapturedCommand {
    pub fn success(&self) -> bool {
        self.exit_code == 0
    }
}

pub struct IsolatedRegistry {
    _root: TempDir,
    cargo_home: TempDir,
    target_dir: TempDir,
    index_dir: PathBuf,
    crate_dir: PathBuf,
    published: Vec<PublishedCrate>,
    http_server: Option<(HttpServer, u16)>,
    #[cfg(test)]
    last_started: Option<tests::ChildObservation>,
    provenance: Option<provenance::Provenance>,
}

impl IsolatedRegistry {
    pub fn new() -> Result<Self> {
        // Windows can report the temporary directory with a short 8.3 name such
        // as RUNNER~1. Cargo repeats the spelling it is given, and the receipt
        // is checked against resolved paths after this directory is gone.
        let temp =
            fs::canonicalize(std::env::temp_dir()).context("resolving the temporary directory")?;
        let root = tempfile::Builder::new()
            .prefix("adze-local-registry-")
            .tempdir_in(crate::local_release_command::plain_canonical_path(temp))
            .context("creating isolated local registry root")?;
        let cargo_home = tempfile::Builder::new()
            .prefix("adze-cargo-home-")
            .tempdir_in(root.path())
            .context("creating isolated CARGO_HOME")?;
        let target_dir = tempfile::Builder::new()
            .prefix("adze-target-")
            .tempdir_in(root.path())
            .context("creating isolated CARGO_TARGET_DIR")?;
        let index_dir = root.path().join("index");
        let crate_dir = root.path().join("crates");
        fs::create_dir_all(&index_dir).context("creating sparse index directory")?;
        fs::create_dir_all(&crate_dir).context("creating local crate download directory")?;

        write_registry_credentials(&cargo_home)?;

        Ok(Self {
            _root: root,
            cargo_home,
            target_dir,
            index_dir,
            crate_dir,
            published: Vec::new(),
            http_server: None,
            #[cfg(test)]
            last_started: None,
            provenance: None,
        })
    }

    pub fn new_for_release(
        workspace_root: &Path,
        artifacts_out: Option<&Path>,
        version: &str,
        ordered_crates: &[String],
    ) -> Result<Self> {
        let mut provenance =
            provenance::Provenance::create(workspace_root, artifacts_out, version, ordered_crates)?;
        let mut registry = match Self::new() {
            Ok(registry) => registry,
            Err(error) => {
                if let Err(checkpoint) = provenance.failed(&error) {
                    return Err(
                        error.context(format!("also failed to retain provenance: {checkpoint:#}"))
                    );
                }
                return Err(error);
            }
        };
        registry.index_dir = provenance.root().join("registry/index");
        registry.crate_dir = provenance.root().join("registry/crates");
        registry.provenance = Some(provenance);
        Ok(registry)
    }

    pub fn evidence_stage(&mut self, stage: &str) -> Result<()> {
        self.provenance
            .as_mut()
            .context("qualified source evidence is required")?
            .stage(stage)
    }

    pub fn evidence_root(&self) -> Result<&Path> {
        Ok(self
            .provenance
            .as_ref()
            .context("qualified source evidence is required")?
            .root())
    }

    pub fn bound_source_commit(&self) -> Result<&str> {
        self.provenance
            .as_ref()
            .context("qualified source evidence is required")?
            .source_commit()
    }

    pub fn finish_evidence(&mut self, result: Result<()>) -> Result<()> {
        let provenance = self
            .provenance
            .as_mut()
            .context("qualified source evidence is required")?;
        let result = result.and_then(|()| {
            provenance.verify_archive_artifacts()?;
            provenance.verify_qualification()?;
            provenance.finished()
        });
        if let Err(error) = result {
            if let Err(checkpoint) = provenance.failed(&error) {
                return Err(
                    error.context(format!("also failed to retain provenance: {checkpoint:#}"))
                );
            }
            return Err(error);
        }
        Ok(())
    }

    /// Derive the package-first qualification from retained evidence.
    pub fn qualify(&mut self) -> Result<crate::local_release_predicates::Qualification> {
        self.provenance
            .as_mut()
            .context("qualified source evidence is required")?
            .qualify()
    }

    /// Re-derive and require agreement with the recorded aggregate.
    pub fn verify_qualification(&self) -> Result<()> {
        self.provenance
            .as_ref()
            .context("qualified source evidence is required")?
            .verify_qualification()
    }

    pub fn published_crates(&self) -> &[PublishedCrate] {
        &self.published
    }

    pub fn publish_release_graph(
        &mut self,
        ordered_crates: &[String],
        selected_version: &str,
        cli_crate: &str,
    ) -> Result<()> {
        let snapshot = self
            .provenance
            .as_mut()
            .context("qualified source evidence is required")?
            .snapshot()?;
        if crate::release_graph::ordered_crate_names(&snapshot)? != ordered_crates {
            bail!("selected release graph does not match the committed source snapshot");
        }
        self.evidence_stage("selected_version_preflight")?;
        let metadata = load_cargo_metadata(&snapshot, self.target_dir.path())?;
        let expected_versions = expected_release_versions(&metadata, ordered_crates)?;
        check_selected_versions(&expected_versions, selected_version)?;
        let package_roots = ordered_crates
            .iter()
            .map(|name| {
                let package = metadata
                    .packages
                    .iter()
                    .find(|p| p.name == *name)
                    .with_context(|| format!("selected package `{name}` missing from metadata"))?;
                let root = Path::new(&package.manifest_path)
                    .parent()
                    .context("selected package manifest has no parent")?;
                Ok((name.clone(), root.to_path_buf()))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        self.provenance
            .as_mut()
            .expect("checked provenance")
            .check_package_roots(&snapshot, &package_roots)?;
        fs::create_dir_all(&self.index_dir)?;
        fs::create_dir_all(&self.crate_dir)?;
        let index_url = self.activate_http_registry()?;
        for crate_name in ordered_crates {
            self.evidence_stage(&format!("archive:{crate_name}:cargo_package"))?;
            let package = metadata
                .packages
                .iter()
                .find(|p| p.name == *crate_name)
                .context("selected package disappeared from metadata")?;
            let crate_path = package_crate(
                &snapshot,
                self.cargo_home.path(),
                self.target_dir.path(),
                crate_name,
                ordered_crates,
                &metadata,
            )?;
            let prepared = self
                .provenance
                .as_mut()
                .expect("checked provenance")
                .prepare_archive(crate_name, &package.version, &crate_path, (crate_name == cli_crate).then_some(index_url.as_str()), |copy, lock| {
                    inject_registry_deps_into_crate(copy, &expected_versions, lock)?;
                    let manifest = packaged_manifest_text(copy)?;
                    let violations = manifest_isolation_violations(&manifest, &expected_versions);
                    if !violations.is_empty() {
                        bail!(
                            "packaged crate `{crate_name}` failed {REGISTRY_NAME} isolation: {}",
                            violations.join("; ")
                        );
                    }
                    Ok(())
                })?;
            let name = crate_name.clone();
            let version = package.version.clone();
            self.evidence_stage(&format!("archive:{name}:served_metadata"))?;
            prepared.verify_extraction()?;
            let output = served_metadata_output(
                &prepared.manifest_path,
                self.cargo_home.path(),
                self.target_dir.path(),
            )?;
            self.provenance
                .as_mut()
                .expect("checked provenance")
                .record_metadata(prepared.slot, &output)?;
            if !output.status.success() {
                bail!(
                    "served-manifest metadata for `{name}` failed with status {}: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            prepared.verify_extraction()?;
            let served = validate_served_metadata(
                &output.stdout,
                &prepared.manifest_path,
                &name,
                &version,
                &expected_versions,
                &index_url,
            )?;
            self.provenance
                .as_mut()
                .expect("checked provenance")
                .metadata_validated(prepared.slot)?;
            if sha256_hex_file(&prepared.download)? != prepared.checksum {
                bail!("served archive changed while interpreting `{name}` metadata");
            }
            write_sparse_index_entry(
                &self.index_dir,
                &served,
                &expected_versions,
                &prepared.checksum,
            )?;
            self.provenance
                .as_mut()
                .expect("checked provenance")
                .record_index(prepared.slot, &sparse_index_file(&self.index_dir, &name))?;
            self.published.push(PublishedCrate {
                name: name.clone(),
                version: version.clone(),
                checksum: prepared.checksum.clone(),
            });
            println!(
                "published to {REGISTRY_NAME}: {name} {version} ({})",
                prepared.checksum
            );
            // Own the exact extraction through metadata validation and index emission.
            drop(prepared.extracted);
        }
        let provenance = self.provenance.as_mut().expect("checked provenance");
        provenance.verify_source(&snapshot)?;
        provenance.archives_prepared()
    }

    fn activate_http_registry(&mut self) -> Result<String> {
        if self.http_server.is_some() {
            bail!("local registry HTTP server already active");
        }
        let registry_root = self
            .index_dir
            .parent()
            .context("missing local registry root")?;
        // Release metadata needs the registry URL before the index is complete.
        // Only the verified install copies will ever be placed in this server root.
        let install_site = self._root.path().join("install-registry");
        let registry_root = if self.provenance.is_some() {
            fs::create_dir_all(&install_site)?;
            &install_site
        } else {
            registry_root
        };
        let (child, port) = start_http_server(registry_root)?;
        #[cfg(test)]
        {
            // Retain an independent witness even when a config write fails
            // before ownership can be transferred to the registry.
            self.last_started = Some(tests::ChildObservation::capture(&child.child));
        }
        let prefix = if self.provenance.is_some() {
            "/verified"
        } else {
            ""
        };
        let base = format!("http://127.0.0.1:{port}{prefix}");
        let index_url = format!("sparse+{base}/index/");
        let dl_url = format!("{base}/crates/");
        // Keep the guard local until all activation steps succeed. A config
        // write error must stop/reap this child and leave activation retryable.
        write_registry_config(&self.cargo_home, &index_url, &self.index_dir, &dl_url)?;
        self.http_server = Some((child, port));
        Ok(index_url)
    }

    pub fn install_cli(
        &mut self,
        cli_crate: &str,
        bin: &str,
        version: &str,
    ) -> Result<LocalCliInstall> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsStr::new("cargo").to_owned());
        self.stage_and_install_cli(cli_crate, bin, version, Command::new(cargo))
    }

    fn stage_and_install_cli(
        &mut self,
        cli_crate: &str,
        bin: &str,
        version: &str,
        mut command: Command,
    ) -> Result<LocalCliInstall> {
        self.evidence_stage("install_archive_input_verification")?;
        let (_, port) = self
            .http_server
            .as_ref()
            .context("missing install registry")?;
        let staging = tempfile::tempdir_in(self._root.path())?;
        let evidence = self
            .provenance
            .as_mut()
            .context("missing archive provenance")?;
        evidence.stage_install_archives(&self.published, staging.path())?;

        // Packaging used a different home. A warmed archive, extracted source or
        // cached sparse entry must never satisfy this install's first fetch.
        let home = tempfile::Builder::new()
            .prefix("adze-install-home-")
            .tempdir_in(self._root.path())?;
        write_registry_credentials(&home)?;
        let base = format!("http://127.0.0.1:{port}/verified");
        let index_url = format!("sparse+{base}/index/");
        let dl_url = format!("{base}/crates/");
        anyhow::ensure!(
            fs::read(self.index_dir.join("config.json"))?
                == registry_config_json(&dl_url).as_bytes(),
            "install registry download URL disagrees with the owned server"
        );
        write_registry_config(&home, &index_url, &staging.path().join("index"), &dl_url)?;
        // No request can see a partially verified graph.
        fs::rename(
            staging.path(),
            self._root.path().join("install-registry/verified"),
        )?;
        evidence.stage("verify_served_cli_lock")?;
        install_lock::verify_before_install(
            evidence,
            &self._root.path().join("install-registry/verified"),
            cli_crate,
            version,
            &index_url,
            &self.published,
        )?;
        self.cargo_home = home;
        // No earlier packaging artifact may satisfy the compiler-image check.
        self.target_dir = tempfile::Builder::new()
            .prefix("adze-install-target-")
            .tempdir_in(self._root.path())?;
        evidence.record_install_index(&index_url)?;
        command
            .current_dir(self.cargo_home.path())
            .arg("--config")
            .arg(format!("registries.{REGISTRY_NAME}.index=\"{index_url}\""));
        let install = self.install_cli_with_command(cli_crate, bin, version, command)?;
        self.provenance
            .as_mut()
            .context("missing install evidence")?
            .verify_install_build(
                self.cargo_home.path(),
                self.target_dir.path(),
                &install,
                bin,
            )?;
        Ok(install)
    }

    /// Journal for one operation under its own provenance namespace.
    /// Without provenance there is no retained source binding, so the
    /// caller keeps the distinctly unqualified direct path.
    fn command_journal(&self, namespace: &str) -> Result<Option<(PathBuf, CommandJournal)>> {
        self.provenance
            .as_ref()
            .map(|p| single_journal(p, namespace))
            .transpose()
    }

    fn install_cli_with_command(
        &mut self,
        cli_crate: &str,
        bin: &str,
        version: &str,
        mut command: Command,
    ) -> Result<LocalCliInstall> {
        installed_image::validate_binary_basename(bin)?;
        let published = self
            .published_crates()
            .iter()
            .find(|published| published.name == cli_crate)
            .with_context(|| {
                format!("CLI crate `{cli_crate}` was not published to {REGISTRY_NAME}")
            })?;
        if published.version != version {
            bail!(
                "CLI crate `{cli_crate}` was published as {} but install requested {version}",
                published.version
            );
        }

        let install_root = tempfile::Builder::new()
            .prefix("adze-local-install-root-")
            .tempdir()
            .context("creating temporary cargo install root")?;
        // One request authority: these exact program/argv/cwd/environment
        // values are journaled (when provenance exists) and executed.
        let mut arguments: Vec<OsString> = command.get_args().map(OsStr::to_owned).collect();
        arguments.extend(
            [
                "install",
                "--locked",
                "--registry",
                REGISTRY_NAME,
                cli_crate,
                "--bin",
                bin,
                "--version",
                version,
                "--message-format=json",
                "--root",
            ]
            .iter()
            .map(OsString::from),
        );
        arguments.push(install_root.path().as_os_str().to_owned());
        let mut environment: Vec<EnvironmentChange> = command
            .get_envs()
            .map(|(name, value)| match value {
                Some(value) => EnvironmentChange::Set {
                    name: name.to_owned(),
                    value: value.to_owned(),
                    record_value: true,
                },
                None => EnvironmentChange::Remove(name.to_owned()),
            })
            .collect();
        environment.extend(cargo_environment(
            self.cargo_home.path(),
            self.target_dir.path(),
        ));
        let cwd = match command.get_current_dir() {
            Some(cwd) => cwd.to_path_buf(),
            None => std::env::current_dir().context("binding install command cwd")?,
        };
        let journal = self.command_journal("install")?;
        let (status, cargo) = match journal {
            Some((artifact_root, mut journal)) => {
                let request = ReleaseCommand::new(
                    "cargo-install-cli".into(),
                    command.get_program().to_owned(),
                    arguments,
                    cwd,
                    environment,
                    release_policy(),
                )?;
                let pending = journal.begin(request)?;
                let observed = crate::local_release_capture::execute_pending(pending)
                    .with_context(|| format!("installing `{cli_crate}` from {REGISTRY_NAME}"))?;
                let status = observed
                    .natural_status()
                    .context("install observation has no natural status")?;
                reconcile_single(&artifact_root, "install", &observed)?;
                (status, Some(Arc::new(observed)))
            }
            None => {
                let appended = arguments.len() - command.get_args().len();
                let status = command
                    .args(&arguments[arguments.len() - appended..])
                    .envs(cargo_directories(
                        self.cargo_home.path(),
                        self.target_dir.path(),
                    ))
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit())
                    .status()
                    .with_context(|| format!("installing `{cli_crate}` from {REGISTRY_NAME}"))?;
                (status, None)
            }
        };
        if !status.success() {
            bail!("cargo install `{cli_crate}` from {REGISTRY_NAME} failed with status {status}");
        }

        let binary_path = installed_binary_path(install_root.path(), bin);
        let image = InstalledImage::capture(install_root.path(), &binary_path)?;
        if let Some(provenance) = &mut self.provenance {
            let relative = binary_path.strip_prefix(install_root.path())?;
            provenance.record_installed_image(cli_crate, version, relative, &image)?;
        }

        Ok(LocalCliInstall {
            install_root,
            binary_path,
            image,
            cargo,
        })
    }

    pub fn init_starter_project(
        &mut self,
        install: &LocalCliInstall,
        workspace_root: &Path,
        project_name: &str,
    ) -> Result<StarterProject> {
        if Path::new(project_name).file_name() != Some(OsStr::new(project_name)) {
            bail!("starter project name must name one child of the owned parent");
        }
        let parent = tempfile::Builder::new()
            .prefix("adze-local-starter-")
            .tempdir()
            .context("creating starter project parent directory")?;
        let parent_path = fs::canonicalize(parent.path())
            .with_context(|| format!("canonicalizing {}", parent.path().display()))?;
        let workspace_root = fs::canonicalize(workspace_root)
            .with_context(|| format!("canonicalizing {}", workspace_root.display()))?;
        if parent_path.starts_with(&workspace_root) {
            bail!("starter project parent must be outside the source workspace");
        }

        let parent_path = crate::local_release_command::plain_canonical_path(parent_path);

        install
            .verify_image()
            .context("checking installed CLI image before init")?;
        let adze_binary = install.binary_path();
        let journal = self.command_journal("init")?;
        let (status, init) = match journal {
            Some((artifact_root, mut journal)) => {
                // Start the user journey in the owned parent, outside the checkout
                // and its .cargo configuration, before the starter exists.
                let request = ReleaseCommand::new(
                    "installed-cli-init".into(),
                    adze_binary.as_os_str().to_owned(),
                    vec![
                        OsString::from("init"),
                        OsString::from(project_name),
                        OsString::from("--output"),
                        parent_path.as_os_str().to_owned(),
                    ],
                    parent_path.clone(),
                    vec![EnvironmentChange::Set {
                        name: "CARGO_HOME".into(),
                        value: self.cargo_home.path().as_os_str().to_owned(),
                        record_value: true,
                    }],
                    release_policy(),
                )?;
                let pending = journal.begin(request)?;
                let observed = crate::local_release_capture::execute_pending(pending)
                    .with_context(|| format!("running `{}` init", adze_binary.display()))?;
                let status = observed
                    .natural_status()
                    .context("init observation has no natural status")?;
                reconcile_single(&artifact_root, "init", &observed)?;
                (status, Some(observed))
            }
            None => (
                Command::new(adze_binary)
                    .current_dir(&parent_path)
                    .args(["init", project_name, "--output"])
                    .arg(&parent_path)
                    .env("CARGO_HOME", self.cargo_home.path())
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit())
                    .status()
                    .with_context(|| format!("running `{}` init", adze_binary.display()))?,
                None,
            ),
        };
        if !status.success() {
            bail!(
                "`{}` init {project_name} failed with status {status}",
                adze_binary.display()
            );
        }

        install
            .verify_image()
            .context("checking installed CLI image after exit-zero init")?;
        if let Some(provenance) = &mut self.provenance {
            provenance.record_installed_image_checked_after_init(&install.image)?;
        }

        let project_dir = parent_path.join(project_name);
        if !project_dir.join("Cargo.toml").is_file() {
            bail!(
                "expected generated starter at {} was not created",
                project_dir.display()
            );
        }
        let provenance = self
            .provenance
            .as_ref()
            .context("starter evidence requires source provenance")?;
        let (mut inputs, manifest) = starter_inputs::StarterInputs::create(
            provenance.root(),
            provenance.command_source()?,
            &project_dir,
        )?;
        if manifest_contains_path_dependency(&manifest) {
            bail!(
                "generated starter at {} still resolves path dependencies; expected registry versions",
                project_dir.display()
            );
        }
        let expected_versions: BTreeMap<String, String> = self
            .published
            .iter()
            .map(|published| (published.name.clone(), published.version.clone()))
            .collect();
        let pinned = inject_registry_into_manifest(&manifest, &expected_versions)?;
        if pinned != manifest {
            fs::write(project_dir.join("Cargo.toml"), &pinned).with_context(|| {
                format!(
                    "pinning generated starter {} to {REGISTRY_NAME}",
                    project_dir.join("Cargo.toml").display()
                )
            })?;
        }
        let violations = manifest_isolation_violations(&pinned, &expected_versions);
        if !violations.is_empty() {
            bail!(
                "generated starter at {} failed {REGISTRY_NAME} isolation: {}",
                project_dir.display(),
                violations.join("; ")
            );
        }

        inputs.expect_effective(pinned.as_bytes())?;
        Ok(StarterProject {
            inputs,
            install: install
                .cargo
                .clone()
                .context("starter requires a journaled install")?,
            init: init.context("starter requires a journaled init")?,
            _parent: parent,
            project_dir,
        })
    }
}

impl StarterProject {
    pub fn run_starter_proof(
        &mut self,
        registry: &mut IsolatedRegistry,
    ) -> Result<Vec<CapturedCommand>> {
        if registry
            .provenance
            .as_ref()
            .map(provenance::Provenance::root)
            != Some(self.inputs.root.as_path())
        {
            bail!("starter provenance does not match the supplied registry");
        }
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsStr::new("cargo").to_owned());
        // The project retains the two original observations. The registry
        // supplies the execution environment and cannot replace that history.
        let install_root = self.inputs.root.join("install");
        let init_root = self.inputs.root.join("init");
        let prior = [
            JournalSlice {
                name: "install",
                root: &install_root,
                ordered_names: &["cargo-install-cli"],
                observations: std::slice::from_ref(self.install.as_ref()),
            },
            JournalSlice {
                name: "init",
                root: &init_root,
                ordered_names: &["installed-cli-init"],
                observations: std::slice::from_ref(&self.init),
            },
        ];
        let commands = starter::run(
            &mut self.inputs,
            &cargo,
            registry.cargo_home.path(),
            registry.target_dir.path(),
            &prior,
        )?;
        registry.verify_starter_resolution(&self.inputs, cargo)?;
        Ok(commands)
    }
}

impl IsolatedRegistry {
    fn verify_starter_resolution(
        &mut self,
        inputs: &starter_inputs::StarterInputs,
        cargo: OsString,
    ) -> Result<()> {
        self.evidence_stage("verify_starter_resolution")?;
        inputs.verify(true)?;
        let (artifacts, mut journal) = self
            .command_journal("starter-resolution")?
            .context("starter resolution requires source provenance")?;
        let request = locked_metadata_request(
            cargo,
            &inputs.project,
            self.cargo_home.path(),
            self.target_dir.path(),
            None,
        )?;
        let observed = run_locked_metadata(&artifacts, &mut journal, request)?;
        self.provenance
            .as_mut()
            .context("starter resolution requires provenance")?
            .verify_starter_resolution(inputs, self.cargo_home.path(), &observed)
    }
}

fn single_journal(
    provenance: &provenance::Provenance,
    namespace: &str,
) -> Result<(PathBuf, CommandJournal)> {
    let source = provenance.command_source()?;
    let artifact_root = provenance.root().join(namespace);
    fs::create_dir(&artifact_root)
        .with_context(|| format!("creating {namespace} command journal root"))?;
    let journal = CommandJournal::create(
        &artifact_root,
        source,
        JournalLimits {
            commands: 1,
            request_bytes: 256 * 1024,
            completion_bytes: 64 * 1024,
        },
    )?;
    Ok((artifact_root, journal))
}

// Cargo can put intermediates outside CARGO_TARGET_DIR. Bind both outputs so a
// caller's build.build-dir cannot supply stale objects or retain fixture builds.
fn cargo_build_dirs(target: &Path) -> [(&'static str, &Path); 2] {
    [
        ("CARGO_TARGET_DIR", target),
        ("CARGO_BUILD_BUILD_DIR", target),
    ]
}

fn cargo_directories<'a>(
    home: &'a Path,
    target: &'a Path,
) -> impl Iterator<Item = (&'static str, &'a Path)> {
    std::iter::once(("CARGO_HOME", home)).chain(cargo_build_dirs(target))
}

fn cargo_environment(home: &Path, target: &Path) -> Vec<EnvironmentChange> {
    cargo_directories(home, target)
        .map(|(name, path)| EnvironmentChange::Set {
            name: name.into(),
            value: path.as_os_str().into(),
            record_value: true,
        })
        .collect()
}

/// Cargo interprets the install root using an explicit sparse index, and
/// the starter using its generated manifest and existing registry config.
fn locked_metadata_request(
    cargo: OsString,
    package: &Path,
    home: &Path,
    target: &Path,
    install_index: Option<&str>,
) -> Result<ReleaseCommand> {
    let mut args = Vec::new();
    let name = if let Some(index) = install_index {
        args.push(OsString::from("--config"));
        args.push(format!("registries.{REGISTRY_NAME}.index=\"{index}\"").into());
        "install-locked-metadata"
    } else {
        "starter-locked-metadata"
    };
    args.extend(["metadata", "--locked", "--format-version", "1"].map(OsString::from));
    let env = cargo_environment(home, target);
    ReleaseCommand::new(
        name.into(),
        cargo,
        args,
        package.to_owned(),
        env,
        CapturePolicy {
            total_millis: 300_000,
            ..release_policy()
        },
    )
}

fn run_locked_metadata(
    directory: &Path,
    journal: &mut CommandJournal,
    request: ReleaseCommand,
) -> Result<RecordedObservation> {
    // A launch is only possible after a successful atomic intent write.
    let pending = journal.begin(request)?;
    let observed = crate::local_release_capture::execute_pending(pending)?;
    let name = observed.request().name();
    let status = observed
        .natural_status()
        .with_context(|| format!("{name} has no natural status"))?;
    reconcile_single(directory, name, &observed)
        .with_context(|| format!("reconciling {name} ({status})"))?;
    anyhow::ensure!(
        status.success(),
        "Cargo refused {name} ({status}). See retained stderr in {}",
        directory.display()
    );
    Ok(observed)
}

fn release_policy() -> CapturePolicy {
    CapturePolicy {
        stdout_bytes: 16 * 1024 * 1024,
        stderr_bytes: crate::local_release_capture::stderr_limit(16 * 1024 * 1024),
        total_millis: 3_600_000,
        drain_millis: 5_000,
        cleanup_millis: 5_000,
    }
}

fn reconcile_single(
    artifact_root: &Path,
    journal_name: &str,
    observed: &RecordedObservation,
) -> Result<()> {
    crate::local_release_command::reconcile_observations(
        artifact_root,
        journal_name,
        &[observed.request().name()],
        std::slice::from_ref(observed),
        |obs| Ok(obs.request().name().to_owned()),
    )?;
    Ok(())
}

fn installed_binary_path(root: &Path, bin_name: &str) -> PathBuf {
    let mut binary = bin_name.to_owned();
    binary.push_str(std::env::consts::EXE_SUFFIX);
    root.join("bin").join(binary)
}

fn write_registry_config(
    cargo_home: &TempDir,
    index_url: &str,
    index_dir: &Path,
    dl_url: &str,
) -> Result<()> {
    let config = format!(
        r#"[registries.{REGISTRY_NAME}]
index = "{index_url}"
"#
    );
    let config_path = cargo_home.path().join("config.toml");
    fs::write(&config_path, config)
        .with_context(|| format!("writing {}", config_path.display()))?;

    let config_json = registry_config_json(dl_url);
    fs::write(index_dir.join("config.json"), config_json)
        .context("writing registry config.json")?;
    Ok(())
}

fn registry_config_json(dl_url: &str) -> String {
    format!("{{\"dl\":\"{dl_url}\",\"api\":null}}\n")
}

const HTTP_STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
// After the child is reaped its pipes reach EOF, so readers finish almost
// immediately; this is only the bound for a descendant holding a pipe open.
// 100ms was short enough for a descheduled reader thread to lose its final
// bytes on a loaded runner (#1233).
const HTTP_READER_SETTLE: std::time::Duration = std::time::Duration::from_secs(5);
const HTTP_PORT_LINE_LIMIT: usize = 64;
const HTTP_STDERR_LIMIT: usize = 8192;

#[derive(Clone, Copy)]
struct ServerStartupLimits {
    timeout: std::time::Duration,
    port_line_bytes: usize,
    stderr_bytes: usize,
}

impl Default for ServerStartupLimits {
    fn default() -> Self {
        Self {
            timeout: HTTP_STARTUP_TIMEOUT,
            port_line_bytes: HTTP_PORT_LINE_LIMIT,
            stderr_bytes: HTTP_STDERR_LIMIT,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct ServerStderr {
    bytes: Vec<u8>,
    truncated: bool,
    complete: bool,
    read_error: Option<String>,
}

/// Owns the direct child from spawn through every startup/teardown path.
/// Reader threads retain bounded storage and are never joined while blocked on
/// pipes inherited by another process; cleanup owns only this child.
struct HttpServer {
    child: Child,
    stderr: std::sync::Arc<std::sync::Mutex<ServerStderr>>,
    readers: Vec<std::thread::JoinHandle<()>>,
    stopped: bool,
}

#[derive(Debug)]
enum ServerHandshake {
    Line(Vec<u8>),
    Oversized,
    Eof,
    ReadError(String),
}

#[derive(Debug)]
enum ServerStartupProblem {
    Exited,
    PrematureEof,
    Timeout,
    MalformedPort(Vec<u8>),
    OversizedPort,
    ReadError(String),
}

impl std::fmt::Display for ServerStartupProblem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exited => formatter.write_str("child exited before startup completed"),
            Self::PrematureEof => formatter.write_str("premature EOF before port line"),
            Self::Timeout => formatter.write_str("timed out awaiting port line"),
            Self::MalformedPort(line) => write!(
                formatter,
                "malformed port line {:?}",
                String::from_utf8_lossy(line)
            ),
            Self::OversizedPort => formatter.write_str("oversized port line"),
            Self::ReadError(error) => write!(formatter, "reading port line failed: {error}"),
        }
    }
}

#[derive(Default)]
struct ServerShutdown {
    status: Option<std::process::ExitStatus>,
    kill_requested: bool,
    cleanup_error: Option<String>,
}

impl ServerShutdown {
    fn classify(&self, problem: ServerStartupProblem) -> ServerStartupProblem {
        // EOF may arrive before the OS publishes the exit status.
        let observed_failure = self.status.is_some_and(|status| {
            let could_be_cleanup = self.kill_requested;
            #[cfg(unix)]
            let could_be_cleanup = {
                use std::os::unix::process::ExitStatusExt;
                // Child::kill sends SIGKILL. Any other termination is independent.
                could_be_cleanup && status.signal() == Some(libc::SIGKILL)
            };
            !status.success() && !could_be_cleanup
        });
        if matches!(problem, ServerStartupProblem::PrematureEof) && observed_failure {
            ServerStartupProblem::Exited
        } else {
            problem
        }
    }
}

#[derive(Debug)]
struct ServerStartupError {
    #[cfg(test)]
    observation: tests::ChildObservation,
    program: std::ffi::OsString,
    pid: u32,
    problem: ServerStartupProblem,
    status: Option<std::process::ExitStatus>,
    stderr: ServerStderr,
    cleanup_error: Option<String>,
}

impl std::fmt::Display for ServerStartupError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "local registry server {:?} (pid {}) startup failed: {}; exit status: {:?}; stderr{}{}: {}",
            self.program,
            self.pid,
            self.problem,
            self.status,
            if self.stderr.truncated {
                " [truncated]"
            } else {
                ""
            },
            if !self.stderr.complete {
                " [incomplete]"
            } else {
                ""
            },
            String::from_utf8_lossy(&self.stderr.bytes)
        )?;
        if let Some(error) = &self.stderr.read_error {
            write!(formatter, "; stderr read error: {error}")?;
        }
        if let Some(error) = &self.cleanup_error {
            write!(formatter, "; child cleanup error: {error}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ServerStartupError {}

impl HttpServer {
    fn new(
        child: Child,
        limits: ServerStartupLimits,
    ) -> Result<(Self, std::sync::mpsc::Receiver<ServerHandshake>)> {
        let mut server = Self {
            child,
            stderr: Default::default(),
            readers: Vec::new(),
            stopped: false,
        };
        let stdout = server
            .child
            .stdout
            .take()
            .context("missing registry child stdout pipe")?;
        let stderr = server
            .child
            .stderr
            .take()
            .context("missing registry child stderr pipe")?;
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        server.readers.push(
            std::thread::Builder::new()
                .name("registry-stdout".into())
                .spawn(move || {
                    drain_server_stdout(stdout, sender, limits.port_line_bytes);
                })
                .context("starting registry stdout reader")?,
        );
        let captured = server.stderr.clone();
        server.readers.push(
            std::thread::Builder::new()
                .name("registry-stderr".into())
                .spawn(move || {
                    drain_server_stderr(stderr, captured, limits.stderr_bytes);
                })
                .context("starting registry stderr reader")?,
        );
        Ok((server, receiver))
    }

    fn stop_and_reap(&mut self) -> (Option<std::process::ExitStatus>, Option<String>) {
        let shutdown = self.shutdown();
        (shutdown.status, shutdown.cleanup_error)
    }

    fn shutdown(&mut self) -> ServerShutdown {
        if self.stopped {
            return ServerShutdown::default();
        }
        let mut errors = Vec::new();
        let kill_requested = match self.child.try_wait() {
            Ok(status) => status.is_none(),
            Err(error) => {
                errors.push(format!("try_wait: {error}"));
                true
            }
        };
        if kill_requested && let Err(error) = self.child.kill() {
            errors.push(format!("kill: {error}"));
        }
        let status = match self.child.wait() {
            Ok(status) => Some(status),
            Err(error) => {
                errors.push(format!("wait: {error}"));
                None
            }
        };
        self.stopped = true;
        // A descendant could hold either pipe open. Never turn bounded startup
        // into an unbounded join; unfinished readers own no unbounded buffers.
        let deadline = std::time::Instant::now() + HTTP_READER_SETTLE;
        while self.readers.iter().any(|reader| !reader.is_finished())
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        for reader in self.readers.drain(..) {
            if reader.is_finished() {
                let _ = reader.join();
            }
        }
        ServerShutdown {
            status,
            kill_requested,
            cleanup_error: (!errors.is_empty()).then(|| errors.join("; ")),
        }
    }

    fn startup_failure(
        &mut self,
        program: std::ffi::OsString,
        problem: ServerStartupProblem,
    ) -> anyhow::Error {
        let pid = self.child.id();
        #[cfg(test)]
        let observation = tests::ChildObservation::capture(&self.child);
        let shutdown = self.shutdown();
        let stderr = self
            .stderr
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        ServerStartupError {
            #[cfg(test)]
            observation,
            program,
            pid,
            problem: shutdown.classify(problem),
            status: shutdown.status,
            stderr,
            cleanup_error: shutdown.cleanup_error,
        }
        .into()
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.stop_and_reap();
    }
}

fn drain_server_stdout(
    mut stdout: impl Read,
    sender: std::sync::mpsc::SyncSender<ServerHandshake>,
    limit: usize,
) {
    let mut line = Vec::new();
    let mut pending = true;
    let mut buffer = [0u8; 1024];
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => {
                if pending {
                    let _ = sender.try_send(ServerHandshake::Eof);
                }
                return;
            }
            Ok(count) if pending => {
                for byte in &buffer[..count] {
                    if *byte == b'\n' {
                        let _ = sender.try_send(ServerHandshake::Line(std::mem::take(&mut line)));
                        pending = false;
                        break;
                    }
                    if line.len() == limit {
                        let _ = sender.try_send(ServerHandshake::Oversized);
                        pending = false;
                        line.clear();
                        break;
                    }
                    line.push(*byte);
                }
            }
            Ok(_) => {} // Keep draining without retaining post-handshake stdout.
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                if pending {
                    let _ = sender.try_send(ServerHandshake::ReadError(error.to_string()));
                }
                return;
            }
        }
    }
}

fn drain_server_stderr(
    mut stderr: impl Read,
    captured: std::sync::Arc<std::sync::Mutex<ServerStderr>>,
    limit: usize,
) {
    let mut buffer = [0u8; 4096];
    loop {
        match stderr.read(&mut buffer) {
            Ok(0) => {
                captured
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .complete = true;
                return;
            }
            Ok(count) => {
                let mut output = captured.lock().unwrap_or_else(|poison| poison.into_inner());
                let retain = count.min(limit.saturating_sub(output.bytes.len()));
                output.bytes.extend_from_slice(&buffer[..retain]);
                output.truncated |= retain != count;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                captured
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .read_error = Some(error.to_string());
                return;
            }
        }
    }
}

fn wait_for_server(
    mut server: HttpServer,
    receiver: std::sync::mpsc::Receiver<ServerHandshake>,
    program: std::ffi::OsString,
    limits: ServerStartupLimits,
) -> Result<(HttpServer, u16)> {
    let deadline = std::time::Instant::now() + limits.timeout;
    loop {
        match server.child.try_wait() {
            Ok(Some(_)) => {
                return Err(server.startup_failure(program, ServerStartupProblem::Exited));
            }
            Err(error) => {
                return Err(server
                    .startup_failure(program, ServerStartupProblem::ReadError(error.to_string())));
            }
            Ok(None) => {}
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(server.startup_failure(program, ServerStartupProblem::Timeout));
        }
        match receiver.recv_timeout(remaining.min(std::time::Duration::from_millis(10))) {
            Ok(ServerHandshake::Line(mut line)) => {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                let port = if !line.is_empty() && line.iter().all(u8::is_ascii_digit) {
                    std::str::from_utf8(&line)
                        .ok()
                        .and_then(|text| text.parse::<u16>().ok())
                        .filter(|port| *port != 0)
                } else {
                    None
                };
                let Some(port) = port else {
                    return Err(
                        server.startup_failure(program, ServerStartupProblem::MalformedPort(line))
                    );
                };
                match server.child.try_wait() {
                    Ok(None) => return Ok((server, port)),
                    Ok(Some(_)) => {
                        return Err(server.startup_failure(program, ServerStartupProblem::Exited));
                    }
                    Err(error) => {
                        return Err(server.startup_failure(
                            program,
                            ServerStartupProblem::ReadError(error.to_string()),
                        ));
                    }
                }
            }
            Ok(handshake) => {
                // EOF can race the child's exit notification. Give a process
                // that just closed stdout a short, bounded chance to expose
                // its real exit status before deciding it is still running.
                if matches!(handshake, ServerHandshake::Eof) {
                    let settle = std::time::Instant::now() + std::time::Duration::from_millis(50);
                    loop {
                        match server.child.try_wait() {
                            Ok(Some(status)) if !status.success() => {
                                return Err(
                                    server.startup_failure(program, ServerStartupProblem::Exited)
                                );
                            }
                            Ok(Some(_)) => break,
                            Err(error) => {
                                return Err(server.startup_failure(
                                    program,
                                    ServerStartupProblem::ReadError(error.to_string()),
                                ));
                            }
                            Ok(None) if std::time::Instant::now() < settle => {
                                std::thread::sleep(std::time::Duration::from_millis(1));
                            }
                            Ok(None) => break,
                        }
                    }
                }
                let problem = match handshake {
                    ServerHandshake::Eof => ServerStartupProblem::PrematureEof,
                    ServerHandshake::Oversized => ServerStartupProblem::OversizedPort,
                    ServerHandshake::ReadError(error) => ServerStartupProblem::ReadError(error),
                    ServerHandshake::Line(_) => unreachable!(),
                };
                return Err(server.startup_failure(program, problem));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(server.startup_failure(program, ServerStartupProblem::PrematureEof));
            }
        }
    }
}

fn start_server_commands(
    commands: impl IntoIterator<Item = Command>,
    limits: ServerStartupLimits,
) -> Result<(HttpServer, u16)> {
    let mut absent = Vec::new();
    for mut command in commands {
        let program = command.get_program().to_owned();
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Some(root) = command.get_current_dir()
                    && !root.is_dir()
                {
                    return Err(error).with_context(|| {
                        format!("registry directory {} unavailable", root.display())
                    });
                }
                absent.push(program);
                continue;
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("spawning local registry interpreter {program:?}"));
            }
        };
        let (server, receiver) = HttpServer::new(child, limits)?;
        return wait_for_server(server, receiver, program, limits);
    }
    bail!("local registry interpreter not found; tried {absent:?} (python3 or python required)")
}

fn start_http_server(registry_root: &Path) -> Result<(HttpServer, u16)> {
    let registry_root = fs::canonicalize(registry_root)
        .with_context(|| format!("canonicalizing {}", registry_root.display()))?;
    // The root stays filesystem data. No display/lossy conversion or source
    // interpolation; current_dir preserves native platform path boundaries.
    const SCRIPT: &str = r#"import http.server, socketserver
with socketserver.TCPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler) as httpd:
    print(httpd.server_address[1], flush=True)
    httpd.serve_forever()
"#;
    start_server_commands(
        ["python3", "python"].map(|python| {
            let mut command = Command::new(python);
            command
                .arg("-u")
                .arg("-c")
                .arg(SCRIPT)
                .current_dir(&registry_root);
            command
        }),
        ServerStartupLimits::default(),
    )
}

impl Drop for IsolatedRegistry {
    fn drop(&mut self) {
        // Stop the server before the registry directories are removed.
        self.http_server.take();
    }
}

fn write_registry_credentials(cargo_home: &TempDir) -> Result<()> {
    let credentials = format!(
        r#"[registries.{REGISTRY_NAME}]
token = "local"
"#
    );
    let credentials_path = cargo_home.path().join("credentials.toml");
    fs::write(&credentials_path, credentials)
        .with_context(|| format!("writing {}", credentials_path.display()))?;
    Ok(())
}

fn package_crate(
    workspace_root: &Path,
    cargo_home: &Path,
    target_dir: &Path,
    crate_name: &str,
    ordered_crates: &[String],
    metadata: &CargoMetadata,
) -> Result<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsStr::new("cargo").to_owned());
    let mut command = Command::new(cargo);
    command
        .args(["package", "-p", crate_name, "--allow-dirty", "--no-verify"])
        .current_dir(workspace_root)
        .envs(cargo_directories(cargo_home, target_dir));

    for patch_arg in
        package_patch_config_args(workspace_root, crate_name, ordered_crates, metadata)?
    {
        command.arg("--config").arg(patch_arg);
    }

    let status = command
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("running cargo package -p {crate_name}"))?;
    if !status.success() {
        bail!("cargo package -p {crate_name} failed with status {status}");
    }

    let expected_version = metadata
        .packages
        .iter()
        .find(|pkg| pkg.name == crate_name)
        .with_context(|| format!("crate `{crate_name}` missing from cargo metadata"))?
        .version
        .clone();
    let expected_file = format!("{crate_name}-{expected_version}.crate");
    let package_dir = target_dir.join("package");
    let crate_path = fs::read_dir(&package_dir)
        .with_context(|| format!("reading {}", package_dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == expected_file)
        })
        .with_context(|| {
            format!(
                "packaged .crate for `{crate_name}` not found under {}",
                package_dir.display()
            )
        })?;
    Ok(crate_path)
}

fn package_patch_config_args(
    workspace_root: &Path,
    crate_name: &str,
    ordered_crates: &[String],
    metadata: &CargoMetadata,
) -> Result<Vec<String>> {
    let mut args = Vec::new();
    for sibling in ordered_crates {
        if sibling == crate_name {
            continue;
        }
        let Some(package) = metadata.packages.iter().find(|pkg| pkg.name == *sibling) else {
            continue;
        };
        let manifest_path = Path::new(&package.manifest_path);
        let package_dir = manifest_path
            .parent()
            .with_context(|| format!("missing parent for {}", manifest_path.display()))?;
        let package_dir = fs::canonicalize(package_dir)?;
        let canonical_workspace = fs::canonicalize(workspace_root)?;
        let relative = package_dir
            .strip_prefix(&canonical_workspace)
            .with_context(|| {
                format!(
                    "package path {} is outside workspace {}",
                    package_dir.display(),
                    workspace_root.display()
                )
            })?;
        let relative = relative.to_string_lossy().replace('\\', "/");
        args.push(format!("patch.crates-io.{}.path=\"{relative}\"", sibling));
    }
    Ok(args)
}

fn packaged_manifest_text(crate_path: &Path) -> Result<String> {
    let manifest_member = packaged_manifest_member(crate_path)?;
    // Pass the package basename to tar and let the native launcher resolve
    // its directory. A bare archive name already resolves in the inherited cwd.
    let name = crate_path
        .file_name()
        .context("packaged crate has no file name")?;
    let mut tar = Command::new("tar");
    tar.args(["-xOf"]).arg(name).arg("--").arg(&manifest_member);
    if let Some(parent) = crate_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        tar.current_dir(parent);
    }
    let output = tar
        .output()
        .context("extracting Cargo.toml from packaged crate via tar")?;
    if !output.status.success() {
        bail!(
            "failed to extract Cargo.toml from {}: {}",
            crate_path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    String::from_utf8(output.stdout).context("decoding extracted Cargo.toml")
}

fn packaged_manifest_member(crate_path: &Path) -> Result<String> {
    provenance::archive_manifest_member(crate_path)
}

const DEPENDENCY_TABLE_NAMES: [&str; 3] =
    ["dependencies", "dev-dependencies", "build-dependencies"];

/// The package a dependency spec actually refers to: the `package` field
/// for renamed dependencies, otherwise the TOML key.
fn dependency_actual_package_name<'a>(key: &'a str, spec: &'a toml::Value) -> &'a str {
    spec.as_table()
        .and_then(|table| table.get("package"))
        .and_then(toml::Value::as_str)
        .unwrap_or(key)
}

/// Every dependency table in a manifest: the top-level normal/build/dev
/// tables plus target-specific ones.
fn dependency_tables(
    root: &toml::map::Map<String, toml::Value>,
) -> Result<Vec<&toml::map::Map<String, toml::Value>>> {
    let mut tables = Vec::new();
    for name in DEPENDENCY_TABLE_NAMES {
        if let Some(value) = root.get(name) {
            tables.push(
                value
                    .as_table()
                    .with_context(|| format!("`{name}` must be a dependency table"))?,
            );
        }
    }
    if let Some(value) = root.get("target") {
        let targets = value.as_table().context("`target` must be a table")?;
        for (target, value) in targets {
            let target_table = value
                .as_table()
                .with_context(|| format!("`target.{target}` must be a table"))?;
            for name in DEPENDENCY_TABLE_NAMES {
                if let Some(value) = target_table.get(name) {
                    tables.push(value.as_table().with_context(|| {
                        format!("`target.{target}.{name}` must be a dependency table")
                    })?);
                }
            }
        }
    }
    for table in &tables {
        for (name, spec) in *table {
            match spec {
                toml::Value::String(_) => {}
                toml::Value::Table(fields) => {
                    for key in ["package", "version", "registry", "path"] {
                        if let Some(value) = fields.get(key)
                            && !value.is_str()
                        {
                            bail!("dependency `{name}` field `{key}` must be a string");
                        }
                    }
                }
                _ => bail!("dependency `{name}` must be a version string or table"),
            }
        }
    }
    Ok(tables)
}

fn manifest_contains_path_dependency(manifest: &str) -> bool {
    // Structural scan over every dependency table. Unparseable manifests
    // fail closed: a receipt must never pass on content it cannot inspect.
    let Ok(value) = manifest.parse::<toml::Value>() else {
        return true;
    };
    let Some(root) = value.as_table() else {
        return true;
    };
    let Ok(tables) = dependency_tables(root) else {
        return true;
    };
    tables
        .into_iter()
        .flat_map(|deps| deps.values())
        .any(|spec| {
            spec.as_table()
                .is_some_and(|table| table.contains_key("path"))
        })
}

/// Expected co-release pins: package name to the exact published version
/// from the single release graph (via cargo metadata, not a second list).
fn expected_release_versions(
    metadata: &CargoMetadata,
    ordered_crates: &[String],
) -> Result<BTreeMap<String, String>> {
    ordered_crates
        .iter()
        .map(|crate_name| {
            let version = metadata
                .packages
                .iter()
                .find(|pkg| pkg.name == *crate_name)
                .with_context(|| format!("crate `{crate_name}` missing from cargo metadata"))?
                .version
                .clone();
            Ok((crate_name.clone(), version))
        })
        .collect()
}

/// Structural isolation verdict over a parsed manifest: every dependency
/// table (normal, build, dev, and target-specific) is inspected. Co-release
/// edges are resolved by actual package name (`package`, else the TOML key)
/// and must carry no source-checkout path plus the exact local
/// version/registry. Unparseable manifests fail closed. Empty means isolated.
fn manifest_isolation_violations(
    manifest: &str,
    expected: &BTreeMap<String, String>,
) -> Vec<String> {
    let Ok(value) = manifest.parse::<toml::Value>() else {
        return vec!["manifest is not parseable TOML; failing closed".to_string()];
    };
    let Some(root) = value.as_table() else {
        return vec!["manifest root is not a TOML table; failing closed".to_string()];
    };
    let mut violations = Vec::new();
    for directive in ["patch", "replace"] {
        if root.contains_key(directive) {
            violations.push(format!(
                "registry-only manifest cannot contain [{directive}]"
            ));
        }
    }
    let tables = match dependency_tables(root) {
        Ok(tables) => tables,
        Err(error) => return vec![format!("invalid dependency structure: {error:#}")],
    };
    for deps in tables {
        for (name, spec) in deps {
            if spec
                .as_table()
                .is_some_and(|table| table.contains_key("path"))
            {
                violations.push(format!(
                    "dependency `{name}` retains a path dependency; expected an `{REGISTRY_NAME}` registry pin"
                ));
            }
            let actual = dependency_actual_package_name(name, spec);
            let Some(expected_version) = expected.get(actual) else {
                continue;
            };
            if let Err(error) = reject_git_source_for_registry_pin(spec) {
                violations.push(format!("dependency `{name}` (package `{actual}`): {error}"));
                continue;
            }
            let (registry, version) = dependency_registry_and_version(spec);
            let exact_requirement = format!("={expected_version}");
            if registry == Some(REGISTRY_NAME) && version == Some(exact_requirement.as_str()) {
                continue;
            }
            violations.push(format!(
                "dependency `{name}` (package `{actual}`) must pin version \
                 \"={expected_version}\" from registry \"{REGISTRY_NAME}\"; found registry {} version {}",
                registry.map_or("missing".to_string(), |r| format!("\"{r}\"")),
                version.map_or("missing".to_string(), |v| format!("\"{v}\"")),
            ));
        }
    }
    violations
}

fn dependency_registry_and_version(spec: &toml::Value) -> (Option<&str>, Option<&str>) {
    match spec {
        toml::Value::String(version) => (None, Some(version.as_str())),
        toml::Value::Table(table) => (
            table.get("registry").and_then(toml::Value::as_str),
            table.get("version").and_then(toml::Value::as_str),
        ),
        _ => (None, None),
    }
}

fn inject_registry_deps_into_crate(
    crate_path: &Path,
    expected_versions: &BTreeMap<String, String>,
    lock: Option<&str>,
) -> Result<()> {
    let manifest_member = packaged_manifest_member(crate_path)?;
    let manifest = packaged_manifest_text(crate_path)?;
    let updated = inject_registry_into_manifest(&manifest, expected_versions)?;
    if updated == manifest && lock.is_none() {
        return Ok(());
    }
    repack_crate_with_manifest(crate_path, &manifest_member, &updated, lock)
}

fn inject_registry_into_manifest(
    manifest: &str,
    expected_versions: &BTreeMap<String, String>,
) -> Result<String> {
    let mut value: toml::Value = manifest
        .parse()
        .context("parsing packaged manifest for registry injection")?;
    let root = value
        .as_table_mut()
        .context("packaged manifest root must be a table")?;

    dependency_tables(root)?;
    for table_name in DEPENDENCY_TABLE_NAMES {
        let Some(deps) = root.get_mut(table_name).and_then(toml::Value::as_table_mut) else {
            continue;
        };
        for (name, spec) in deps.iter_mut() {
            let actual = dependency_actual_package_name(name, spec).to_string();
            if let Some(version) = expected_versions.get(&actual) {
                *spec = registry_pinned_dependency_spec(spec, version)?;
            }
        }
    }

    if let Some(target) = root.get_mut("target").and_then(toml::Value::as_table_mut) {
        let target_keys = target.keys().cloned().collect::<Vec<_>>();
        for target_key in target_keys {
            let Some(target_table) = target
                .get_mut(&target_key)
                .and_then(toml::Value::as_table_mut)
            else {
                continue;
            };
            for table_name in DEPENDENCY_TABLE_NAMES {
                let Some(deps) = target_table
                    .get_mut(table_name)
                    .and_then(toml::Value::as_table_mut)
                else {
                    continue;
                };
                for (name, spec) in deps.iter_mut() {
                    let actual = dependency_actual_package_name(name, spec).to_string();
                    if let Some(version) = expected_versions.get(&actual) {
                        *spec = registry_pinned_dependency_spec(spec, version)?;
                    }
                }
            }
        }
    }

    toml::to_string(&value).context("serializing registry-pinned packaged manifest")
}

fn reject_git_source_for_registry_pin(spec: &toml::Value) -> Result<()> {
    if let Some(table) = spec.as_table() {
        for field in ["git", "rev", "branch", "tag"] {
            if table.contains_key(field) {
                bail!("co-release registry pin cannot retain Git source field `{field}`");
            }
        }
    }
    Ok(())
}

fn registry_pinned_dependency_spec(
    spec: &toml::Value,
    expected_version: &str,
) -> Result<toml::Value> {
    reject_git_source_for_registry_pin(spec)?;
    let mut table = match spec {
        toml::Value::String(version) => {
            let mut table = toml::map::Map::new();
            table.insert("version".to_string(), toml::Value::String(version.clone()));
            table
        }
        toml::Value::Table(table) => table.clone(),
        _ => bail!("unsupported dependency spec in packaged manifest"),
    };
    let original = table
        .get("version")
        .and_then(toml::Value::as_str)
        .context("co-release dependency must declare a version requirement")?;
    let requirement =
        semver::VersionReq::parse(original).context("invalid co-release version requirement")?;
    let version =
        semver::Version::parse(expected_version).context("invalid metadata package version")?;
    if !requirement.matches(&version) {
        bail!(
            "co-release requirement `{original}` does not admit selected local version `{expected_version}`"
        );
    }
    table.insert(
        "version".to_string(),
        toml::Value::String(format!("={expected_version}")),
    );
    // A registry pin must not carry a source-checkout path: the rewritten
    // edge resolves from the local registry, never from a relative path.
    table.remove("path");
    table.insert(
        "registry".to_string(),
        toml::Value::String(REGISTRY_NAME.to_string()),
    );
    Ok(toml::Value::Table(table))
}

fn repack_crate_with_manifest(
    crate_path: &Path,
    manifest_member: &str,
    manifest: &str,
    lock: Option<&str>,
) -> Result<()> {
    let extract_dir = tempfile::Builder::new()
        .prefix("adze-local-crate-repack-")
        .tempdir()
        .context("creating crate repack extraction directory")?;
    let expected_root = manifest_member
        .split_once('/')
        .context("packaged manifest has no package root")?
        .0;
    provenance::extract_package_to(crate_path, extract_dir.path(), expected_root)?;

    let manifest_path = extract_dir.path().join(manifest_member);
    fs::write(&manifest_path, manifest).with_context(|| {
        format!(
            "writing registry-pinned manifest to {}",
            manifest_path.display()
        )
    })?;

    let crate_root = manifest_path
        .parent()
        .with_context(|| format!("missing crate root for {}", manifest_path.display()))?;
    if let Some(lock) = lock {
        fs::write(crate_root.join("Cargo.lock"), lock)?;
    }
    let crate_root_name = crate_root
        .file_name()
        .and_then(OsStr::to_str)
        .with_context(|| format!("missing crate root name for {}", crate_root.display()))?;

    let repacked_path = crate_path.with_extension("crate.repacked");
    // Keep the staged output beside the destination for same-volume replacement.
    let repacked = File::create(&repacked_path)
        .with_context(|| format!("creating {}", repacked_path.display()))?;
    let status = Command::new("tar")
        .current_dir(extract_dir.path())
        .stdout(repacked)
        .args(["-czf", "-", "--"])
        .arg(crate_root_name)
        .status()
        .with_context(|| format!("repacking {}", crate_path.display()))?;
    if !status.success() {
        bail!("failed to repack {}", crate_path.display());
    }
    fs::rename(&repacked_path, crate_path).with_context(|| {
        format!(
            "replacing {} with registry-pinned package",
            crate_path.display()
        )
    })?;
    Ok(())
}

fn sha256_hex_file(path: &Path) -> Result<String> {
    let mut file =
        File::open(path).with_context(|| format!("opening {} for checksum", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .with_context(|| format!("reading {} for checksum", path.display()))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
fn sha256_hex(bytes: &[u8]) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[derive(Debug, Clone, Deserialize)]
struct CargoMetadata {
    packages: Vec<CargoPackage>,
    #[serde(default)]
    workspace_members: Vec<String>,
    #[serde(default)]
    workspace_root: String,
    #[serde(default)]
    resolve: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoPackage {
    #[serde(default)]
    id: String,
    name: String,
    version: String,
    manifest_path: String,
    #[serde(default)]
    links: Option<String>,
    features: BTreeMap<String, Vec<String>>,
    dependencies: Vec<CargoDependency>,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoDependency {
    name: String,
    #[serde(default)]
    rename: Option<String>,
    req: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    optional: bool,
    #[serde(rename = "uses_default_features")]
    default_features: bool,
    target: Option<String>,
    kind: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    registry: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

fn load_cargo_metadata(workspace_root: &Path, target: &Path) -> Result<CargoMetadata> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsStr::new("cargo").to_owned());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(workspace_root)
        .envs(cargo_build_dirs(target))
        .output()
        .context("running cargo metadata --format-version 1 --locked")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    serde_json::from_slice(&output.stdout).context("parsing cargo metadata output")
}

fn check_selected_versions(
    expected_versions: &BTreeMap<String, String>,
    selected: &str,
) -> Result<()> {
    semver::Version::parse(selected).context("selected release version must be exact semver")?;
    for (name, version) in expected_versions {
        if version != selected {
            bail!(
                "selected release version `{selected}` does not match `{name}` version `{version}`"
            );
        }
    }
    Ok(())
}

fn served_metadata_output(
    manifest: &Path,
    cargo_home: &Path,
    target_dir: &Path,
) -> Result<std::process::Output> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsStr::new("cargo").to_owned());
    Command::new(cargo)
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(manifest)
        .current_dir(manifest.parent().context("served manifest has no parent")?)
        .envs(cargo_directories(cargo_home, target_dir))
        .output()
        .context("interpreting exact served manifest with cargo metadata --no-deps")
}

fn validate_served_metadata(
    raw: &[u8],
    manifest: &Path,
    name: &str,
    version: &str,
    expected_versions: &BTreeMap<String, String>,
    local_index_url: &str,
) -> Result<CargoPackage> {
    let mut metadata: CargoMetadata =
        serde_json::from_slice(raw).context("parsing served metadata")?;
    if metadata.resolve.is_some()
        || metadata.packages.len() != 1
        || metadata.workspace_members.len() != 1
    {
        bail!("served metadata must describe exactly one root package without a resolve graph");
    }
    let package = metadata
        .packages
        .pop()
        .context("served root package absent")?;
    if package.name != name
        || package.version != version
        || package.id.is_empty()
        || metadata.workspace_members[0] != package.id
        || fs::canonicalize(&package.manifest_path)? != fs::canonicalize(manifest)?
        || fs::canonicalize(&metadata.workspace_root)?
            != fs::canonicalize(manifest.parent().context("served manifest has no parent")?)?
    {
        bail!("served metadata root identity does not match the exact selected archive manifest");
    }
    for dependency in &package.dependencies {
        if !dependency_counts_for_index(dependency) {
            bail!(
                "unsupported dependency kind in served metadata for `{}`",
                dependency.name
            );
        }
        if dependency.path.is_some() {
            bail!(
                "served metadata contains path dependency `{}`",
                dependency.name
            );
        }
        if let Some(selected) = expected_versions.get(&dependency.name) {
            if dependency.registry.as_deref() != Some(local_index_url)
                || dependency.source.as_deref() != Some(local_index_url)
                || dependency.req != format!("={selected}")
            {
                bail!(
                    "served dependency `{}` does not name the exact selected local registry/version",
                    dependency.name
                );
            }
        } else {
            let source_is_crates_io = matches!(
                dependency.source.as_deref(),
                Some("registry+https://github.com/rust-lang/crates.io-index")
                    | Some("sparse+https://index.crates.io/")
            );
            let registry_is_crates_io = matches!(
                dependency.registry.as_deref(),
                None | Some("https://github.com/rust-lang/crates.io-index")
                    | Some("sparse+https://index.crates.io/")
            );
            if !source_is_crates_io || !registry_is_crates_io {
                bail!(
                    "served dependency `{}` has an unsupported or unknown registry/Git origin",
                    dependency.name
                );
            }
        }
    }
    Ok(package)
}

fn split_index_features(
    features: &BTreeMap<String, Vec<String>>,
) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) {
    let mut v1 = BTreeMap::new();
    let mut v2 = BTreeMap::new();
    for (name, values) in features {
        if values
            .iter()
            .any(|v| v.contains("dep:") || v.contains("?/"))
        {
            v2.insert(name.clone(), values.clone());
        } else {
            v1.insert(name.clone(), values.clone());
        }
    }
    (v1, v2)
}

fn write_sparse_index_entry(
    index_dir: &Path,
    package: &CargoPackage,
    expected_versions: &BTreeMap<String, String>,
    checksum: &str,
) -> Result<()> {
    let index_file = sparse_index_file(index_dir, &package.name);
    if let Some(parent) = index_file.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }

    let deps = package
        .dependencies
        .iter()
        .filter(|dep| dependency_counts_for_index(dep))
        .map(|dep| index_dependency(dep, expected_versions))
        .collect::<Result<Vec<_>>>()?;

    let mut entry = Map::new();
    entry.insert("name".to_string(), Value::String(package.name.clone()));
    entry.insert("vers".to_string(), Value::String(package.version.clone()));
    entry.insert(
        "deps".to_string(),
        serde_json::to_value(deps).context("serializing index dependencies")?,
    );
    entry.insert("cksum".to_string(), Value::String(checksum.to_string()));
    let (features, features2) = split_index_features(&package.features);
    entry.insert(
        "features".to_string(),
        serde_json::to_value(&features).context("serializing crate features")?,
    );
    if !features2.is_empty() {
        entry.insert("v".to_string(), Value::from(2));
        entry.insert(
            "features2".to_string(),
            serde_json::to_value(&features2).context("serializing crate features2")?,
        );
    }
    if let Some(links) = &package.links {
        entry.insert("links".to_string(), Value::String(links.clone()));
    }
    entry.insert("yanked".to_string(), Value::Bool(false));

    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&index_file)
        .with_context(|| format!("opening {}", index_file.display()))?;
    serde_json::to_writer(&mut file, &entry).context("writing sparse index entry")?;
    file.write_all(b"\n")
        .context("terminating sparse index entry")?;
    Ok(())
}

pub(crate) fn sparse_index_file(index_dir: &Path, crate_name: &str) -> PathBuf {
    let lower = crate_name.to_ascii_lowercase();
    match lower.len() {
        1 => index_dir.join("1").join(&lower),
        2 => index_dir.join("2").join(&lower),
        3 => index_dir.join("3").join(&lower[..1]).join(&lower),
        _ => index_dir.join(&lower[..2]).join(&lower[2..4]).join(&lower),
    }
}

fn dependency_counts_for_index(dep: &CargoDependency) -> bool {
    // The index must list dev deps too: features may reference them
    // (e.g. `ts-compat = ["adze-example/ts-compat"]`), and Cargo rejects
    // an entry whose features name a dep that is not in `deps`.
    matches!(
        dep.kind.as_deref(),
        None | Some("normal") | Some("build") | Some("dev")
    )
}

fn index_dependency(
    dep: &CargoDependency,
    expected_versions: &BTreeMap<String, String>,
) -> Result<Value> {
    let mut dep_entry = Map::new();
    let index_name = dep.rename.as_ref().unwrap_or(&dep.name);
    dep_entry.insert("name".to_string(), Value::String(index_name.clone()));
    let requirement = if let Some(version) = expected_versions.get(&dep.name) {
        let expected =
            semver::Version::parse(version).context("invalid metadata package version")?;
        if !semver::VersionReq::parse(&dep.req)
            .context("invalid index dependency requirement")?
            .matches(&expected)
        {
            bail!(
                "index requirement `{}` does not admit selected local version `{version}`",
                dep.req
            );
        }
        format!("={version}")
    } else {
        dep.req.clone()
    };
    dep_entry.insert("req".to_string(), Value::String(requirement));
    dep_entry.insert(
        "features".to_string(),
        serde_json::to_value(&dep.features).context("serializing dependency features")?,
    );
    dep_entry.insert("optional".to_string(), Value::Bool(dep.optional));
    dep_entry.insert(
        "default_features".to_string(),
        Value::Bool(dep.default_features),
    );
    dep_entry.insert(
        "target".to_string(),
        dep.target
            .as_ref()
            .map(|target| Value::String(target.clone()))
            .unwrap_or(Value::Null),
    );
    dep_entry.insert(
        "kind".to_string(),
        Value::String(dep.kind.clone().unwrap_or_else(|| "normal".to_string())),
    );
    if expected_versions.contains_key(&dep.name) {
        dep_entry.insert("registry".to_string(), Value::Null);
    } else {
        dep_entry.insert(
            "registry".to_string(),
            Value::String("https://github.com/rust-lang/crates.io-index".to_string()),
        );
    }
    if dep.rename.is_some() {
        dep_entry.insert("package".to_string(), Value::String(dep.name.clone()));
    } else {
        dep_entry.insert("package".to_string(), Value::Null);
    }
    Ok(Value::Object(dep_entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn assert_cargo_intent(intent: &Value, home: &Path, target: &Path) {
        let env = intent["request"]["environment"].as_array().unwrap();
        assert_eq!(env.len(), 3);
        for (entry, (name, path)) in env.iter().zip([
            ("CARGO_HOME", home),
            ("CARGO_TARGET_DIR", target),
            ("CARGO_BUILD_BUILD_DIR", target),
        ]) {
            assert_eq!(entry["operation"], "set");
            assert_eq!(entry["name"]["display"], name);
            assert_eq!(entry["value"]["display"], path.to_string_lossy().as_ref());
            assert_eq!(entry["value_redacted"], false);
        }
    }

    #[test]
    fn test_cli_install_executes_locked_request_with_isolated_roots() {
        let mut registry = IsolatedRegistry::new().expect("isolated registry");
        registry.published.push(PublishedCrate {
            name: "adze-cli".into(),
            version: "0.10.0".into(),
            checksum: "fixture".into(),
        });
        // Exercise the real install method without packaging or running Cargo.
        // A child checks argv boundaries and creates the expected installed file.
        let mut command = fake_server_command(
            r#"import os, pathlib, sys
args = sys.argv[1:]
assert args[:-1] == ['install', '--locked', '--registry', 'adze-local', 'adze-cli', '--bin', 'adze fixture', '--version', '0.10.0', '--message-format=json', '--root'], args
assert os.environ['CARGO_HOME'] == os.environ['EXPECTED_CARGO_HOME']
assert os.environ['CARGO_TARGET_DIR'] == os.environ['EXPECTED_TARGET_DIR']
assert os.environ['CARGO_BUILD_BUILD_DIR'] == os.environ['EXPECTED_TARGET_DIR']
binary = pathlib.Path(args[-1]) / 'bin' / ('adze fixture.exe' if os.name == 'nt' else 'adze fixture')
binary.parent.mkdir()
binary.write_text('installed fixture')
"#,
        );
        command
            .env("EXPECTED_CARGO_HOME", registry.cargo_home.path())
            .env("EXPECTED_TARGET_DIR", registry.target_dir.path());
        let install = registry
            .install_cli_with_command("adze-cli", "adze fixture", "0.10.0", command)
            .expect("locked install request");
        assert_eq!(
            fs::read_to_string(install.binary_path()).unwrap(),
            "installed fixture"
        );

        let error = registry
            .install_cli_with_command(
                "adze-cli",
                "adze fixture",
                "0.10.0",
                fake_server_command("import sys; sys.exit(23)"),
            )
            .err()
            .expect("nonzero installer must fail");
        assert!(error.to_string().contains("23"), "{error:#}");
    }

    #[test]
    fn test_registry_directories_use_their_resolved_spelling() {
        let registry = IsolatedRegistry::new().unwrap();
        let target = registry.target_dir.path();
        assert_eq!(
            crate::local_release_command::plain_canonical_path(fs::canonicalize(target).unwrap()),
            target
        );
    }

    #[test]
    fn test_installed_image_rejects_ambiguous_basename_before_cargo() {
        let mut registry = IsolatedRegistry::new().unwrap();
        registry.published.push(PublishedCrate {
            name: "adze-cli".into(),
            version: "0.10.0".into(),
            checksum: "fixture".into(),
        });
        let temp = tempfile::tempdir().unwrap();
        let nonexistent_installer = temp.path().join("missing-installer");
        for name in [
            r"adze\fixture",
            "adze/fixture",
            "adze/",
            "C:adze",
            ".",
            "..",
            "",
        ] {
            let error = registry
                .install_cli_with_command(
                    "adze-cli",
                    name,
                    "0.10.0",
                    Command::new(&nonexistent_installer),
                )
                .err()
                .expect("unsupported name must be refused before running the installer");
            assert!(
                error
                    .to_string()
                    .starts_with("installed CLI binary name must be one unambiguous basename:"),
                "{name:?}: {error:#}"
            );
        }
    }

    fn fixture_installed_image(bytes: &[u8]) -> LocalCliInstall {
        let install_root = tempfile::tempdir().unwrap();
        let binary_path = installed_binary_path(install_root.path(), "adze");
        fs::create_dir(binary_path.parent().unwrap()).unwrap();
        fs::write(&binary_path, bytes).unwrap();
        let image = InstalledImage::capture(install_root.path(), &binary_path).unwrap();
        LocalCliInstall {
            install_root,
            binary_path,
            image,
            cargo: None,
        }
    }

    fn assert_init_refuses_changed_image(install: &LocalCliInstall) {
        let mut registry = IsolatedRegistry::new().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let error = registry
            .init_starter_project(install, workspace.path(), "calc")
            .err()
            .expect("installed path differences must be refused before launch");
        let detail = format!("{error:#}");
        assert!(
            detail.starts_with("checking installed CLI image before init:")
                && detail.contains("image differs from installation"),
            "{detail}"
        );
    }

    #[test]
    fn test_init_refuses_same_length_installed_image_replacement() {
        let original = b"old fixture bytes";
        let install = fixture_installed_image(original);
        let other = install.binary_path().with_extension("replacement");
        let replacement = b"new fixture bytes";
        assert_eq!(original.len(), replacement.len());
        fs::write(&other, replacement).unwrap();
        fs::remove_file(install.binary_path()).unwrap();
        fs::rename(other, install.binary_path()).unwrap();
        assert_init_refuses_changed_image(&install);
    }

    #[test]
    fn test_init_refuses_installed_image_byte_loss() {
        let original = b"old fixture bytes";
        let install = fixture_installed_image(original);
        File::options()
            .write(true)
            .open(install.binary_path())
            .unwrap()
            .set_len((original.len() - 1) as u64)
            .unwrap();
        assert_init_refuses_changed_image(&install);
    }

    #[cfg(unix)]
    fn fixture_installed_image_journey(
        workspace: &Path,
        evidence_root: &Path,
        replace_after_launch: bool,
    ) -> (IsolatedRegistry, LocalCliInstall) {
        fs::write(workspace.join("source.txt"), b"committed source").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "source.txt"][..],
            &["commit", "-qm", "source fixture"][..],
        ] {
            let output = Command::new("git")
                .args([
                    "-c",
                    "user.name=Image fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(workspace)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let mut provenance = provenance::Provenance::create(
            workspace,
            Some(evidence_root),
            "0.10.0",
            &["adze-cli".into()],
        )
        .unwrap();
        let source = provenance.snapshot().unwrap();
        assert!(source.join("source.txt").is_file());
        let mut registry = IsolatedRegistry::new().unwrap();
        registry.provenance = Some(provenance);
        registry.published.push(PublishedCrate {
            name: "adze-cli".into(),
            version: "0.10.0".into(),
            checksum: "fixture".into(),
        });
        let mut installer = fake_server_command(
            r##"import pathlib, sys
binary = pathlib.Path(sys.argv[-1]) / 'bin' / 'adze'
binary.parent.mkdir()
script = b"""#!/bin/sh
set -eu
test "$1" = init
test "$3" = --output
pwd -P
printf '%s\\n' "$CARGO_HOME"
mkdir "$4/$2"
printf '[package]\nname = "calc"\nversion = "0.1.0"\n' > "$4/$2/Cargo.toml"
"""
if sys.argv[1] == 'replace':
    script += b"""printf 'replacement image' > "$0.replacement"
mv -f "$0.replacement" "$0"
exit 0
"""
binary.write_bytes(script)
binary.chmod(0o700)
"##,
        );
        installer.arg(if replace_after_launch {
            "replace"
        } else {
            "keep"
        });
        let install = registry
            .install_cli_with_command("adze-cli", "adze", "0.10.0", installer)
            .unwrap();
        (registry, install)
    }

    #[cfg(unix)]
    fn image_receipt(evidence_root: &Path) -> Value {
        serde_json::from_slice(&fs::read(evidence_root.join("archive-provenance.json")).unwrap())
            .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn test_observed_installed_image_is_retained_without_qualifying_custody() {
        let workspace = tempfile::tempdir().unwrap();
        let evidence = tempfile::tempdir().unwrap();
        let evidence_root = evidence.path().join("retained");
        let (mut registry, install) =
            fixture_installed_image_journey(workspace.path(), &evidence_root, false);
        let installed = image_receipt(&evidence_root);
        let record = &installed["installed_image_observation"];
        assert_eq!(installed["package_first_qualified"], false);
        assert_eq!(record["requested_package"], "adze-cli");
        assert_eq!(record["requested_version"], "0.10.0");
        assert_eq!(record["install_root_relative_path"], "bin/adze");
        assert_eq!(record["matched_after_init_exit_zero"], false);
        assert!(
            record["scope"]
                .as_str()
                .unwrap()
                .contains("neither compiler provenance")
        );
        assert_eq!(
            record["observed_image"],
            serde_json::to_value(&install.image).unwrap()
        );
        let starter = registry
            .init_starter_project(&install, workspace.path(), "calc")
            .unwrap();
        assert!(starter.project_dir.join("Cargo.toml").is_file());
        let observed = image_receipt(&evidence_root);
        let after_init = &observed["installed_image_observation"];
        assert_eq!(after_init["matched_after_init_exit_zero"], true);
        assert_eq!(after_init["observed_image"], record["observed_image"]);
        assert_eq!(observed["package_first_qualified"], false);
    }

    #[cfg(unix)]
    #[test]
    fn test_changed_installed_image_after_exit_zero_retains_failed_baseline() {
        let workspace = tempfile::tempdir().unwrap();
        let evidence = tempfile::tempdir().unwrap();
        let evidence_root = evidence.path().join("retained");
        let (mut registry, install) =
            fixture_installed_image_journey(workspace.path(), &evidence_root, true);
        let installed = image_receipt(&evidence_root);
        let result = registry
            .init_starter_project(&install, workspace.path(), "calc")
            .map(|_| ());
        let error = registry.finish_evidence(result).unwrap_err();
        let detail = format!("{error:#}");
        assert!(
            detail.starts_with("checking installed CLI image after exit-zero init:")
                && detail.contains("image differs from installation"),
            "{detail}"
        );
        assert_eq!(
            fs::read(install.binary_path()).unwrap(),
            b"replacement image"
        );
        let failed = image_receipt(&evidence_root);
        assert_eq!(failed["harness_status"], "failed");
        assert_eq!(failed["error"], detail);
        assert_eq!(failed["package_first_qualified"], false);
        assert_eq!(
            failed["installed_image_observation"],
            installed["installed_image_observation"]
        );
        assert_eq!(
            failed["installed_image_observation"]["matched_after_init_exit_zero"],
            false
        );
        assert!(!evidence_root.join("starter-inputs").exists());
    }

    #[cfg(unix)]
    fn provenance_registry(workspace: &Path, evidence_root: &Path) -> IsolatedRegistry {
        fs::write(workspace.join("source.txt"), b"committed source").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "source.txt"][..],
            &["commit", "-qm", "source fixture"][..],
        ] {
            let output = Command::new("git")
                .args([
                    "-c",
                    "user.name=Image fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(workspace)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
        }
        let mut provenance = provenance::Provenance::create(
            workspace,
            Some(evidence_root),
            "0.10.0",
            &["adze-cli".into()],
        )
        .unwrap();
        provenance.snapshot().unwrap();
        let mut registry = IsolatedRegistry::new().unwrap();
        registry.provenance = Some(provenance);
        registry.published.push(PublishedCrate {
            name: "adze-cli".into(),
            version: "0.10.0".into(),
            checksum: "fixture".into(),
        });
        registry
    }

    #[cfg(unix)]
    #[test]
    fn test_install_is_journaled_with_exact_request_and_status() {
        let workspace = tempfile::tempdir().unwrap();
        let evidence = tempfile::tempdir().unwrap();
        let evidence_root = evidence.path().join("retained");
        let mut registry = provenance_registry(workspace.path(), &evidence_root);
        let installer = fake_server_command(
            r#"import pathlib, sys
binary = pathlib.Path(sys.argv[-1]) / 'bin' / ('adze.exe' if sys.platform == 'win32' else 'adze')
binary.parent.mkdir()
binary.write_text('installed fixture')
"#,
        );
        let install = registry
            .install_cli_with_command("adze-cli", "adze", "0.10.0", installer)
            .unwrap();
        assert_eq!(
            fs::read_to_string(install.binary_path()).unwrap(),
            "installed fixture"
        );
        let entry = evidence_root.join("install/commands/00000001");
        let intent: Value =
            serde_json::from_slice(&fs::read(entry.join("intent.json")).unwrap()).unwrap();
        let completion: Value =
            serde_json::from_slice(&fs::read(entry.join("completion.json")).unwrap()).unwrap();
        assert_eq!(intent["request"]["name"], "cargo-install-cli");
        assert_eq!(intent["package_first_qualified"], false);
        assert_eq!(completion["package_first_qualified"], false);
        assert_eq!(
            completion["custody_evidence"],
            "unknown_pending_backend_report"
        );
        assert_eq!(completion["natural_status"]["code"], 0, "{completion}");
        let recorded_args: Vec<String> = intent["request"]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|arg| arg["display"].as_str().map(str::to_owned))
            .collect();
        assert!(
            recorded_args
                .windows(2)
                .any(|pair| pair == ["install", "--locked"]),
            "{recorded_args:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_starter_rejects_an_unrelated_registry_before_journaling() {
        let workspace = tempfile::tempdir().unwrap();
        let evidence = tempfile::tempdir().unwrap();
        let evidence_root = evidence.path().join("retained");
        let (mut registry, install) =
            fixture_installed_image_journey(workspace.path(), &evidence_root, false);
        let mut starter = registry
            .init_starter_project(&install, workspace.path(), "calc")
            .unwrap();
        let mut unrelated = IsolatedRegistry::new().unwrap();
        let error = starter.run_starter_proof(&mut unrelated).unwrap_err();
        assert!(!evidence_root.join("commands").exists(), "{error:#}");
        assert!(!evidence_root.join("whole-run-receipt.json").exists());
        assert!(
            error.to_string().contains("starter provenance"),
            "{error:#}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_init_is_journaled_with_exact_request_and_status() {
        let workspace = tempfile::tempdir().unwrap();
        let evidence = tempfile::tempdir().unwrap();
        let evidence_root = evidence.path().join("retained");
        let (mut registry, install) =
            fixture_installed_image_journey(workspace.path(), &evidence_root, false);
        let starter = registry
            .init_starter_project(&install, workspace.path(), "calc")
            .unwrap();
        let entry = evidence_root.join("init/commands/00000001");
        let intent: Value =
            serde_json::from_slice(&fs::read(entry.join("intent.json")).unwrap()).unwrap();
        let completion: Value =
            serde_json::from_slice(&fs::read(entry.join("completion.json")).unwrap()).unwrap();
        assert_eq!(intent["request"]["name"], "installed-cli-init");
        // Verify the actual process location and Cargo home, independently of
        // the request record. Init must not inherit the caller's checkout.
        let parent = starter.project_dir.parent().unwrap();
        assert!(!parent.starts_with(workspace.path()));
        assert_ne!(parent, std::env::current_dir().unwrap());
        assert_eq!(
            fs::read_to_string(entry.join("stdout.bin")).unwrap(),
            format!(
                "{}\n{}\n",
                parent.display(),
                registry.cargo_home.path().display()
            ),
        );
        assert_eq!(
            intent["request"]["cwd"]["display"],
            parent.to_str().unwrap()
        );
        assert_eq!(
            intent["request"]["cwd"], intent["request"]["arguments"][3],
            "{intent}"
        );
        assert_eq!(intent["package_first_qualified"], false);
        assert_eq!(completion["package_first_qualified"], false);
        assert_eq!(
            completion["custody_evidence"],
            "unknown_pending_backend_report"
        );
        assert_eq!(completion["natural_status"]["code"], 0, "{completion}");
    }

    #[cfg(unix)]
    #[test]
    fn test_journaled_install_retains_natural_exit23() {
        let workspace = tempfile::tempdir().unwrap();
        let evidence = tempfile::tempdir().unwrap();
        let evidence_root = evidence.path().join("retained");
        let mut registry = provenance_registry(workspace.path(), &evidence_root);
        let error = registry
            .install_cli_with_command(
                "adze-cli",
                "adze",
                "0.10.0",
                fake_server_command("import sys; sys.exit(23)"),
            )
            .err()
            .expect("exit 23 installer must fail");
        assert!(error.to_string().contains("23"), "{error:#}");
        let completion: Value = serde_json::from_slice(
            &fs::read(evidence_root.join("install/commands/00000001/completion.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(completion["natural_status"]["code"], 23, "{completion}");
        assert_eq!(completion["package_first_qualified"], false);
    }

    pub(super) fn fake_server_command(script: &str) -> Command {
        // Prefer a direct interpreter: a shimmed `python3` (e.g. a launcher
        // that spawns the real interpreter) inherits and holds the child's
        // stdout pipe, so EOF-while-alive scripts cannot take effect.
        for python in ["python", "python3"] {
            match Command::new(python).arg("--version").output() {
                Ok(output) if output.status.success() => {
                    let mut command = Command::new(python);
                    command.args(["-u", "-c", script]);
                    return command;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                outcome => panic!("Python probe failed: {outcome:?}"),
            }
        }
        panic!("Python is required for registry process controls");
    }

    fn server_test_limits() -> ServerStartupLimits {
        ServerStartupLimits {
            // The handshake event (port line, EOF, or exit) decides the
            // outcome; this is only the bound for a child that never
            // answers. 2s was short enough for Python cold-start on a
            // loaded runner to be misclassified as Timeout (#1233). The
            // explicit 150ms negative timeout test is unaffected.
            timeout: std::time::Duration::from_secs(60),
            port_line_bytes: 16,
            stderr_bytes: 1024,
        }
    }

    fn failed_server(script: &str) -> ServerStartupError {
        failed_server_with_limits(script, server_test_limits())
    }

    fn failed_server_with_limits(script: &str, limits: ServerStartupLimits) -> ServerStartupError {
        let error = match start_server_commands([fake_server_command(script)], limits) {
            Ok(_) => panic!("fake startup unexpectedly succeeded"),
            Err(error) => error,
        };
        let error = error
            .downcast::<ServerStartupError>()
            .expect("structured started-child failure");
        assert_failed_child_reaped(&error);
        error
    }

    // Keep the original Windows process object alive across Child::wait
    // and drop. Reopening a recycled numeric PID could inspect another child.
    #[derive(Debug)]
    pub(super) struct ChildObservation {
        pid: u32,
        #[cfg(windows)]
        handle: std::os::windows::io::OwnedHandle,
    }

    impl ChildObservation {
        pub(super) fn capture(child: &Child) -> Self {
            #[cfg(windows)]
            use std::os::windows::io::AsHandle;
            Self {
                pid: child.id(),
                #[cfg(windows)]
                handle: child
                    .as_handle()
                    .try_clone_to_owned()
                    .expect("duplicate child handle"),
            }
        }

        #[cfg(windows)]
        fn handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Threading::GetProcessId;
            let handle = self.handle.as_raw_handle();
            // SAFETY: the owned process handle lives through the call.
            assert_eq!(unsafe { GetProcessId(handle) }, self.pid);
            handle
        }

        #[cfg(windows)]
        fn assert_running(&self) {
            use windows_sys::Win32::{
                Foundation::WAIT_TIMEOUT, System::Threading::WaitForSingleObject,
            };
            // SAFETY: self owns the duplicated process handle.
            assert_eq!(
                unsafe { WaitForSingleObject(self.handle(), 0) },
                WAIT_TIMEOUT
            );
        }

        fn assert_reaped(&self, expected: Option<std::process::ExitStatus>) {
            #[cfg(unix)]
            {
                // The OS must have no waitable child left, including a zombie.
                let mut status = 0;
                // SAFETY: status is writable, WNOHANG never blocks.
                let result = unsafe { libc::waitpid(self.pid as _, &mut status, libc::WNOHANG) };
                let error = std::io::Error::last_os_error();
                assert_eq!(
                    result, -1,
                    "owned child {} was not already reaped",
                    self.pid
                );
                assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
                // Unix has consumed the exit status in wait().
                let _ = expected;
            }
            #[cfg(windows)]
            {
                use windows_sys::Win32::{
                    Foundation::WAIT_OBJECT_0,
                    System::Threading::{GetExitCodeProcess, WaitForSingleObject},
                };
                let handle = self.handle();
                // SAFETY: the duplicated process handle is live and code is writable.
                let mut code = 0;
                let waited = unsafe { WaitForSingleObject(handle, 0) };
                assert_eq!(
                    waited, WAIT_OBJECT_0,
                    "child {} still running or wait failed",
                    self.pid
                );
                // SAFETY: handle refers to the signalled child, and code is writable.
                assert_ne!(unsafe { GetExitCodeProcess(handle, &mut code) }, 0);
                if let Some(status) = expected {
                    assert_eq!(status.code(), Some(code as i32), "shutdown status mismatch");
                }
            }
            #[cfg(not(any(unix, windows)))]
            panic!("no native child observation for this platform");
        }
    }

    fn assert_failed_child_reaped(error: &ServerStartupError) {
        assert_eq!(error.pid, error.observation.pid);
        assert!(error.status.is_some(), "{error}");
        assert!(error.cleanup_error.is_none(), "{error}");
        error.observation.assert_reaped(error.status);
    }

    #[test]
    fn test_http_server_eof_classification_uses_reaped_status() {
        use ServerStartupProblem::{Exited, PrematureEof, Timeout};

        let status = fake_server_command("import sys; sys.exit(73)")
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        let mut shutdown = ServerShutdown {
            status: Some(status),
            ..Default::default()
        };
        assert!(matches!(shutdown.classify(PrematureEof), Exited));
        assert!(matches!(shutdown.classify(Timeout), Timeout));

        shutdown.kill_requested = true;
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert!(matches!(shutdown.classify(PrematureEof), Exited));
            shutdown.status = Some(std::process::ExitStatus::from_raw(libc::SIGTERM));
            assert!(matches!(shutdown.classify(PrematureEof), Exited));
            shutdown.status = Some(std::process::ExitStatus::from_raw(libc::SIGKILL));
        }
        assert!(matches!(shutdown.classify(PrematureEof), PrematureEof));
    }

    #[test]
    fn test_http_server_nonzero_exit_retains_real_status_and_stderr() {
        let error = failed_server(
            "import sys; sys.stderr.write('startup exploded'); sys.stderr.flush(); sys.exit(73)",
        );
        assert!(matches!(error.problem, ServerStartupProblem::Exited));
        assert_eq!(error.status.unwrap().code(), Some(73));
        assert_eq!(error.stderr.bytes, b"startup exploded");
        assert!(error.stderr.complete);
        let rendered = error.to_string();
        assert!(rendered.contains("startup exploded"));
        assert!(rendered.contains("exit status"));
        assert!(!rendered.contains("interpreter not found"));
    }

    #[test]
    fn test_http_server_malformed_and_zero_ports_fail_closed() {
        for port in ["not-a-port", "0", "65536", "+123", " 123", "12 34"] {
            let script = format!("import time; print({port:?}, flush=True); time.sleep(10)");
            let error = failed_server(&script);
            assert!(
                matches!(error.problem, ServerStartupProblem::MalformedPort(_)),
                "{error}"
            );
            assert!(error.status.is_some());
        }
    }

    #[test]
    fn test_http_server_oversized_unterminated_port_line_is_bounded() {
        // OversizedPort (not Timeout) is the oracle: the byte limit, not a
        // wall-clock deadline, terminated startup. Elapsed-time assertions
        // flake on loaded runners (#1233).
        let error = failed_server(
            "import sys,time; sys.stdout.write('1'*100000); sys.stdout.flush(); time.sleep(10)",
        );
        assert!(matches!(error.problem, ServerStartupProblem::OversizedPort));
    }

    #[test]
    fn test_http_server_premature_eof_is_distinct_from_timeout_and_nonzero() {
        // `os.close(1)` closes the pipe write end while the child stays
        // alive, but only for a directly spawned interpreter (see
        // `fake_server_command`); a shimmed `python3` holds its own copy
        // of the handle and presents this as Timeout instead of EOF.
        let error = failed_server("import os,time; os.close(1); time.sleep(10)");
        assert!(matches!(error.problem, ServerStartupProblem::PrematureEof));
        let error = failed_server("pass");
        assert!(matches!(
            error.problem,
            ServerStartupProblem::Exited | ServerStartupProblem::PrematureEof
        ));
        assert_eq!(error.status.unwrap().code(), Some(0));
    }

    #[test]
    fn test_http_server_no_handshake_timeout_is_bounded() {
        // Timeout (not PrematureEof/Exited) is the oracle; a wall-clock
        // elapsed assertion only flakes on loaded runners (#1233).
        let limits = ServerStartupLimits {
            timeout: std::time::Duration::from_millis(150),
            ..server_test_limits()
        };
        let error = failed_server_with_limits("import time; time.sleep(10)", limits);
        assert!(matches!(error.problem, ServerStartupProblem::Timeout));
    }

    #[test]
    fn test_http_server_drains_and_caps_stderr_before_protocol_failure() {
        let error = failed_server(
            "import sys,time; sys.stderr.write('diagnostic-'+'e'*200000); sys.stderr.flush(); print('invalid',flush=True); time.sleep(10)",
        );
        assert!(matches!(
            error.problem,
            ServerStartupProblem::MalformedPort(_)
        ));
        assert_eq!(error.stderr.bytes.len(), server_test_limits().stderr_bytes);
        assert!(error.stderr.bytes.starts_with(b"diagnostic-"));
        assert!(error.stderr.truncated);
        assert!(error.stderr.complete);
        assert!(error.to_string().contains("truncated"));
    }

    #[test]
    fn test_http_server_only_missing_executable_uses_fallback() {
        let directory = tempfile::tempdir().unwrap();
        let absent = directory.path().join("no-such-interpreter");
        let error = match start_server_commands([Command::new(&absent)], server_test_limits()) {
            Ok(_) => panic!("missing interpreter succeeded"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("interpreter not found"));
        let (server, port) = start_server_commands(
            [
                Command::new(&absent),
                fake_server_command("import time; print(12345,flush=True); time.sleep(10)"),
            ],
            server_test_limits(),
        )
        .unwrap();
        assert_eq!(port, 12345);
        let observation = ChildObservation::capture(&server.child);
        drop(server);
        observation.assert_reaped(None);
    }

    #[test]
    fn test_http_server_started_failure_never_tries_fallback() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("fallback-ran");
        let mut fallback = fake_server_command(
            "import pathlib,sys,time; pathlib.Path(sys.argv[1]).write_text('wrong'); print(12345,flush=True); time.sleep(10)",
        );
        fallback.arg(&marker);
        let result = start_server_commands(
            [
                fake_server_command("import sys; sys.stderr.write('primary failed'); sys.exit(19)"),
                fallback,
            ],
            server_test_limits(),
        );
        let error = match result {
            Ok(_) => panic!("started failure used fallback"),
            Err(error) => error,
        };
        let error = error.downcast::<ServerStartupError>().unwrap();
        assert_eq!(error.status.unwrap().code(), Some(19));
        assert_eq!(error.stderr.bytes, b"primary failed");
        assert!(!marker.exists());
        assert_failed_child_reaped(&error);
    }

    #[test]
    fn test_http_server_success_and_early_guard_drop_reap_owned_child() {
        let mut command =
            fake_server_command("import time; print(12345,flush=True); time.sleep(10)");
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command.spawn().unwrap();
        let observation = ChildObservation::capture(&child);
        let (server, receiver) = HttpServer::new(child, server_test_limits()).unwrap();
        #[cfg(windows)]
        observation.assert_running();
        drop(receiver); // Startup cancellation while the owner is still live.
        drop(server);
        observation.assert_reaped(None);

        let (server, port) = start_server_commands([
            fake_server_command("import sys,time; print(12345,flush=True); sys.stdout.write('x'*200000); sys.stdout.flush(); sys.stderr.write('stdout drained'); sys.stderr.flush(); time.sleep(10)"),
        ], server_test_limits()).unwrap();
        assert_eq!(port, 12345);
        // Synchronize on the drained-stderr event itself, not a tight
        // wall-clock deadline that flakes on loaded runners (#1233). If
        // stdout were not drained, the child would block on the full pipe
        // and this event would never arrive. The generous deadline below
        // is only a failure bound so a regression fails instead of hanging
        // CI; success never depends on it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while server.stderr.lock().unwrap().bytes != b"stdout drained" {
            assert!(
                std::time::Instant::now() < deadline,
                "post-handshake stdout was not drained"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let observation = ChildObservation::capture(&server.child);
        drop(server);
        observation.assert_reaped(None);
    }

    #[cfg(unix)]
    #[test]
    fn test_http_server_permission_failure_does_not_try_fallback() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let denied = directory.path().join("not-executable");
        fs::write(&denied, b"not an executable").unwrap();
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o600)).unwrap();
        let error = match start_server_commands(
            [
                Command::new(&denied),
                fake_server_command("import time; print(12345,flush=True); time.sleep(10)"),
            ],
            server_test_limits(),
        ) {
            Ok(_) => panic!("permission failure used fallback"),
            Err(error) => error,
        };
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_http_server_non_utf8_path_preserves_selected_directory() {
        use std::os::unix::ffi::OsStringExt;
        let parent = tempfile::tempdir().unwrap();
        let root = parent
            .path()
            .join(std::ffi::OsString::from_vec(b"native-\xff-root".to_vec()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("sentinel.txt"), b"native selected root").unwrap();
        let (server, port) = start_http_server(&root).unwrap();
        let observation = ChildObservation::capture(&server.child);
        let response = registry_http_get(port, "/sentinel.txt");
        assert!(response.starts_with("HTTP/1.0 200"), "{response}");
        assert!(response.ends_with("native selected root"), "{response}");
        drop(server);
        observation.assert_reaped(None);
    }

    fn registry_http_get(port: u16, path: &str) -> String {
        // Generous bounds: a loaded runner must not turn a healthy local
        // server into a connection failure (#1233).
        let timeout = std::time::Duration::from_secs(60);
        let mut connection = std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)),
            timeout,
        )
        .expect("loopback registry connection");
        connection.set_read_timeout(Some(timeout)).unwrap();
        connection.set_write_timeout(Some(timeout)).unwrap();
        write!(connection, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").unwrap();
        let mut response = String::new();
        connection.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn test_http_server_config_write_failure_allows_successful_retry() {
        for block_cargo_config in [true, false] {
            let mut registry = IsolatedRegistry::new().unwrap();
            let blocker = if block_cargo_config {
                registry.cargo_home.path().join("config.toml")
            } else {
                registry.index_dir.join("config.json")
            };
            // A directory cannot be overwritten as a regular file on either
            // Unix or Windows; this does not depend on permission/root behavior.
            fs::create_dir(&blocker).unwrap();
            let error = registry
                .activate_http_registry()
                .expect_err("blocked config file must fail");
            assert!(error.to_string().contains("writing"), "{error:#}");
            assert!(registry.http_server.is_none());
            registry
                .last_started
                .take()
                .expect("child started before config error")
                .assert_reaped(None);
            fs::remove_dir(&blocker).unwrap();

            let index_url = registry
                .activate_http_registry()
                .expect("failed configuration must not leave an active server blocking retry");
            let server = registry
                .http_server
                .as_ref()
                .expect("successful activation owns server");
            let observation = ChildObservation::capture(&server.0.child);
            let port = index_url
                .strip_prefix("sparse+http://127.0.0.1:")
                .unwrap()
                .strip_suffix("/index/")
                .unwrap()
                .parse::<u16>()
                .unwrap();
            let response = registry_http_get(port, "/index/config.json");
            assert!(response.starts_with("HTTP/1.0 200"), "{response}");
            assert!(
                response.contains(&format!("http://127.0.0.1:{port}/crates/")),
                "{response}"
            );
            let cargo_config =
                fs::read_to_string(registry.cargo_home.path().join("config.toml")).unwrap();
            assert!(cargo_config.contains(&index_url));
            drop(registry);
            observation.assert_reaped(None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn test_http_server_space_unicode_path_serves_selected_root_on_windows() {
        // A double quote is illegal in Windows filenames (#1064: do not
        // manufacture Windows-illegal filenames), so the Windows legal
        // equivalent is a space plus non-ASCII directory name. The root
        // reaches the server only as filesystem data via current_dir, and
        // canonicalize yields a verbatim `\\?\` path on this host.
        let parent = tempfile::tempdir().expect("temporary registry parent");
        let root = parent.path().join("registry été root");
        fs::create_dir(&root).expect("legal Windows path");
        fs::write(root.join("sentinel.txt"), b"selected registry root").expect("registry sentinel");

        let (child, port) = start_http_server(&root).expect("path is data, not Python source");
        let observation = ChildObservation::capture(&child.child);
        let response = registry_http_get(port, "/sentinel.txt");
        assert!(response.starts_with("HTTP/1.0 200"), "{response}");
        assert!(response.ends_with("selected registry root"), "{response}");
        drop(child);
        observation.assert_reaped(None);
    }

    #[cfg(unix)]
    #[test]
    fn test_http_server_quote_unicode_path_serves_selected_root() {
        let parent = tempfile::tempdir().expect("temporary registry parent");
        let root = parent.path().join("registry \"quoted\" été");
        fs::create_dir(&root).expect("legal Unix path");
        fs::write(root.join("sentinel.txt"), b"selected registry root").expect("registry sentinel");

        let (child, port) = start_http_server(&root).expect("path is data, not Python source");
        let observation = ChildObservation::capture(&child.child);
        let response = registry_http_get(port, "/sentinel.txt");
        assert!(response.starts_with("HTTP/1.0 200"), "{response}");
        assert!(response.ends_with("selected registry root"), "{response}");
        drop(child);
        observation.assert_reaped(None);
    }

    #[test]
    fn manifest_path_detection_flags_workspace_paths() {
        let manifest = r#"
[dependencies]
adze = { version = "0.9.0", path = "../runtime" }
"#;
        assert!(manifest_contains_path_dependency(manifest));
    }

    #[test]
    fn manifest_path_detection_allows_registry_versions() {
        let manifest = r#"
[dependencies]
adze = "0.9.0"
"#;
        assert!(!manifest_contains_path_dependency(manifest));
    }

    #[test]
    fn manifest_path_detection_flags_target_specific_path_dependency() {
        // #1000 reproduced fixture: the old line scanner never entered
        // target-specific tables.
        let manifest = r#"
[target.'cfg(windows)'.dependencies]
adze = { path = '../runtime' }
"#;
        assert!(manifest_contains_path_dependency(manifest));
    }

    #[test]
    fn manifest_path_detection_flags_compact_single_quoted_path() {
        // #1000 reproduced fixture: no spaces around `=`.
        let manifest = "[dependencies]\nadze = {path='../runtime'}\n";
        assert!(manifest_contains_path_dependency(manifest));
    }

    fn expected_versions_for(names: &[&str], version: &str) -> BTreeMap<String, String> {
        names
            .iter()
            .map(|name| ((*name).to_string(), version.to_string()))
            .collect()
    }

    #[test]
    fn test_isolation_violations_fail_closed_on_malformed_manifest() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        assert!(manifest_contains_path_dependency("[dependencies\nadze = {"));
        assert!(!manifest_isolation_violations("[dependencies\nadze = {", &expected).is_empty());
    }

    #[test]
    fn test_isolation_violations_reject_reproduced_path_fixtures() {
        // #1000 reproduced fixtures, independent of whitespace/quote style.
        let expected = expected_versions_for(&["adze"], "0.10.0");
        for manifest in [
            "[target.'cfg(windows)'.dependencies]\nadze = { path = '../runtime' }\n",
            "[dependencies]\nadze = {path='../runtime'}\n",
        ] {
            let violations = manifest_isolation_violations(manifest, &expected);
            assert!(
                violations.iter().any(|v| v.contains("path")),
                "{manifest}: {violations:?}"
            );
        }
    }

    #[test]
    fn test_isolation_violations_reject_wrong_version_pin() {
        // #1000: a registry pin at the wrong version must not satisfy
        // isolation. RED-BEFORE: the registry-only check accepted this.
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let manifest = r#"
[dependencies]
adze = { version = "0.0.1", registry = "adze-local" }
"#;
        let violations = manifest_isolation_violations(manifest, &expected);
        assert!(
            violations.iter().any(|v| v.contains("0.0.1")),
            "{violations:?}"
        );
    }

    #[test]
    fn test_isolation_violations_reject_wrong_registry_and_missing_pin() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let wrong_registry = r#"
[dependencies]
adze = { version = "0.10.0", registry = "crates-io" }
"#;
        let violations = manifest_isolation_violations(wrong_registry, &expected);
        assert!(!violations.is_empty(), "wrong registry must be rejected");
        let missing_pin = r#"
[dependencies]
adze = "0.10.0"
"#;
        assert!(!manifest_isolation_violations(missing_pin, &expected).is_empty());
    }

    #[test]
    fn test_isolation_violations_resolve_renamed_dependencies() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let published = expected_versions_for(&["adze"], "0.10.0");
        let renamed_unpinned = r#"
[dependencies]
adze-alias = { package = "adze", version = "0.10.0" }
"#;
        assert!(!manifest_isolation_violations(renamed_unpinned, &expected).is_empty());
        // Injection pins by actual package and preserves the rename.
        let pinned =
            inject_registry_into_manifest(renamed_unpinned, &published).expect("inject renamed");
        assert!(pinned.contains(r#"package = "adze""#), "{pinned}");
        assert!(
            manifest_isolation_violations(&pinned, &expected).is_empty(),
            "{pinned}"
        );
        // A rename to an external package is not a co-release edge.
        let external_rename = r#"
[dependencies]
clap-alias = { package = "clap", version = "4.5" }
"#;
        assert!(manifest_isolation_violations(external_rename, &expected).is_empty());
    }

    #[test]
    fn test_isolation_violations_check_target_specific_dependencies() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let published = expected_versions_for(&["adze"], "0.10.0");
        let target_unpinned = r#"
[target.'cfg(windows)'.dependencies]
adze = "0.10.0"
"#;
        assert!(!manifest_isolation_violations(target_unpinned, &expected).is_empty());
        let pinned =
            inject_registry_into_manifest(target_unpinned, &published).expect("inject target");
        assert!(
            manifest_isolation_violations(&pinned, &expected).is_empty(),
            "{pinned}"
        );
    }

    #[test]
    fn test_isolation_violations_distinguish_leaking_edge_in_graph() {
        // A complete isolated graph validates clean; one misdirected edge
        // fails the receipt gate for exactly that manifest.
        let expected = expected_versions_for(&["adze", "adze-tool"], "0.10.0");
        let clean = r#"
[dependencies]
adze = { version = "=0.10.0", registry = "adze-local" }
clap = "4.5"

[build-dependencies]
adze-tool = { version = "=0.10.0", registry = "adze-local" }
"#;
        assert!(manifest_isolation_violations(clean, &expected).is_empty());
        let leaking = r#"
[dependencies]
adze = { version = "=0.10.0", registry = "adze-local" }
clap = "4.5"

[build-dependencies]
adze-tool = { version = "0.9.0", registry = "adze-local" }
"#;
        let violations = manifest_isolation_violations(leaking, &expected);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("adze-tool"), "{violations:?}");
    }

    #[test]
    fn test_injection_strips_path_and_validates_clean() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let published = expected_versions_for(&["adze"], "0.10.0");
        let with_path = r#"
[dependencies]
adze = { version = "0.10.0", path = "../runtime" }
"#;
        let pinned = inject_registry_into_manifest(with_path, &published).expect("inject");
        assert!(!pinned.contains("path"), "{pinned}");
        assert!(
            manifest_isolation_violations(&pinned, &expected).is_empty(),
            "{pinned}"
        );
    }

    #[test]
    fn sparse_index_file_uses_crates_io_layout() {
        let path = sparse_index_file(Path::new("/tmp/index"), "adze-cli");
        assert_eq!(path, Path::new("/tmp/index/ad/ze/adze-cli"));
    }

    #[test]
    fn registry_config_json_uses_http_dl_url() {
        let dl_url = "http://127.0.0.1:19876/crates/";
        let config_json = registry_config_json(dl_url);
        assert!(config_json.contains(r#""dl":"http://127.0.0.1:19876/crates/""#));
    }

    #[test]
    fn test_inject_registry_into_manifest_pins_workspace_dependencies() {
        let manifest = r#"
[dependencies]
adze = "0.10.0"
clap = "4.5"
"#;
        let published = expected_versions_for(&["adze"], "0.10.0");
        let updated = inject_registry_into_manifest(manifest, &published).expect("inject");
        assert!(updated.contains(r#"registry = "adze-local""#));
        assert!(updated.contains("adze"));
        assert!(updated.contains(r#"clap = "4.5""#));
    }

    #[test]
    fn test_isolation_violations_detect_unpinned_workspace_crate() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let published = expected_versions_for(&["adze"], "0.10.0");
        let manifest = r#"
[dependencies]
adze = "0.10.0"
"#;
        assert!(!manifest_isolation_violations(manifest, &expected).is_empty());
        let pinned = inject_registry_into_manifest(manifest, &published).expect("inject");
        assert!(
            manifest_isolation_violations(&pinned, &expected).is_empty(),
            "{pinned}"
        );
    }

    #[test]
    fn test_index_dependency_uses_null_registry_for_same_registry_deps() {
        let dep = CargoDependency {
            name: "adze".to_string(),
            rename: None,
            req: "^0.10.0".to_string(),
            features: Vec::new(),
            optional: false,
            default_features: true,
            target: None,
            kind: None,
            source: None,
            registry: None,
            path: None,
        };
        let published = expected_versions_for(&["adze"], "0.10.0");
        let entry = index_dependency(&dep, &published).expect("index dep");
        assert_eq!(entry["registry"], Value::Null);
        assert_eq!(entry["package"], Value::Null);
    }

    #[test]
    fn index_dependency_points_external_deps_at_crates_io() {
        let dep = CargoDependency {
            name: "clap".to_string(),
            rename: None,
            req: "^4".to_string(),
            features: Vec::new(),
            optional: false,
            default_features: true,
            target: None,
            kind: None,
            source: None,
            registry: None,
            path: None,
        };
        let published = expected_versions_for(&["adze"], "0.10.0");
        let entry = index_dependency(&dep, &published).expect("index dep");
        assert_eq!(
            entry["registry"],
            Value::String("https://github.com/rust-lang/crates.io-index".to_string())
        );
    }

    #[test]
    fn sparse_index_file_handles_short_names() {
        assert_eq!(
            sparse_index_file(Path::new("/tmp/index"), "a"),
            Path::new("/tmp/index/1/a")
        );
        assert_eq!(
            sparse_index_file(Path::new("/tmp/index"), "abc"),
            Path::new("/tmp/index/3/a/abc")
        );
    }

    #[test]
    fn index_includes_dev_deps_so_features_can_reference_them() {
        let dev = CargoDependency {
            name: "adze-example".to_string(),
            rename: None,
            req: "*".to_string(),
            features: Vec::new(),
            optional: false,
            default_features: true,
            target: None,
            kind: Some("dev".to_string()),
            source: None,
            registry: None,
            path: None,
        };
        assert!(dependency_counts_for_index(&dev));
    }

    #[test]
    fn split_index_features_moves_dep_syntax_to_features2() {
        let features = BTreeMap::from([
            ("default".to_string(), vec!["pure-rust".to_string()]),
            (
                "tree-sitter-standard".to_string(),
                vec!["dep:tree-sitter-runtime-standard".to_string()],
            ),
            (
                "pure-rust".to_string(),
                vec!["adze-macro/pure-rust".to_string()],
            ),
        ]);
        let (v1, v2) = split_index_features(&features);
        assert!(v1.contains_key("default"));
        assert!(v1.contains_key("pure-rust"));
        assert!(v2.contains_key("tree-sitter-standard"));
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        let digest = sha256_hex(b"abc").expect("sha256");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn test_review_exact_cargo_requirement_boundary() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let broad = "[dependencies]\nadze = {version='0.10.0', registry='adze-local'}\n";
        let exact = "[dependencies]\nadze = {version='=0.10.0', registry='adze-local'}\n";
        assert!(
            !manifest_isolation_violations(broad, &expected).is_empty(),
            "caret-compatible requirement accepted as exact"
        );
        assert!(
            manifest_isolation_violations(exact, &expected).is_empty(),
            "actual exact requirement rejected"
        );
    }
    #[test]
    fn test_review_invalid_dependency_table_fails_closed() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        assert!(
            !manifest_isolation_violations("dependencies = 'invalid Cargo table'\n", &expected)
                .is_empty()
        );
    }

    #[test]
    fn test_exact_manifest_archive_and_index_requirements_match_real_cargo_metadata() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        fs::create_dir_all(root.join("dep/src")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("dep/Cargo.toml"),
            "[package]\nname='adze'\nversion='0.10.0'\nedition='2021'\n",
        )
        .unwrap();
        fs::write(root.join("dep/src/lib.rs"), "").unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();
        let manifest = "[package]\nname='isolation-consumer'\nversion='0.1.0'\nedition='2021'\n[workspace]\nmembers=['dep']\n[dependencies]\nalias={package='adze',version='0.10.0',path='dep',default-features=false}\n[target.'cfg(unix)'.build-dependencies]\nalias={package='adze',version='^0.10.0',path='dep'}\n";
        fs::write(root.join("Cargo.toml"), manifest).unwrap();
        let metadata = |root: &Path| {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let output = Command::new(cargo)
                .args([
                    "metadata",
                    "--offline",
                    "--no-deps",
                    "--format-version",
                    "1",
                ])
                .current_dir(root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<CargoMetadata>(&output.stdout).unwrap()
        };
        let before = metadata(root);
        let expected = expected_release_versions(&before, &["adze".to_string()]).unwrap();
        let consumer = before
            .packages
            .iter()
            .find(|p| p.name == "isolation-consumer")
            .unwrap();
        assert_eq!(consumer.dependencies.len(), 2);
        assert!(consumer.dependencies.iter().all(|d| d.req == "^0.10.0"));
        let pinned = inject_registry_into_manifest(manifest, &expected).unwrap();
        assert!(manifest_isolation_violations(&pinned, &expected).is_empty());
        let mut cargo_manifest: toml::Value = pinned.parse().unwrap();
        // Cargo supplies the independent requirement parser. Only the source
        // is substituted with an owned local package, avoiding registry I/O.
        for field in ["dependencies", "build-dependencies"] {
            let table = if field == "dependencies" {
                cargo_manifest.get_mut(field).unwrap()
            } else {
                cargo_manifest
                    .get_mut("target")
                    .unwrap()
                    .get_mut("cfg(unix)")
                    .unwrap()
                    .get_mut(field)
                    .unwrap()
            };
            let edge = table.get_mut("alias").unwrap().as_table_mut().unwrap();
            edge.remove("registry");
            edge.insert("path".into(), toml::Value::String("dep".into()));
        }
        fs::write(
            root.join("Cargo.toml"),
            toml::to_string(&cargo_manifest).unwrap(),
        )
        .unwrap();
        let after = metadata(root);
        let consumer_after = after
            .packages
            .iter()
            .find(|p| p.name == "isolation-consumer")
            .unwrap();
        for dep in &consumer.dependencies {
            let index = index_dependency(dep, &expected).unwrap();
            assert_eq!(index["req"], "=0.10.0");
            assert_eq!(index["name"], "alias");
            assert_eq!(index["package"], "adze");
            assert_eq!(index["registry"], Value::Null);
            let cargo_edge = consumer_after
                .dependencies
                .iter()
                .find(|d| d.kind == dep.kind)
                .unwrap();
            assert_eq!(index["req"], cargo_edge.req);
            assert_eq!(
                index["target"],
                serde_json::to_value(&cargo_edge.target).unwrap()
            );
            assert_eq!(index["default_features"], cargo_edge.default_features);
        }
        // Exercise the same archive rewrite/readback used by publication.
        let archive_root = root.join("isolation-consumer-0.1.0");
        fs::create_dir(&archive_root).unwrap();
        fs::write(archive_root.join("Cargo.toml"), manifest).unwrap();
        let archive = root.join("consumer.crate");
        assert!(
            Command::new("tar")
                .args(["-czf", "-"])
                .stdout(File::create(&archive).unwrap())
                .current_dir(root)
                .arg("isolation-consumer-0.1.0")
                .status()
                .unwrap()
                .success()
        );
        inject_registry_deps_into_crate(&archive, &expected, None).unwrap();
        let packaged = packaged_manifest_text(&archive).unwrap();
        assert_eq!(packaged, pinned);
        assert!(manifest_isolation_violations(&packaged, &expected).is_empty());
    }

    #[test]
    fn test_packaged_manifest_text_accepts_bare_relative_crate_path() {
        let fixture = tempfile::tempdir().unwrap();
        let member = "bare-fixture-0.1.0";
        let root = fixture.path().join(member);
        fs::create_dir(&root).unwrap();
        let manifest = "[package]\nname='bare-fixture'\nversion='0.1.0'\n";
        fs::write(root.join("Cargo.toml"), manifest).unwrap();

        let archive = tempfile::Builder::new()
            .suffix(".crate")
            .tempfile_in(".")
            .unwrap();
        let status = Command::new("tar")
            .args(["-czf", "-", "--", member])
            .current_dir(fixture.path())
            .stdout(archive.reopen().unwrap())
            .status()
            .unwrap();
        assert!(status.success());
        let bare = Path::new(archive.path().file_name().unwrap());
        assert_eq!(packaged_manifest_text(bare).unwrap(), manifest);
    }

    #[test]
    fn test_invalid_dependency_shapes_and_pin_fields_refuse_isolation_and_rewrite() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        for manifest in [
            "build-dependencies=[]",
            "dev-dependencies=3",
            "target=[]",
            "[target]\nunix=3",
            "[target.'cfg(unix)']\ndependencies='not a table'",
            "[dependencies]\nadze=3",
            "[dependencies]\nadze={version='=0.10.0',registry='adze-local',package=3}",
            "[dependencies]\nadze={version=10,registry='adze-local'}",
        ] {
            assert!(
                !manifest_isolation_violations(manifest, &expected).is_empty(),
                "{manifest}"
            );
            assert!(
                inject_registry_into_manifest(manifest, &expected).is_err(),
                "{manifest}"
            );
        }
        for requirement in ["0.9.0", "=0.10.1", "not-semver"] {
            let manifest =
                format!("[dependencies]\nadze={{version='{requirement}',registry='adze-local'}}");
            assert!(
                inject_registry_into_manifest(&manifest, &expected).is_err(),
                "{manifest}"
            );
        }
        let already_local_path =
            "[dependencies]\nadze={version='=0.10.0',registry='adze-local',path='../runtime'}";
        let pinned = inject_registry_into_manifest(already_local_path, &expected).unwrap();
        assert!(manifest_isolation_violations(&pinned, &expected).is_empty());
        assert!(!pinned.contains("path"));
    }
    #[test]
    fn test_git_registry_source_conflict_matches_real_cargo_refusal() {
        let fixture = tempfile::tempdir().unwrap();
        fs::create_dir_all(fixture.path().join("src")).unwrap();
        fs::create_dir_all(fixture.path().join(".cargo")).unwrap();
        fs::write(fixture.path().join("src/lib.rs"), "").unwrap();
        fs::write(
            fixture.path().join(".cargo/config.toml"),
            "[registries.adze-local]\nindex='sparse+http://127.0.0.1:9/index/'\n",
        )
        .unwrap();
        let manifest = "[package]\nname='source-conflict-probe'\nversion='0.0.0'\nedition='2021'\n[dependencies]\nadze={version='=0.10.0',registry='adze-local',git='https://example.invalid/repo'}\n";
        fs::write(fixture.path().join("Cargo.toml"), manifest).unwrap();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
            ])
            .env("CARGO_NET_OFFLINE", "true")
            .current_dir(fixture.path())
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("Only one of `git` or `registry` is allowed"),
            "{error}"
        );
        let expected = expected_versions_for(&["adze"], "0.10.0");
        let violations = manifest_isolation_violations(manifest, &expected);
        let rewrite = inject_registry_into_manifest(manifest, &expected);
        assert!(
            !violations.is_empty() && rewrite.is_err(),
            "validator: {violations:?}; rewrite: {rewrite:?}"
        );
    }

    #[test]
    fn test_git_source_selectors_refused_across_corelease_dependency_tables() {
        let expected = expected_versions_for(&["adze"], "0.10.0");
        for table in [
            "dependencies",
            "build-dependencies",
            "dev-dependencies",
            "target.'cfg(unix)'.dependencies",
            "target.'cfg(unix)'.build-dependencies",
        ] {
            for (field, value) in [
                ("git", "https://example.invalid/repo"),
                ("rev", "deadbeef"),
                ("branch", "main"),
                ("tag", "v0.10.0"),
            ] {
                let manifest = format!(
                    "[{table}]\nalias={{package='adze',version='=0.10.0',registry='adze-local',{field}='{value}'}}\n"
                );
                let violations = manifest_isolation_violations(&manifest, &expected);
                assert!(
                    violations.iter().any(|v| v.contains(field)),
                    "{manifest}: {violations:?}"
                );
                let error = inject_registry_into_manifest(&manifest, &expected).unwrap_err();
                assert!(error.to_string().contains(field), "{manifest}: {error}");
            }
        }
        let external =
            "[dependencies]\nexternal={git='https://example.invalid/other',rev='deadbeef'}\n";
        assert!(manifest_isolation_violations(external, &expected).is_empty());
        let rewritten = inject_registry_into_manifest(external, &expected).unwrap();
        let before: toml::Value = external.parse().unwrap();
        let after: toml::Value = rewritten.parse().unwrap();
        assert_eq!(after, before);
    }
}
