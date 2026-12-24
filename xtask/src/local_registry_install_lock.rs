//! Bind a served install-root lock to the final local registry, leaving the
//! root's own archive checksum external to the archive.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, value};

use super::{
    PublishedCrate, locked_metadata_request,
    provenance::{Provenance, extract_package_to},
    run_locked_metadata, sha256_hex_file, single_journal,
};
use crate::local_release_command::{sha256, write_atomic_new};

pub(crate) struct Prepared {
    pub contents: String,
    pub(crate) dependencies: BTreeMap<String, String>,
}

pub(crate) fn prepare(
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
    provenance: &Provenance,
    site: &Path,
    root: &str,
    version: &str,
    index: &str,
    published: &[PublishedCrate],
) -> Result<()> {
    let evidence = provenance.root();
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

    let (out, mut journal) = single_journal(provenance, "install-lock")?;
    write_atomic_new(&out.join("original.Cargo.lock"), original_lock.as_bytes())?;
    write_atomic_new(&out.join("served.Cargo.lock"), expected.contents.as_bytes())?;
    let home = tempfile::tempdir()?;
    let target = tempfile::tempdir()?;
    let request = locked_metadata_request(
        std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
        &package,
        home.path(),
        target.path(),
        Some(index),
    )?;
    let observed = run_locked_metadata(&out, &mut journal, request)?;
    // Keep the exact metadata file consumed by the compiler-image verifier.
    // It is a byte-for-byte projection of the journal, never another launch.
    write_atomic_new(&out.join("metadata.json"), observed.stdout())?;
    ensure!(
        fs::read(&lock)? == expected.contents.as_bytes()
            && fs::read(out.join("served.Cargo.lock"))? == expected.contents.as_bytes()
            && fs::read(out.join("original.Cargo.lock"))? == original_lock.as_bytes(),
        "served or preserved lock changed during locked resolution"
    );
    let graph: Value = serde_json::from_slice(observed.stdout())?;
    verify_graph(
        &graph,
        &package.join("Cargo.toml"),
        (root, version),
        version,
        index,
        &names,
        &expected.dependencies,
    )?;
    let digest = sha256(observed.stdout());
    ensure!(
        sha256_hex_file(&out.join("metadata.json"))? == digest,
        "locked metadata projection changed"
    );
    let verified = json!({
        "source":provenance.command_source()?,
        "intent_sha256":observed.intent_sha256(),
        "root":root,"version":version,"external_root_archive_sha256":selected.checksum,
        "registry":index,"dependency_checksums":expected.dependencies,
        "original_lock_sha256":sha256(original_lock.as_bytes()),
        "served_lock_sha256":sha256(expected.contents.as_bytes()),
        "locked_metadata_sha256":digest,
        "package_first_qualified":false
    });
    write_atomic_new(
        &out.join("verified.json"),
        &serde_json::to_vec_pretty(&verified)?,
    )?;
    super::reconcile_single(&out, "install-lock", &observed)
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
    use crate::local_release_command::{
        CapturePolicy, CommandJournal, JournalLimits, ReleaseCommand, SourceBinding,
    };

    fn journal(root: &Path) -> CommandJournal {
        CommandJournal::create(
            root,
            SourceBinding {
                source_commit: "a".repeat(40),
                source_tree: "b".repeat(40),
                selected_version: "1.0.0".into(),
            },
            JournalLimits {
                commands: 1,
                request_bytes: 256 * 1024,
                completion_bytes: 64 * 1024,
            },
        )
        .unwrap()
    }

    fn child(root: &Path, script: &str, total_millis: u64) -> ReleaseCommand {
        let command = super::super::tests::fake_server_command(script);
        ReleaseCommand::new(
            "install-locked-metadata".into(),
            command.get_program().to_owned(),
            command.get_args().map(Into::into).collect(),
            root.to_path_buf(),
            Vec::new(),
            CapturePolicy {
                stdout_bytes: 16,
                stderr_bytes: 16,
                total_millis,
                ..super::super::release_policy()
            },
        )
        .unwrap()
    }

    fn record(root: &Path) -> Value {
        let bytes = fs::read(root.join("commands/00000001/completion.json")).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn staged_install_metadata_intent_failure_prevents_launch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut log = journal(root);
        let slot = root.join("commands/00000001");
        fs::create_dir(&slot).unwrap();
        let cmd = child(root, "open('launched','w').close()", 10_000);
        let Err(e) = run_locked_metadata(root, &mut log, cmd) else {
            panic!("intent collision admitted")
        };
        assert!(
            format!("{e:#}").contains("creating release command entry"),
            "{e:#}"
        );
        assert!(!root.join("launched").exists());
        assert!(slot.read_dir().unwrap().next().is_none());
    }

    #[test]
    fn staged_install_metadata_limits_and_deadline_refuse_partial_evidence() {
        for (script, timeout, overflow) in [
            (
                "import os,time; os.write(1,bytes([255])*32); time.sleep(10)",
                15_000,
                true,
            ),
            ("import time; time.sleep(10)", 500, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let mut log = journal(root);
            let cmd = child(root, script, timeout);
            let Err(error) = run_locked_metadata(root, &mut log, cmd) else {
                panic!("partial capture admitted")
            };
            let completion = record(root);
            let cause = completion["observed_failure"].as_str().unwrap();
            assert!(completion["natural_status"].is_null(), "{error:#}");
            assert_eq!(completion["stdout"]["capture_limit_exceeded"], overflow);
            if overflow {
                assert_eq!(
                    fs::read(root.join("commands/00000001/stdout.bin")).unwrap(),
                    vec![255; 16]
                );
            } else {
                assert!(
                    cause.contains("deadline")
                        || cause.contains("timed out")
                        || cause.contains("timeout"),
                    "{cause}"
                );
            }
            assert_eq!(completion["package_first_qualified"], false);
            assert!(!root.join("verified.json").exists());
        }
    }

    #[test]
    fn staged_install_metadata_rejects_missing_and_extra_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut log = journal(root);
        let cmd = child(root, "print('{}')", 10_000);
        let observed = run_locked_metadata(root, &mut log, cmd).unwrap();
        let extra = root.join("commands/00000002");
        fs::create_dir(&extra).unwrap();
        fs::copy(observed.completion_path(), extra.join("completion.json")).unwrap();
        let check = || super::super::reconcile_single(root, "install-lock", &observed);
        assert!(check().is_err());
        fs::rename(extra, root.join("orphan")).unwrap();
        check().unwrap();
        fs::rename(observed.completion_path(), root.join("missing")).unwrap();
        assert!(check().is_err());
    }

    #[test]
    fn staged_install_metadata_preserves_exit_on_recording_failure() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut log = journal(root);
        let cmd = child(
            root,
            "import sys; open('commands/00000001/completion.json','w').close(); sys.exit(23)",
            10_000,
        );
        let Err(e) = run_locked_metadata(root, &mut log, cmd) else {
            panic!("missing observation admitted")
        };
        let cause = format!("{e:#}");
        assert!(
            cause.contains("23") && cause.contains("completion.json"),
            "{cause}"
        );
        assert!(!root.join("verified.json").exists());
    }

    #[test]
    fn staged_install_metadata_cargo_refuses_a_missing_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut log = journal(root);
        let package = root.join("standalone λ");
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(package.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(
            package.join("Cargo.toml"),
            "[package]\nname='app'\nversion='1.0.0'\nedition='2024'\n[workspace]\n",
        )
        .unwrap();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let index = "sparse+http://127.0.0.1:9/verified/index/";
        let request = locked_metadata_request(
            cargo,
            &package,
            &root.join("home"),
            &root.join("target"),
            Some(index),
        )
        .unwrap();
        let config = format!("registries.adze-local.index=\"{index}\"");
        assert_eq!(
            request.arguments(),
            [
                "--config",
                &config,
                "metadata",
                "--locked",
                "--format-version",
                "1"
            ]
        );
        assert_eq!(request.cwd(), package);
        let Err(e) = run_locked_metadata(root, &mut log, request) else {
            panic!("missing lock admitted")
        };
        assert!(
            format!("{e:#}").contains("Cargo refused install-locked-metadata"),
            "{e:#}"
        );
        let intent: Value =
            serde_json::from_slice(&fs::read(root.join("commands/00000001/intent.json")).unwrap())
                .unwrap();
        crate::local_registry::tests::assert_cargo_intent(
            &intent,
            &root.join("home"),
            &root.join("target"),
        );
        let completion = record(root);
        assert!(completion["natural_status"].is_object());
        assert!(completion["observed_failure"].is_null());
        let stderr = fs::read_to_string(root.join("commands/00000001/stderr.bin")).unwrap();
        assert!(stderr.contains("--locked"), "{stderr}");
        assert!(!package.join("Cargo.lock").exists());
        assert!(!root.join("verified.json").exists());
    }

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
