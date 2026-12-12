//! Bind a served install-root lock to the final local registry, leaving the
//! root's own archive checksum external to the archive.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, value};

use super::{PublishedCrate, REGISTRY_NAME, provenance::extract_package_to, sha256_hex_file};

pub(super) struct Prepared {
    pub contents: String,
    dependencies: BTreeMap<String, String>,
}

pub(super) fn prepare(
    original: &str,
    root: &str,
    version: &str,
    index: &str,
    release_names: &[String],
    finalized: &BTreeMap<String, String>,
) -> Result<Prepared> {
    let mut doc = original
        .parse::<DocumentMut>()
        .context("parsing original CLI lock")?;
    ensure!(
        doc.get("version").and_then(|v| v.as_integer()) == Some(4),
        "unsupported CLI lock format"
    );
    let rows = doc
        .get_mut("package")
        .and_then(|v| v.as_array_of_tables_mut())
        .context("CLI lock lacks packages")?;
    let mut seen = BTreeSet::new();
    let mut dependencies = BTreeMap::new();
    for row in rows.iter_mut() {
        let name = row
            .get("name")
            .and_then(|v| v.as_str())
            .context("lock row lacks a name")?
            .to_owned();
        if !release_names.contains(&name) {
            ensure!(
                row.get("source").and_then(|v| v.as_str()).is_some(),
                "unbound non-release lock package {name}"
            );
            continue;
        }
        ensure!(
            row.get("version").and_then(|v| v.as_str()) == Some(version)
                && seen.insert(name.clone()),
            "ambiguous release lock identity for {name}"
        );
        if name == root {
            ensure!(
                !row.contains_key("source") && !row.contains_key("checksum"),
                "install root must be source-less in its packaged lock"
            );
            continue;
        }
        let checksum = finalized
            .get(&name)
            .with_context(|| format!("no finalized served archive for {name}"))?;
        ensure!(
            checksum.len() == 64
                && checksum
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid served checksum for {name}"
        );
        for (field, expected) in [("source", index), ("checksum", checksum.as_str())] {
            if let Some(existing) = row.get(field) {
                ensure!(
                    existing.as_str() == Some(expected),
                    "conflicting {field} for {name}"
                );
            } else {
                row.insert(field, value(expected));
            }
        }
        dependencies.insert(name, checksum.clone());
    }
    ensure!(
        seen.contains(root),
        "packaged lock lacks install root {root}"
    );
    Ok(Prepared {
        contents: doc.to_string(),
        dependencies,
    })
}

/// The staged bytes and indexes have already been checked against the in-memory
/// archive inventory. Reconstruct the lock from the preserved original and
/// obtain Cargo's full locked resolution before the fresh install home is used.
pub(super) fn verify_before_install(
    evidence: &Path,
    site: &Path,
    root: &str,
    version: &str,
    index: &str,
    published: &[PublishedCrate],
) -> Result<()> {
    let selected = published
        .iter()
        .find(|p| p.name == root && p.version == version)
        .context("missing install root archive identity")?;
    let member = format!("{root}-{version}");
    let original = evidence.join("original").join(format!("{member}.crate"));
    let served = site
        .join("crates")
        .join(root)
        .join(version)
        .join("download");
    ensure!(
        sha256_hex_file(&served)? == selected.checksum,
        "staged install root checksum differs"
    );
    let before = tempfile::tempdir()?;
    let after = tempfile::tempdir()?;
    extract_package_to(&original, before.path(), &member)?;
    extract_package_to(&served, after.path(), &member)?;
    let original_lock = fs::read_to_string(before.path().join(&member).join("Cargo.lock"))?;
    let package = after.path().join(&member);
    let lock = package.join("Cargo.lock");
    let finalized = published
        .iter()
        .map(|p| (p.name.clone(), p.checksum.clone()))
        .collect();
    let names = published.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let expected = prepare(&original_lock, root, version, index, &names, &finalized)?;
    ensure!(
        fs::read(&lock)? == expected.contents.as_bytes(),
        "served CLI lock differs from finalized archive bindings"
    );

    let out = evidence.join("install-lock");
    fs::create_dir(&out)?;
    fs::write(out.join("original.Cargo.lock"), &original_lock)?;
    fs::write(out.join("served.Cargo.lock"), &expected.contents)?;
    let home = tempfile::tempdir()?;
    let target = tempfile::tempdir()?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let registry = format!("registries.{REGISTRY_NAME}.index=\"{index}\"");
    let args = [
        "--config",
        &registry,
        "metadata",
        "--locked",
        "--format-version",
        "1",
    ];
    let write = |file: &str, data: Value| -> Result<()> {
        Ok(fs::write(
            out.join(file),
            serde_json::to_vec_pretty(&data)?,
        )?)
    };
    write(
        "request.json",
        json!({"program":cargo,"argv":args,"cwd":package,"CARGO_HOME":home.path(),"CARGO_TARGET_DIR":target.path()}),
    )?;
    let result = Command::new(cargo)
        .args(args)
        .current_dir(&package)
        .env("CARGO_HOME", home.path())
        .env("CARGO_TARGET_DIR", target.path())
        .output()
        .context("resolving verified served CLI Cargo.lock")?;
    fs::write(out.join("metadata.json"), &result.stdout)?;
    fs::write(out.join("stderr.log"), &result.stderr)?;
    write("status.json", json!({"exit_code":result.status.code()}))?;
    ensure!(
        result.status.success(),
        "Cargo refused the served CLI lock ({}): {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    ensure!(
        fs::read(&lock)? == expected.contents.as_bytes(),
        "Cargo changed the served lock during locked resolution"
    );
    let graph: Value = serde_json::from_slice(&result.stdout)?;
    verify_graph(
        &graph,
        &package.join("Cargo.toml"),
        (root, version),
        version,
        index,
        &names,
        &expected.dependencies,
    )?;
    write(
        "verified.json",
        json!({
            "root":root,"version":version,"external_root_archive_sha256":selected.checksum,
            "registry":index,"dependency_checksums":expected.dependencies,
            "original_lock_sha256":sha256_hex_file(&out.join("original.Cargo.lock"))?,
            "served_lock_sha256":sha256_hex_file(&lock)?,
            "locked_metadata_sha256":sha256_hex_file(&out.join("metadata.json"))?,
            "package_first_qualified":false
        }),
    )
}

pub(super) fn verify_graph(
    graph: &Value,
    manifest: &Path,
    root: (&str, &str),
    version: &str,
    index: &str,
    names: &[String],
    expected: &BTreeMap<String, String>,
) -> Result<()> {
    let root_id = graph["resolve"]["root"]
        .as_str()
        .context("missing locked resolution root")?;
    ensure!(
        graph["workspace_members"] == json!([root_id]),
        "unexpected workspace in locked resolution"
    );
    let mut nodes = BTreeMap::new();
    for node in graph["resolve"]["nodes"]
        .as_array()
        .context("missing resolution nodes")?
    {
        let id = node["id"].as_str().context("missing node ID")?;
        let deps = node["dependencies"]
            .as_array()
            .context("missing resolved dependencies")?
            .iter()
            .map(|d| d.as_str().context("missing dependency ID"))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            nodes.insert(id, deps).is_none(),
            "duplicate resolution node {id}"
        );
    }
    let mut reachable = BTreeSet::new();
    let mut pending = vec![root_id];
    while let Some(id) = pending.pop() {
        if reachable.insert(id) {
            pending.extend(
                nodes
                    .get(id)
                    .with_context(|| format!("missing resolved node {id}"))?,
            );
        }
    }
    ensure!(
        reachable.len() == nodes.len(),
        "disconnected nodes in locked resolution"
    );
    let mut selected = BTreeSet::new();
    let mut found_root = false;
    for p in graph["packages"]
        .as_array()
        .context("missing resolved packages")?
    {
        let name = p["name"].as_str().context("missing resolved name")?;
        let id = p["id"].as_str().context("missing resolved package ID")?;
        ensure!(
            reachable.remove(id),
            "package {id} duplicated or absent from locked resolution"
        );
        if id == root_id {
            ensure!(
                !found_root
                    && name == root.0
                    && p["version"] == root.1
                    && p.get("source") == Some(&Value::Null)
                    && fs::canonicalize(
                        p["manifest_path"]
                            .as_str()
                            .context("missing root manifest")?
                    )? == fs::canonicalize(manifest)?,
                "resolved workspace root identity differs"
            );
            found_root = true;
        } else if names.iter().any(|n| n == name) || p["source"] == index {
            ensure!(
                p["version"] == version
                    && p["source"] == index
                    && expected.contains_key(name)
                    && selected.insert(name),
                "unexpected source, version or package in verified registry resolution: {id}"
            );
        } else {
            ensure!(
                p["source"].is_string(),
                "unexpected local source in locked resolution: {id}"
            );
        }
    }
    ensure!(
        found_root && reachable.is_empty() && selected.len() == expected.len(),
        "locked resolution omits selected packages"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_resolution_requires_one_connected_node_per_package() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let graph = json!({"workspace_members":["root"], "resolve":{"root":"root","nodes":[
            {"id":"root","dependencies":["dep"]},{"id":"dep","dependencies":[]}]},
            "packages":[{"name":"cli","version":"1","id":"root","manifest_path":file.path(),"source":null},
            {"name":"dep","version":"1","id":"dep","source":"registry"}]});
        let names = vec!["cli".into(), "dep".into()];
        let deps = BTreeMap::from([("dep".into(), "a".repeat(64))]);
        let check = |g| verify_graph(g, file.path(), ("cli", "1"), "1", "registry", &names, &deps);
        check(&graph).unwrap();
        let mut broken = graph.clone();
        broken["resolve"]["nodes"][0]["dependencies"] = json!([]);
        assert!(check(&broken).is_err());
        let mut broken = graph.clone();
        broken["resolve"]["nodes"][0]["dependencies"] = json!(["unknown"]);
        assert!(check(&broken).is_err());
        let mut broken = graph.clone();
        broken["packages"].as_array_mut().unwrap().pop();
        assert!(check(&broken).is_err());
        let mut broken = graph.clone();
        broken["packages"][0]
            .as_object_mut()
            .unwrap()
            .remove("source");
        assert!(check(&broken).is_err());
        let mut broken = graph.clone();
        broken["packages"][1]["source"] = json!("different-registry");
        assert!(check(&broken).is_err());
    }

    #[test]
    fn only_final_dependency_bindings_change() {
        let original = "version = 4\n\n[[package]]\nname = 'cli'\nversion = '1'\n\n[[package]]\nname = 'dep'\nversion = '1'\n\n[[package]]\nname = 'other'\nversion = '2'\nsource = 'registry+elsewhere'\n";
        let names = ["cli".to_owned(), "dep".to_owned()];
        let sums = BTreeMap::from([("dep".to_owned(), "a".repeat(64))]);
        let build = |s: &str| {
            prepare(
                s,
                "cli",
                "1",
                "sparse+http://localhost/index/",
                &names,
                &sums,
            )
        };
        let lock = build(original).unwrap();
        assert_eq!(lock.dependencies, sums);
        assert_eq!(build(&lock.contents).unwrap().contents, lock.contents);
        assert!(
            lock.contents
                .ends_with(original.split("[[package]]").last().unwrap())
        );
        assert!(prepare(original, "cli", "1", "url", &names, &BTreeMap::new()).is_err());
        for invalid in [
            original.replace("name = 'dep'", "name = 'dep'\nchecksum = 'wrong'"),
            original.replace("name = 'dep'", "name = 'dep'\nsource = 'wrong'"),
            original.replace("name = 'cli'", "name = 'cli'\nsource = 'wrong'"),
            original.replace("name = 'cli'", "name = 'dep'"),
        ] {
            assert!(build(&invalid).is_err());
        }
    }
}
