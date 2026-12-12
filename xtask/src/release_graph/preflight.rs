//! Non-publishing checks used by the shell entry points. Keep filesystem paths
//! native and validate the entire plan before emitting lines for other tools.

use super::{
    CargoMetadata, CargoPackage, load_cargo_metadata, order_workspace_crates, ordered_crate_names,
    release_dependency_edges,
};
use crate::policy::{package_boundary, workspace_root};
use anyhow::{Context, Result, ensure};
use std::path::Path;
use std::process::Command;

fn plan<'a>(
    root: &Path,
    metadata: &'a CargoMetadata,
    selected: Option<&str>,
) -> Result<Vec<&'a CargoPackage>> {
    let order = ordered_crate_names(root)?;
    let cargo_order = order_workspace_crates(metadata)?;
    ensure!(
        cargo_order == order,
        "Cargo crates.io selection or order differs from the committed release graph: \
         {order:?}, Cargo: {cargo_order:?}"
    );
    if let Some(name) = selected {
        ensure!(
            order.iter().any(|s| s == name),
            "{name} is outside the release graph"
        );
    }
    let mut packages = Vec::new();
    let mut findings = Vec::new();
    for name in order
        .iter()
        .filter(|name| selected.is_none_or(|s| s == *name))
    {
        let pkg = metadata
            .packages
            .iter()
            .find(|p| &p.name == name)
            .with_context(|| format!("{name} is missing from Cargo metadata"))?;
        for (key, value) in [
            ("description", &pkg.description),
            ("license", &pkg.license),
            ("repository", &pkg.repository),
        ] {
            if value.as_ref().is_none_or(|v| v.trim().is_empty()) {
                findings.push(format!("{name}: missing {key}"));
            }
        }
        let package = package_boundary::package_table(&pkg.manifest_path)?;
        if !package_boundary::explicit_publish(&package) {
            findings.push(format!("{name}: missing explicit package.publish"));
        }
        for key in ["name", "version", "edition", "readme"] {
            if !package.contains_key(key) {
                findings.push(format!("{name}: missing {key}"));
            }
        }
        packages.push(pkg);
    }
    ensure!(findings.is_empty(), "{}", findings.join("\n"));
    Ok(packages)
}

pub(super) fn describe(root: &Path) -> Result<()> {
    let metadata = load_cargo_metadata(root)?;
    let packages = plan(root, &metadata, None)?;
    let names = packages.iter().map(|p| p.name.clone()).collect();
    let edges = release_dependency_edges(&metadata, &names)?;
    for package in packages {
        let deps: Vec<_> = edges
            .iter()
            .filter(|(_, dependent)| dependent.contains(&package.name))
            .map(|(name, _)| name.as_str())
            .collect();
        let summary = if deps.is_empty() {
            "no workspace deps".to_owned()
        } else {
            format!("depends on: {}", deps.join(", "))
        };
        println!("{} v{} ({summary})", package.name, package.version);
    }
    Ok(())
}

pub fn check_publishable(selected: Option<&str>) -> Result<()> {
    let root = workspace_root()?;
    let metadata = load_cargo_metadata(&root)?;
    let packages = plan(&root, &metadata, selected)?;
    for package in &packages {
        let dir = package
            .manifest_path
            .parent()
            .context("manifest has no parent")?;
        let name = &package.name;
        ensure!(
            package
                .readme
                .as_ref()
                .is_some_and(|readme| dir.join(readme).is_file()),
            "{name}: missing package readme"
        );
        ensure!(
            dir.join("LICENSE-MIT").is_file() || dir.join("LICENSE").is_file(),
            "{name}: no LICENSE-MIT or LICENSE file"
        );
        let output = Command::new("cargo")
            .args(["package", "--locked", "--list", "-p", name])
            .current_dir(&root)
            .output()
            .with_context(|| format!("listing {name}"))?;
        ensure!(
            output.status.success() && !output.stdout.is_empty(),
            "{name}: cargo package --list failed or empty: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        println!("{name}: metadata and cargo package --list passed");
    }
    println!("Checked {} release crate(s).", packages.len());
    Ok(())
}
