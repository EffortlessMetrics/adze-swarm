//! Bind one Cargo selection to a fresh, compiler-reported public rustdoc artifact.

use crate::api_snapshot::{Profile, checked_stdout, extract_items, pinned};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
pub(super) struct Metadata {
    pub packages: Vec<Package>,
    pub workspace_root: PathBuf,
    target_directory: PathBuf,
    build_directory: PathBuf,
}

#[derive(Deserialize)]
pub(super) struct Package {
    pub id: String,
    pub name: String,
    pub version: String,
    pub manifest_path: PathBuf,
    pub targets: Vec<Target>,
    pub features: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize, PartialEq, Eq)]
pub(super) struct Target {
    pub name: String,
    pub kind: Vec<String>,
    pub crate_types: Vec<String>,
    pub src_path: PathBuf,
}

impl Target {
    pub fn is_library(&self) -> bool {
        self.kind.iter().any(|kind| {
            matches!(
                kind.as_str(),
                "lib" | "rlib" | "cdylib" | "dylib" | "staticlib" | "proc-macro"
            )
        })
    }
}

pub(super) struct Selection {
    pub name: &'static str,
    pub args: Vec<String>,
    pub expected: Option<&'static [&'static str]>,
    pub facade: Option<Profile>,
}

pub(super) fn selections(package: &str) -> Vec<Selection> {
    if package == "adze" {
        let mut runtime: Vec<_> = Profile::ALL
            .iter()
            .copied()
            .map(|p| Selection {
                name: p.name(),
                args: p.cargo_args(),
                expected: Some(p.resolved_features()),
                facade: Some(p),
            })
            .collect();
        runtime.push(Selection {
            name: "document-query",
            args: vec![
                "--no-default-features".into(),
                "--features".into(),
                "pure-rust,glr,serialization,ts-compat,query".into(),
            ],
            expected: Some(&[
                "glr",
                "pure-rust",
                "query",
                "serde",
                "serde_json",
                "serialization",
                "ts-compat",
            ]),
            // The pure-Rust node aliases have the same policy in all four
            // native profiles. The compiler selection above is independent.
            facade: Some(Profile::NativeGlr),
        });
        return runtime;
    }
    let mut profiles = vec![Selection {
        name: "default",
        args: vec![],
        expected: None,
        facade: None,
    }];
    if package == "adze-macro" {
        profiles.push(Selection {
            name: "pure-rust",
            args: vec!["--features".into(), "pure-rust".into()],
            expected: Some(&["pure-rust"]),
            facade: None,
        });
    }
    profiles
}

#[derive(Deserialize)]
struct Artifact {
    package_id: String,
    manifest_path: PathBuf,
    target: Target,
    features: Vec<String>,
    filenames: Vec<PathBuf>,
}

pub(super) fn artifact(
    messages: &str,
    package: &Package,
    target: &Target,
    profile: &Selection,
    expected: &Path,
) -> Result<Vec<String>> {
    let mut found = None;
    for line in messages.lines() {
        let message: serde_json::Value =
            serde_json::from_str(line).context("reading Cargo output")?;
        if message["reason"] != "compiler-artifact" || message["package_id"] != package.id {
            continue;
        }
        let mut item: Artifact = serde_json::from_value(message)?;
        if !item
            .filenames
            .iter()
            .any(|p| p.extension().is_some_and(|s| s == "json"))
        {
            continue;
        }
        ensure!(
            item.package_id == package.id
                && item.manifest_path == package.manifest_path
                && &item.target == target
                && item.filenames == [expected]
                && found.is_none(),
            "expected a single {} rustdoc artifact at {}",
            target.name,
            expected.display()
        );
        item.features.sort();
        if let Some(features) = profile.expected {
            ensure!(
                item.features == features,
                "{} {} artifact features {:?}, expected {:?}",
                package.name,
                profile.name,
                item.features,
                features
            );
        }
        found = Some(item.features);
    }
    found.with_context(|| format!("no {} rustdoc artifact for {}", target.name, profile.name))
}

pub(super) struct Extraction {
    pub format: u64,
    pub features: Vec<String>,
    pub lines: Vec<String>,
}

impl Metadata {
    pub fn read(root: &Path) -> Result<Self> {
        let metadata: Self = serde_json::from_str(&checked_stdout(
            pinned(root, "cargo").args(["metadata", "--no-deps", "--locked", "--format-version=1"]),
            "inventory Cargo metadata",
        )?)?;
        ensure!(
            metadata.workspace_root == root.canonicalize()?,
            "unexpected Cargo workspace"
        );
        std::fs::create_dir_all(&metadata.target_directory)?;
        Ok(metadata)
    }

    pub fn extract(
        &self,
        host: &str,
        package: &Package,
        target: &Target,
        selection: &Selection,
    ) -> Result<Extraction> {
        let private = tempfile::Builder::new()
            .prefix("api-inventory-")
            .tempdir_in(&self.target_directory)?;
        let parent = if target.kind == ["proc-macro"] {
            private.path().to_path_buf()
        } else {
            private.path().join(host)
        };
        let doc = parent.join("doc");
        std::fs::create_dir_all(&doc)?;
        let path = doc.join(format!("{}.json", target.name));
        let messages = checked_stdout(
            pinned(&self.workspace_root, "cargo")
                .env("CARGO_BUILD_BUILD_DIR", &self.build_directory)
                .args(["rustdoc", "--locked", "--manifest-path"])
                .arg(&package.manifest_path)
                .args(["--lib", "-p", &package.name])
                .args(&selection.args)
                .args(["--target", host, "--target-dir"])
                .arg(private.path())
                .args([
                    "--message-format=json-render-diagnostics",
                    "-Z",
                    "unstable-options",
                    "--output-format",
                    "json",
                    "--",
                    "--document-hidden-items",
                ]),
            "cargo rustdoc --document-hidden-items",
        )?;
        let features = artifact(&messages, package, target, selection, &path)?;
        let text = std::fs::read_to_string(path)?;
        let (format, lines) = extract_items(&text, &target.name, Some(&package.version))?;
        if lines
            .iter()
            .any(|s| s.contains(&self.workspace_root.to_string_lossy().to_string()))
        {
            bail!("local source path leaked into a public signature");
        }
        Ok(Extraction {
            format,
            features,
            lines,
        })
    }
}
