//! Bind Cargo's JSON output to the locked local packages and installed bytes.
//! This is a check of the files observed after Cargo 1.95 returns. The
//! executable it reports can have been renamed into the install root.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{FileIdentity, Provenance, copy_new, file_inventory, sha256_hex_file};
use crate::local_registry::LocalCliInstall;
use crate::local_release_command::sha256;

pub(crate) struct Build {
    pub(crate) root: Value,
    // The actual release packages Cargo compiled, indexed by package name.
    pub(crate) manifests: BTreeMap<String, PathBuf>,
    pub(crate) units: usize,
}

fn compiler_output(
    raw: &[u8],
    metadata: &Value,
    index: &str,
    package: &str,
    version: &str,
    binary: &str,
) -> Result<Build> {
    parse_compiler_output(
        raw,
        metadata,
        index,
        package,
        version,
        binary,
        |_, _, source| {
            ensure!(
                fs::symlink_metadata(source)?.is_file(),
                "compiler target source disagrees with locked package"
            );
            Ok(())
        },
    )
}

/// Live verification checks the extracted source on disk. Retained verification
/// checks the same package-relative target against the served archive because
/// the installation home is temporary.
pub(crate) fn parse_compiler_output(
    raw: &[u8],
    metadata: &Value,
    index: &str,
    package: &str,
    version: &str,
    binary: &str,
    check_source: impl Fn(&str, &Path, &Path) -> Result<()>,
) -> Result<Build> {
    // The preflight metadata has a path root. Cargo install instead builds
    // that package from the same sparse registry as its release dependencies.
    let root_id = format!("{index}#{package}@{version}");
    let mut ids = BTreeSet::new();
    let mut release = BTreeMap::new();
    for p in metadata["packages"].as_array().context("locked packages")? {
        let id = p["id"].as_str().context("locked package ID")?;
        if p["source"] == index {
            ensure!(
                release.insert(id, p).is_none(),
                "duplicate locked package ID"
            );
        } else if p["source"].is_string() {
            ids.insert(id);
        } else {
            ensure!(
                p["name"] == package
                    && p["version"] == version
                    && metadata["resolve"]["root"] == id
                    && release.insert(root_id.as_str(), p).is_none(),
                "unexpected path package in install metadata"
            );
        }
    }
    ensure!(
        release.contains_key(root_id.as_str()),
        "missing install root"
    );
    let mut root = None;
    let mut manifests = BTreeMap::new();
    let mut completed = false;
    let mut units = 0;
    for line in std::str::from_utf8(raw)?.lines().filter(|s| !s.is_empty()) {
        ensure!(!completed, "Cargo messages follow build-finished");
        let message: Value = serde_json::from_str(line).context("parsing Cargo install JSON")?;
        match message["reason"].as_str() {
            Some("build-finished") => {
                ensure!(message["success"] == true, "Cargo reported a failed build");
                completed = true;
            }
            Some("compiler-artifact") => {
                units += 1;
                let id = message["package_id"]
                    .as_str()
                    .context("compiler package ID")?;
                ensure!(
                    ids.contains(id) || release.contains_key(id),
                    "compiler package absent from the locked resolution: {id}"
                );
                if let Some(locked) = release.get(id) {
                    let name = locked["name"].as_str().context("locked package name")?;
                    let path = PathBuf::from(
                        message["manifest_path"]
                            .as_str()
                            .context("compiler manifest")?,
                    );
                    ensure!(
                        path.is_absolute()
                            && path.file_name() == Some("Cargo.toml".as_ref())
                            && message["fresh"] == false
                            && message["profile"]["test"] == false,
                        "expected an actual release package compilation for {name}"
                    );
                    let (relative, source) = verify_target(locked, &message["target"], &path)?;
                    check_source(name, relative, source)?;
                    if let Some(other) = manifests.insert(name.to_owned(), path.clone()) {
                        ensure!(other == path, "multiple compiler manifests for {name}");
                    }
                }
                if !message["executable"].is_null() {
                    let executable = Path::new(
                        message["executable"]
                            .as_str()
                            .context("binary compiler path")?,
                    );
                    let expected = format!("{binary}{}", std::env::consts::EXE_SUFFIX);
                    ensure!(
                        executable.is_absolute()
                            && executable.file_name() == Some(expected.as_ref())
                            && executable.parent().and_then(Path::file_name)
                                == Some("release".as_ref()),
                        "unexpected binary compiler path"
                    );
                    ensure!(
                        id == root_id
                            && root.is_none()
                            && message["target"]["kind"] == json!(["bin"])
                            && message["target"]["name"] == binary
                            && message["filenames"]
                                .as_array()
                                .is_some_and(|files| files.contains(&message["executable"])),
                        "unexpected or duplicate binary compiler artifact"
                    );
                    root = Some(message);
                }
            }
            Some("build-script-executed" | "compiler-message") => {
                let id = message["package_id"]
                    .as_str()
                    .context("message package ID")?;
                ensure!(
                    ids.contains(id) || release.contains_key(id),
                    "unresolved build message package: {id}"
                );
            }
            _ => anyhow::bail!("unrecognized Cargo install message"),
        }
    }
    let root = root.context("no binary compiler artifact in Cargo install output")?;
    ensure!(completed, "missing successful Cargo build-finished");
    ensure!(
        manifests.len() == release.len(),
        "missing release package compiler artifacts"
    );
    Ok(Build {
        root,
        manifests,
        units,
    })
}

/// Preflight and install have different homes. Compare the declared target
/// relative to its own package rather than accepting any file in that tree.
fn verify_target<'a>(
    locked: &'a Value,
    actual: &'a Value,
    manifest: &Path,
) -> Result<(&'a Path, &'a Path)> {
    let base = Path::new(
        locked["manifest_path"]
            .as_str()
            .context("locked manifest")?,
    )
    .parent()
    .context("locked package root")?;
    let targets = locked["targets"].as_array().context("locked targets")?;
    let mut matching = targets
        .iter()
        .filter(|target| target["kind"] == actual["kind"] && target["name"] == actual["name"]);
    let declared = matching.next().context("undeclared compiler target")?;
    ensure!(matching.next().is_none(), "ambiguous compiler target");
    let relative = Path::new(
        declared["src_path"]
            .as_str()
            .context("locked source path")?,
    )
    .strip_prefix(base)?;
    let source = Path::new(
        actual["src_path"]
            .as_str()
            .context("compiler source path")?,
    );
    ensure!(
        relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
            && source
                == manifest
                    .parent()
                    .context("compiler package root")?
                    .join(relative),
        "compiler target source disagrees with locked package"
    );
    Ok((relative, source))
}

/// Cargo's extraction marker is local state. Everything else, including
/// the served root lock and normalized manifest, must match the archive.
pub(super) fn verify_package(
    manifest: &Path,
    home: &Path,
    member: &str,
    checksum: &str,
    inventory: &Path,
) -> Result<()> {
    let source = fs::canonicalize(manifest.parent().context("manifest parent")?)?;
    let registry = fs::canonicalize(home)?.join("registry");
    let sources = registry.join("src");
    let bucket = source.parent().context("registry source bucket")?;
    ensure!(
        bucket.parent() == Some(sources.as_path())
            && manifest.file_name() == Some("Cargo.toml".as_ref())
            && source.file_name() == Some(member.as_ref())
            && fs::canonicalize(manifest)? == source.join("Cargo.toml"),
        "unexpected registry extraction for {member}"
    );
    let archive = registry
        .join("cache")
        .join(bucket.file_name().context("registry cache name")?)
        .join(format!("{member}.crate"));
    ensure!(
        fs::canonicalize(&archive)? == archive
            && fs::symlink_metadata(&archive)?.is_file()
            && sha256_hex_file(&archive)? == checksum,
        "cached archive differs from served {member}"
    );
    let expected: BTreeMap<String, FileIdentity> =
        serde_json::from_reader(fs::File::open(inventory)?)?;
    let mut actual = file_inventory(&source)?;
    ensure!(
        actual.remove(".cargo-ok").is_some()
            && serde_json::from_slice::<Value>(&fs::read(source.join(".cargo-ok"))?)?
                == json!({"v":1}),
        "missing Cargo extraction marker for {member}"
    );
    ensure!(
        actual.len() == expected.len()
            && expected.iter().all(|(path, identity)| {
                actual.get(path).is_some_and(|file| {
                    file.bytes == identity.bytes && file.sha256 == identity.sha256
                })
            }),
        "extracted compiler inputs differ from served {member}"
    );
    Ok(())
}

/// For registry installs Cargo may move the reported executable. Require
/// one matching compiler image in the fresh release/deps directory even
/// when the reported path still exists.
fn verify_executable(reported: &Path, target: &Path, installed: &Path) -> Result<PathBuf> {
    let output = fs::canonicalize(target)?.join("release");
    ensure!(
        reported.is_absolute()
            && reported.file_name() == installed.file_name()
            && fs::canonicalize(reported.parent().context("artifact parent")?)? == output,
        "reported executable outside the fresh release target"
    );
    let deps = output.join("deps");
    ensure!(
        fs::canonicalize(&deps)? == deps,
        "unexpected deps directory"
    );
    let size = fs::metadata(installed)?.len();
    let digest = sha256_hex_file(installed)?;
    let matches = |path: &Path, m: &fs::Metadata| -> Result<bool> {
        Ok(m.is_file() && m.len() == size && sha256_hex_file(path)? == digest)
    };
    match fs::symlink_metadata(reported) {
        Ok(m) => ensure!(
            matches(reported, &m)?,
            "reported executable differs from installed bytes"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut retained = None;
    for (count, entry) in fs::read_dir(&deps)?.enumerate() {
        ensure!(count < 16_384, "too many release dependency files");
        let path = entry?.path();
        if matches(&path, &fs::symlink_metadata(&path)?)? {
            ensure!(retained.is_none(), "ambiguous matching compiler images");
            retained = Some(path);
        }
    }
    let image = retained.context("no retained compiler image matches the installed executable")?;
    let name = image
        .file_stem()
        .and_then(|s| s.to_str())
        .context("compiler image name")?;
    let stem = installed
        .file_stem()
        .and_then(|s| s.to_str())
        .context("installed image name")?;
    ensure!(
        image.extension() == installed.extension()
            && name
                .strip_prefix(stem)
                .and_then(|suffix| suffix.strip_prefix('-'))
                .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        "unexpected retained compiler image name"
    );
    Ok(image)
}

impl Provenance {
    pub(in crate::local_registry) fn verify_install_build(
        &mut self,
        home: &Path,
        target: &Path,
        install: &LocalCliInstall,
        bin: &str,
    ) -> Result<()> {
        self.stage("verify_install_build")?;
        self.verify_archive_artifacts()?;
        let obs = install
            .cargo
            .as_ref()
            .context("missing journaled cargo install")?;
        obs.verify_artifacts()?;
        let observed = self
            .receipt
            .installed_image_observation
            .as_ref()
            .context("install observation")?;
        let package = &observed.requested_package;
        let version = &observed.requested_version;
        let index = self
            .receipt
            .verified_install_index
            .as_deref()
            .context("verified install index")?;
        let locked = serde_json::from_reader(fs::File::open(
            self.root.join("install-lock/metadata.json"),
        )?)?;
        let build = compiler_output(obs.stdout(), &locked, index, package, version, bin)?;
        let mut verified = BTreeMap::new();
        for (name, manifest) in &build.manifests {
            let archive = self
                .receipt
                .archives
                .iter()
                .find(|a| &a.name == name)
                .context("compiler input missing from release graph")?;
            let checksum = &archive
                .served
                .as_ref()
                .context("missing served archive")?
                .sha256;
            let inventory = &archive
                .served_members
                .as_ref()
                .context("missing archive member list")?
                .path;
            verify_package(
                manifest,
                home,
                &format!("{name}-{version}"),
                checksum,
                &self.root.join(inventory),
            )?;
            verified.insert(name, checksum);
        }
        let tracking_path = self.root.join("install/cargo-tracking.json");
        copy_new(
            &install.install_root.path().join(".crates2.json"),
            &tracking_path,
        )?;
        let tracking: Value = serde_json::from_slice(&fs::read(&tracking_path)?)?;
        let installs = tracking["installs"]
            .as_object()
            .context("cargo install tracking")?;
        let key = format!("{package} {version} ({index})");
        let record = installs
            .get(&key)
            .context("wrong installed package identity")?;
        let compiler = record["rustc"].as_str().context("tracked compiler")?;
        let mut hosts = compiler
            .lines()
            .filter_map(|line| line.strip_prefix("host: "));
        let host = hosts.next().context("tracked compiler host")?;
        ensure!(
            installs.len() == 1
                && record["bins"] == json!([format!("{bin}{}", std::env::consts::EXE_SUFFIX)])
                && record["version_req"] == format!("={version}")
                && record["profile"] == "release"
                && compiler.lines().any(|line| {
                    line.strip_prefix("release: ")
                        == Some(crate::local_release_receipt::INSTALL_RUST_RELEASE)
                })
                && !host.is_empty()
                && hosts.next().is_none()
                && record["target"] == host,
            "unexpected cargo install tracking record"
        );

        let reported = Path::new(
            build.root["executable"]
                .as_str()
                .context("binary artifact path")?,
        );
        let image = verify_executable(reported, target, &install.binary_path)?;
        let saved = self.root.join("install/compiler-image.bin");
        copy_new(&image, &saved)?;
        let retained = self.artifact(&saved)?;
        install.verify_image()?;
        ensure!(
            retained.sha256 == sha256_hex_file(&install.binary_path)?,
            "retained image changed"
        );
        let report = self.write_json("install/verified-build.json", &json!({
            "source": self.command_source()?,
            "intent_sha256": obs.intent_sha256(),
            "stdout_sha256": sha256(obs.stdout()),
            "locked_metadata_sha256": sha256_hex_file(&self.root.join("install-lock/metadata.json"))?,
            "compiler_units": build.units,
            "verified_package_archives": verified,
            "binary_artifact": build.root,
            "installed_package": key,
            "tracking": record,
            "matching_deps_image": image,
            "retained": retained,
            "installed": observed.observed_image,
            "scope": "Cargo 1.95 locked resolution, extracted release packages, compiler output and installed file observations. No immutable execution or cross-platform claim."
        }))?;
        self.receipt.install_build_artifacts =
            vec![retained, report, self.artifact(&tracking_path)?];
        let command = obs
            .completion_path()
            .parent()
            .context("install command directory")?;
        for file in ["intent.json", "stdout.bin", "stderr.bin", "completion.json"] {
            let path = command.join(file);
            self.receipt
                .install_build_artifacts
                .push(self.artifact(&path)?);
        }
        obs.verify_artifacts()?;
        self.checkpoint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_install_rejects_incomplete_or_unrelated_cargo_output() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("Cargo.toml");
        let source = dir.path().join("main.rs");
        fs::write(&source, "fn main() {}").unwrap();
        let id = "sparse+http://127.0.0.1:1234/index/";
        let target = json!({"name":"cli", "kind":["bin"], "src_path":source});
        let metadata = json!({
            "packages":[
                {"id":"path+root", "source":null, "name":"fixture", "version":"1.0.0",
                 "manifest_path":manifest, "targets":[target]},
                {"id":"registry+external#other@1.0.0","source":"registry+external"}
            ],
            "resolve":{"root":"path+root"}
        });
        let binary = format!("cli{}", std::env::consts::EXE_SUFFIX);
        let executable = dir.path().join("release").join(&binary);
        let artifact = json!({
            "reason":"compiler-artifact", "package_id":format!("{id}#fixture@1.0.0"),
            "target":target, "manifest_path":manifest, "profile":{"test":false},
            "fresh":false, "executable":executable, "filenames":[executable]
        });
        let finished = json!({"reason":"build-finished","success":true});
        let parse = |messages: &[&Value]| {
            let raw = messages
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            compiler_output(raw.as_bytes(), &metadata, id, "fixture", "1.0.0", "cli")
        };
        assert_eq!(parse(&[&artifact, &finished]).unwrap().units, 1);
        // Keep filenames consistent with the claimed executable so this
        // specifically checks the recorded path and its native basename.
        let mut accepted = Vec::new();
        for replacement in [
            json!("unrelated"),
            json!(1),
            json!(dir.path().join("release/OtherName")),
            json!(dir.path().join("other").join(&binary)),
        ] {
            let mut wrong = artifact.clone();
            wrong["executable"] = replacement.clone();
            wrong["filenames"] = json!([replacement]);
            if parse(&[&wrong, &finished]).is_ok() {
                accepted.push(replacement);
            }
        }
        let mut wrong = artifact.clone();
        wrong["manifest_path"] = json!(dir.path().join("Wrong.toml"));
        if parse(&[&wrong, &finished]).is_ok() {
            accepted.push(wrong["manifest_path"].clone());
        }
        assert!(accepted.is_empty(), "accepted compiler paths: {accepted:?}");
        assert!(parse(&[&finished]).is_err());
        assert!(parse(&[&artifact]).is_err());
        assert!(parse(&[&artifact, &artifact, &finished]).is_err());
        assert!(parse(&[&artifact, &finished, &finished]).is_err());
        assert!(
            parse(&[
                &artifact,
                &json!({"reason":"build-finished","success":false})
            ])
            .is_err()
        );
        for (field, value) in [
            ("/package_id", json!("registry+external#other@1.0.0")),
            ("/package_id", json!(format!("{id}#fixture@1.0.1"))),
            ("/target/name", json!("other")),
            ("/target/kind", json!(["lib"])),
            ("/target/src_path", json!(manifest)),
            ("/profile/test", json!(true)),
            ("/fresh", json!(true)),
            ("/filenames", json!([])),
        ] {
            let mut wrong = artifact.clone();
            *wrong.pointer_mut(field).unwrap() = value;
            assert!(parse(&[&wrong, &finished]).is_err(), "accepted {field}");
        }
        let mut extra = artifact.clone();
        extra["package_id"] = json!("path+unrelated");
        extra["executable"] = Value::Null;
        assert!(parse(&[&extra, &artifact, &finished]).is_err());
    }

    #[test]
    fn staged_install_requires_exactly_one_matching_compiler_image() {
        let target = tempfile::tempdir().unwrap();
        let deps = target.path().join("release/deps");
        fs::create_dir_all(&deps).unwrap();
        let binary = format!("cli{}", std::env::consts::EXE_SUFFIX);
        let installed = target.path().join(&binary);
        let reported = target.path().join("release").join(&binary);
        let image = deps.join(format!(
            "cli-abcdef0123456789{}",
            std::env::consts::EXE_SUFFIX
        ));
        let verify = || verify_executable(&reported, target.path(), &installed);
        fs::write(&installed, b"abc").unwrap();
        assert!(verify().is_err());
        fs::write(&image, b"def").unwrap();
        assert!(verify().is_err());
        fs::write(&image, b"abc").unwrap();
        assert_eq!(verify().unwrap(), image.canonicalize().unwrap());
        fs::write(&reported, b"xyz").unwrap();
        assert!(verify().is_err());
        fs::write(&reported, b"abc").unwrap();
        assert!(verify().is_ok());
        assert!(verify_executable(&installed, target.path(), &installed).is_err());
        fs::write(deps.join("another-image"), b"abc").unwrap();
        assert!(verify().is_err());
    }
}
