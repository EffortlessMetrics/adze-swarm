//! Verify the starter's final resolution without changing its three user commands.
//! This is a locked postflight, not a claim about offline builds or custody.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Provenance, install_build::verify_package};
use crate::local_registry::{install_lock, starter_inputs::StarterInputs};
use crate::local_release_command::{RecordedObservation, sha256};

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

#[derive(Deserialize)]
struct Lock {
    version: u32,
    package: Vec<LockedPackage>,
    patch: Option<toml::Value>,
}

#[derive(Deserialize)]
struct LockedPackage {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
}

/// Cargo uses the actual package name in the lock even for renamed dependencies.
/// Check every row, including other target platforms and alternate versions.
fn check_lock(
    text: &str,
    graph: &Value,
    root: (&str, &str),
    version: &str,
    registry: &str,
    expected: &BTreeMap<String, String>,
    release_names: &[String],
) -> Result<()> {
    let lock: Lock = toml::from_str(text).context("parsing observed starter Cargo.lock")?;
    ensure!(
        lock.version == 4 && lock.patch.is_none(),
        "unsupported or patched starter lock"
    );
    let mut rows = BTreeSet::new();
    let mut selected = BTreeSet::new();
    let mut has_root = false;
    for row in &lock.package {
        let name = row.name.as_str();
        let identity = (name, row.version.as_str(), row.source.as_deref());
        ensure!(
            rows.insert(identity),
            "duplicate starter lock row for {name}"
        );
        match row.source.as_deref() {
            None => {
                ensure!(
                    !has_root && (name, row.version.as_str()) == root && row.checksum.is_none(),
                    "unexpected path package in starter lock: {name}"
                );
                has_root = true;
            }
            Some(source) if source == registry || release_names.iter().any(|n| n == name) => {
                let sum = expected
                    .get(name)
                    .with_context(|| format!("unexpected starter registry package {name}"))?;
                ensure!(
                    source == registry
                        && row.version == version
                        && row.checksum.as_ref() == Some(sum)
                        && selected.insert(name),
                    "starter release source, version or checksum mismatch for {name}"
                );
            }
            Some(source) => {
                ensure!(
                    source == CRATES_IO
                        && row.checksum.as_deref().is_some_and(
                            |s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                        ),
                    "unexpected starter dependency source or missing checksum for {name}"
                );
            }
        }
    }
    ensure!(
        has_root && selected.len() == expected.len(),
        "incomplete starter lock"
    );
    for package in graph["packages"]
        .as_array()
        .context("missing starter packages")?
    {
        let name = package["name"].as_str().context("missing resolved name")?;
        let version = package["version"]
            .as_str()
            .context("missing resolved version")?;
        let source = package["source"].as_str();
        ensure!(
            rows.remove(&(name, version, source)),
            "resolved package missing from starter lock: {name}"
        );
    }
    ensure!(rows.is_empty(), "unresolved packages in starter lock");
    Ok(())
}

impl Provenance {
    pub(in crate::local_registry) fn verify_starter_resolution(
        &mut self,
        inputs: &StarterInputs,
        home: &Path,
        metadata: &RecordedObservation,
    ) -> Result<()> {
        self.verify_archive_artifacts()?;
        metadata.verify_artifacts()?;
        inputs.verify(true)?;
        let (manifest, lock) = inputs.live_inputs()?;
        let project: toml::Value = toml::from_str(&manifest)?;
        let package = project.get("package").context("starter package")?;
        let root = (
            package
                .get("name")
                .and_then(toml::Value::as_str)
                .context("starter package name")?,
            package
                .get("version")
                .and_then(toml::Value::as_str)
                .context("starter package version")?,
        );
        let cli = &self
            .receipt
            .installed_image_observation
            .as_ref()
            .context("unobserved CLI")?
            .requested_package;
        let registry = self
            .receipt
            .verified_install_index
            .as_deref()
            .context("missing verified install registry")?;
        let version = &self.receipt.selected_version;
        let names = &self.receipt.ordered_crates;
        ensure!(
            names.contains(cli) && !self.receipt.install_build_artifacts.is_empty(),
            "missing verified CLI build"
        );
        // The 0.10 starter uses every selected runtime, macro and tool package.
        // The CLI is an installed executable, outside the starter's graph.
        let mut expected = BTreeMap::new();
        for archive in &self.receipt.archives {
            if &archive.name != cli {
                let served = archive.served.as_ref().context("missing served archive")?;
                expected.insert(archive.name.clone(), served.sha256.clone());
            }
        }
        ensure!(
            expected.len() + 1 == names.len()
                && names.iter().all(|n| n == cli || expected.contains_key(n)),
            "incomplete selected release archives"
        );
        let graph: Value =
            serde_json::from_slice(metadata.stdout()).context("reading locked starter graph")?;
        install_lock::verify_graph(
            &graph,
            &inputs.project.join("Cargo.toml"),
            root,
            version,
            registry,
            names,
            &expected,
        )?;
        check_lock(&lock, &graph, root, version, registry, &expected, names)?;
        for package in graph["packages"].as_array().context("missing packages")? {
            let name = package["name"].as_str().context("package name")?;
            if let Some(checksum) = expected.get(name) {
                let archive = self
                    .receipt
                    .archives
                    .iter()
                    .find(|a| a.name == name)
                    .context("missing release archive")?;
                let inventory = archive
                    .served_members
                    .as_ref()
                    .context("missing served files")?;
                let path = package["manifest_path"]
                    .as_str()
                    .context("starter dependency manifest")?;
                verify_package(
                    Path::new(path),
                    home,
                    &format!("{name}-{version}"),
                    checksum,
                    &self.root.join(&inventory.path),
                )?;
            }
        }
        let lock_digest = sha256(lock.as_bytes());
        let report = self.write_json("starter-resolution/verified.json", &json!({
            "source":self.command_source()?,
            "intent_sha256":metadata.intent_sha256(),
            "metadata_sha256":sha256(metadata.stdout()),
            "manifest_sha256":sha256(manifest.as_bytes()),
            "lock_sha256":lock_digest,
            "registry":registry,
            "root":graph["resolve"]["root"],
            "resolved_packages":graph["packages"].as_array().map(Vec::len),
            "verified_package_archives":expected,
            "installed_cli":cli,
            "package_first_qualified":false,
            "scope":"Locked metadata after the three starter commands. No offline or immutable execution claim."
        }))?;
        let command = metadata
            .completion_path()
            .parent()
            .context("metadata command directory")?;
        let mut artifacts = vec![
            report,
            self.artifact(&self.root.join("starter-inputs/effective-Cargo.toml"))?,
            self.artifact(
                &self
                    .root
                    .join(format!("starter-inputs/lock-{lock_digest}.lock")),
            )?,
        ];
        for file in ["intent.json", "stdout.bin", "stderr.bin", "completion.json"] {
            artifacts.push(self.artifact(&command.join(file))?);
        }
        metadata.verify_artifacts()?;
        inputs.verify(true)?;
        self.receipt.starter_resolution_artifacts = artifacts;
        self.checkpoint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_install_checks_the_whole_starter_lock_and_metadata() {
        let registry = "sparse+http://127.0.0.1:5432/verified/index/";
        let root = ("calc", "0.1.0");
        let names = ["cli".to_owned(), "runtime".to_owned()];
        let sums = BTreeMap::from([("runtime".to_owned(), "a".repeat(64))]);
        let text = format!(
            "version = 4\n\n[[package]]\nname='calc'\nversion='0.1.0'\n\n\
             [[package]]\nname='runtime'\nversion='1.0.0'\nsource='{registry}'\nchecksum='{}'\n\n\
             [[package]]\nname='third'\nversion='0.4.1'\nsource='{CRATES_IO}'\nchecksum='{}'\n",
            sums["runtime"],
            "b".repeat(64)
        );
        let graph = json!({"packages":[
            {"name":"calc", "version":"0.1.0", "source":null},
            {"name":"runtime","version":"1.0.0", "source":registry},
            {"name":"third","version":"0.4.1", "source":CRATES_IO}
        ]});
        let check = |lock: &str, graph: &Value| {
            check_lock(lock, graph, root, "1.0.0", registry, &sums, &names)
        };
        check(&text, &graph).unwrap();
        for changed in [
            text.replace(registry, CRATES_IO),
            text.replace("1.0.0", "1.0.1"),
            text.replace(&sums["runtime"], &"c".repeat(64)),
            text.replace("name='runtime'", "name='cli'"),
            text.replace(CRATES_IO, "git+https://example.invalid/foreign"),
            text.replace(CRATES_IO, registry),
            text.replace(&format!("source='{CRATES_IO}'"), ""),
            format!("{text}\n[[package]]\nname='local'\nversion='1'\n"),
            format!("{text}\n[patch]\n"),
            format!("{text}\n[[package]]\nname='runtime'\nversion='1.1.0'\nsource='{CRATES_IO}'\n"),
        ] {
            assert!(check(&changed, &graph).is_err(), "accepted {changed}");
        }
        let mut changed = graph.clone();
        changed["packages"][1]["source"] = json!(CRATES_IO);
        assert!(check(&text, &changed).is_err());
        changed = graph.clone();
        changed["packages"].as_array_mut().unwrap().pop();
        assert!(check(&text, &changed).is_err());
        for directive in ["patch.crates-io", "replace"] {
            let patched = format!("[{directive}]\n'other' = {{ path = '/local' }}\n");
            assert!(
                !crate::local_registry::manifest_isolation_violations(&patched, &sums).is_empty()
            );
        }
    }
}
