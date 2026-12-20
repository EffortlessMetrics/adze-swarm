//! Small actual Git/tar/Cargo controls. No full release graph is packaged here.

use super::super::{
    CargoMetadata, IsolatedRegistry, check_selected_versions, inject_registry_deps_into_crate,
    served_metadata_output, sha256_hex, sparse_index_file, validate_served_metadata,
    write_registry_config, write_sparse_index_entry,
};
use super::*;
use serde_json::{Value, json};

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Release fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .expect("git fixture command");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn source_fixture() -> TempDir {
    let fixture = tempfile::Builder::new()
        .prefix("adze source λ with spaces-")
        .tempdir()
        .expect("source fixture");
    let root = fixture.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(
        root.join("pkg/Cargo.toml"),
        "[package]\nname='fixture'\nversion='1.0.0'\n",
    )
    .unwrap();
    fs::write(root.join(".gitignore"), "ignored-output\n").unwrap();
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "source fixture"]);
    fixture
}

fn new_evidence(source: &Path, parent: &Path) -> Provenance {
    Provenance::create(
        source,
        Some(&parent.join("evidence")),
        "1.0.0",
        &["fixture".into()],
    )
    .unwrap()
}

fn archive_fixture() -> TempDir {
    let fixture = tempfile::Builder::new()
        .prefix("adze archive λ with spaces-")
        .tempdir()
        .unwrap();
    let root = fixture.path().join("fixture-1.0.0");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\nname='fixture'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nalias={package='adze',version='0.10.0'}\n").unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn value() -> u8 { 42 }\n").unwrap();
    fs::write(
        root.join("binary.dat"),
        [0, 255, 128, 13, 10, 195, 169, 0, 254],
    )
    .unwrap();
    pack_fixture(
        fixture.path(),
        &fixture.path().join("input.crate"),
        &["fixture-1.0.0"],
    );
    fixture
}

fn pack_fixture(parent: &Path, archive: &Path, members: &[&str]) {
    // System `tar` on Windows mangles non-ANSI (Unicode) paths to `?`, so
    // pack through Python's tarfile with paths as argv data (as the
    // production archive helper does); fall back to `tar` without Python.
    const PACK: &str = "import sys,tarfile\nwith tarfile.open(sys.argv[1],'w:gz') as t:\n for m in sys.argv[3:]: t.add(sys.argv[2]+'/'+m, arcname=m)\n";
    for interpreter in ["python3", "python"] {
        match Command::new(interpreter)
            .args(["-c", PACK])
            .arg(archive)
            .arg(parent)
            .args(members)
            .env("PYTHONUTF8", "1")
            .status()
        {
            Ok(status) if status.success() => return,
            // An interpreter that ran but failed must not silently fall
            // through to system `tar` when any path is non-ASCII: `tar`
            // would mangle it to `?` and build a corrupt fixture that
            // fails later for an unrelated-looking reason.
            Ok(status)
                if std::iter::once(parent.to_string_lossy())
                    .chain(std::iter::once(archive.to_string_lossy()))
                    .chain(members.iter().map(|m| std::borrow::Cow::Borrowed(*m)))
                    .any(|text| !text.is_ascii()) =>
            {
                panic!(
                    "tar fixture creation via {interpreter} failed ({status}) \
                     with non-ASCII paths; refusing lossy `tar` fallback"
                )
            }
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => panic!("tar fixture creation via {interpreter}: {error}"),
        }
    }
    let status = Command::new("tar")
        .args(["-czf", "-", "--"])
        .stdout(fs::File::create(archive).unwrap())
        .current_dir(parent)
        .args(members)
        .status()
        .unwrap();
    assert!(status.success(), "tar fixture creation");
}

fn expected() -> BTreeMap<String, String> {
    BTreeMap::from([("adze".into(), "0.10.0".into())])
}

#[test]
fn test_provenance_hashes_arbitrary_binary_bytes_without_text_conversion() {
    let bytes = [0, 255, 128, 13, 10, 195, 169, 0, 254];
    let expected = "9cb93d260e3f6316401e427d9e51620936be415a86135e7689bd84027e09d12d";
    assert_eq!(sha256_hex(&bytes).unwrap(), expected);
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), bytes).unwrap();
    assert_eq!(sha256_hex_file(file.path()).unwrap(), expected);
}

#[test]
fn test_provenance_rejects_dirty_untracked_and_wrong_version_sources() {
    let fixture = source_fixture();
    let root = fixture.path();
    clean_source_identity(root).unwrap();
    let manifest = fs::read(root.join("pkg/Cargo.toml")).unwrap();
    fs::write(root.join("pkg/Cargo.toml"), "changed").unwrap();
    assert!(
        clean_source_identity(root)
            .unwrap_err()
            .to_string()
            .contains("requires clean")
    );
    fs::write(root.join("pkg/Cargo.toml"), manifest).unwrap();
    fs::write(root.join("untracked.rs"), "untracked source").unwrap();
    assert!(
        clean_source_identity(root)
            .unwrap_err()
            .to_string()
            .contains("requires clean")
    );
    let versions = BTreeMap::from([
        ("first".into(), "1.0.0".into()),
        ("last".into(), "1.0.1".into()),
    ]);
    let error = check_selected_versions(&versions, "1.0.0").unwrap_err();
    assert!(error.to_string().contains("`last` version `1.0.1`"));
    assert!(check_selected_versions(&versions, "^1.0").is_err());
}

#[test]
fn test_provenance_snapshot_is_owned_and_detects_source_snapshot_archive_changes() {
    let fixture = source_fixture();
    let parent = tempfile::tempdir().unwrap();
    fs::write(
        fixture.path().join("ignored-output"),
        "must not enter export",
    )
    .unwrap();
    let mut evidence = new_evidence(fixture.path(), parent.path());
    let snapshot = evidence.snapshot().unwrap();
    assert!(!snapshot.starts_with(fixture.path()));
    assert!(!snapshot.join("ignored-output").exists());
    assert_eq!(
        evidence.source_commit().unwrap(),
        git_text(fixture.path(), &["rev-parse", "HEAD"]).unwrap()
    );
    evidence.verify_source(&snapshot).unwrap();
    fs::write(fixture.path().join("new-source.rs"), "changed").unwrap();
    assert!(
        evidence
            .verify_source(&snapshot)
            .unwrap_err()
            .to_string()
            .contains("requires clean")
    );
    fs::remove_file(fixture.path().join("new-source.rs")).unwrap();
    let manifest = snapshot.join("pkg/Cargo.toml");
    let original = fs::read(&manifest).unwrap();
    fs::write(&manifest, "different snapshot").unwrap();
    assert!(
        evidence
            .verify_source(&snapshot)
            .unwrap_err()
            .to_string()
            .contains("snapshot changed")
    );
    fs::write(&manifest, original).unwrap();
    fs::write(evidence.root().join("source.tar"), "replaced export").unwrap();
    assert!(
        evidence
            .verify_source(&snapshot)
            .unwrap_err()
            .to_string()
            .contains("source archive changed")
    );
}

#[test]
fn test_provenance_export_preserves_lf_intentional_crlf_and_binary() {
    let fixture = source_fixture();
    let root = fixture.path();
    git(root, &["config", "core.autocrlf", "false"]);
    let files: &[(&str, &[u8])] = &[
        ("pkg/λ with spaces", b"first\nsecond\n"),
        ("pkg/intentional", b"first\r\nsecond\r\n"),
        ("pkg/binary", b"\x00\xff\n\r\n"),
        #[cfg(unix)]
        ("pkg/line\n\"break", b"another\n"),
    ];
    for (path, bytes) in files {
        fs::write(root.join(path), bytes).unwrap();
    }
    git(root, &["add", "pkg"]);
    git(root, &["commit", "-qm", "raw source bytes"]);
    git(root, &["config", "core.autocrlf", "true"]);
    git(root, &["config", "core.eol", "crlf"]);
    fs::write(root.join(".git/info/attributes"), "pkg/Cargo.toml text\n").unwrap();
    let parent = tempfile::tempdir().unwrap();
    let snapshot = new_evidence(root, parent.path()).snapshot().unwrap();
    for (path, bytes) in files {
        assert_eq!(fs::read(snapshot.join(path)).unwrap(), *bytes, "{path}");
    }
}

#[test]
fn test_provenance_export_rejects_attribute_rewrite() {
    let fixture = source_fixture();
    let root = fixture.path();
    fs::write(
        root.join(".git/info/attributes"),
        "pkg/Cargo.toml text eol=crlf\n",
    )
    .unwrap();
    let parent = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(root, parent.path());
    let error = evidence.snapshot().unwrap_err().to_string();
    assert!(
        error.contains("blob mismatch") && error.contains("pkg/Cargo.toml"),
        "{error}"
    );
    assert!(evidence.receipt.source.is_none());
}

#[test]
fn test_provenance_export_rejects_attribute_omission() {
    let fixture = source_fixture();
    let root = fixture.path();
    fs::write(
        root.join(".git/info/attributes"),
        ".gitignore export-ignore\n",
    )
    .unwrap();
    let parent = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(root, parent.path());
    let error = evidence.snapshot().unwrap_err().to_string();
    assert!(
        error.contains("missing") && error.contains(".gitignore"),
        "{error}"
    );
    assert!(evidence.receipt.source.is_none());
}

#[test]
fn test_provenance_export_rejects_unexpected_path() {
    let fixture = source_fixture();
    let root = fixture.path();
    let parent = tempfile::tempdir().unwrap();
    let snapshot = new_evidence(root, parent.path()).snapshot().unwrap();
    fs::write(snapshot.join("extra"), b"").unwrap();
    let (_, tree) = clean_source_identity(root).unwrap();
    let inventory = file_inventory(&snapshot).unwrap();
    let error = verify_export(root, &tree, &snapshot, &inventory).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unexpected file in source export")
    );
}

#[test]
fn test_provenance_gitlinks_are_recorded_and_checked_against_selected_roots() {
    let fixture = source_fixture();
    let root = fixture.path();
    let commit = git_text(root, &["rev-parse", "HEAD"]).unwrap();
    fs::create_dir_all(root.join("fixtures/module")).unwrap();
    let cacheinfo = format!("160000,{commit},fixtures/module");
    git(root, &["update-index", "--add", "--cacheinfo", &cacheinfo]);
    git(root, &["commit", "-qm", "record fixture gitlink"]);
    let parent = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(root, parent.path());
    let snapshot = evidence.snapshot().unwrap();
    let roots = BTreeMap::from([("fixture".into(), snapshot.join("pkg"))]);
    evidence.check_package_roots(&snapshot, &roots).unwrap();
    let source = evidence.receipt.source.as_ref().unwrap();
    assert_eq!(source.gitlinks.len(), 1);
    assert_eq!(source.gitlinks[0].commit, commit);
    assert_eq!(source.gitlinks[0].path, "fixtures/module");
    assert!(source.gitlinks_outside_selected_packages);
    let roots = BTreeMap::from([("fixture".into(), snapshot.join("fixtures"))]);
    assert!(
        evidence
            .check_package_roots(&snapshot, &roots)
            .unwrap_err()
            .to_string()
            .contains("unexported gitlink")
    );
    assert!(
        !evidence
            .receipt
            .source
            .as_ref()
            .unwrap()
            .gitlinks_outside_selected_packages
    );
}

#[test]
fn test_provenance_artifact_directory_is_outside_source_and_exclusive() {
    let fixture = source_fixture();
    assert!(
        Provenance::create(
            fixture.path(),
            Some(&fixture.path().join("artifacts")),
            "1.0.0",
            &[]
        )
        .is_err()
    );
    assert!(!fixture.path().join("artifacts").exists());
    // On Windows this descendant requires a verbatim path while the source
    // fixture normally fits in a plain path. Neither spelling permits writes.
    let long_parent = fs::canonicalize(fixture.path())
        .unwrap()
        .join("a".repeat(128))
        .join("b".repeat(128));
    fs::create_dir_all(&long_parent).unwrap();
    let nested = long_parent.join("evidence");
    let error = Provenance::create(fixture.path(), Some(&nested), "1.0.0", &[])
        .err()
        .expect("long path inside the source should be refused");
    assert!(error.to_string().contains("outside the source workspace"));
    assert!(!nested.try_exists().unwrap());

    let parent = tempfile::tempdir().unwrap();
    fs::create_dir(parent.path().join("evidence")).unwrap();
    fs::write(
        parent.path().join("evidence/sentinel"),
        "existing user bytes",
    )
    .unwrap();
    assert!(
        Provenance::create(
            fixture.path(),
            Some(&parent.path().join("evidence")),
            "1.0.0",
            &[]
        )
        .is_err()
    );
    assert_eq!(
        fs::read_to_string(parent.path().join("evidence/sentinel")).unwrap(),
        "existing user bytes"
    );
}

#[test]
fn test_provenance_evidence_root_has_no_windows_verbatim_prefix() {
    // Regression (#880/#1065): canonicalizing the artifact parent leaked a
    // `\\?\` prefix into the evidence root, and Git for Windows then failed
    // `git archive --output <root>/source.tar` with `//?/...: No such file`.
    let fixture = source_fixture();
    let parent = tempfile::Builder::new()
        .prefix("adze evidence λ with spaces-")
        .tempdir()
        .unwrap();
    let evidence = new_evidence(fixture.path(), parent.path());
    assert!(
        !evidence.root().to_string_lossy().starts_with(r"\\?\"),
        "evidence root must be a plain path for external tools: {}",
        evidence.root().display()
    );
    assert!(evidence.root().ends_with("evidence"));
}

#[cfg(windows)]
#[test]
fn test_plain_canonical_path_keeps_verbatim_when_plain_form_differs() {
    // A trailing-dot directory is creatable through the verbatim path,
    // but plain Win32 parsing normalizes the dot away, so stripping the
    // prefix would point at a different (or missing) directory. The
    // guard must keep the verbatim spelling in that case.
    let fixture = tempfile::tempdir().unwrap();
    let verbatim = format!(r"\\?\{}", fixture.path().display());
    let dotted = PathBuf::from(format!(r"{verbatim}\trailing."));
    fs::create_dir(&dotted).unwrap();
    let canonical = fs::canonicalize(&dotted).unwrap();
    assert!(
        canonical.to_string_lossy().starts_with(r"\\?\"),
        "fixture must start verbatim: {}",
        canonical.display()
    );
    assert_eq!(plain_canonical_path(canonical.clone()), canonical);
    fs::remove_dir(&dotted).unwrap();
}

#[cfg(windows)]
#[test]
fn test_plain_canonical_path_strips_verbatim_for_ordinary_dir() {
    let fixture = tempfile::Builder::new()
        .prefix("adze plain λ-")
        .tempdir()
        .unwrap();
    let canonical = fs::canonicalize(fixture.path()).unwrap();
    let plain = plain_canonical_path(canonical);
    assert!(
        !plain.to_string_lossy().starts_with(r"\\?\"),
        "ordinary dir must lose the verbatim prefix: {}",
        plain.display()
    );
    assert_eq!(
        fs::canonicalize(&plain).unwrap(),
        fs::canonicalize(fixture.path()).unwrap()
    );
}

#[test]
fn test_provenance_original_and_served_archives_survive_success_and_owner_drop() {
    let fixture = archive_fixture();
    let parent = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(fixture.path(), parent.path());
    let original_bytes = fs::read(fixture.path().join("input.crate")).unwrap();
    let prepared = evidence
        .prepare_archive(
            "fixture",
            "1.0.0",
            &fixture.path().join("input.crate"),
            None,
            |path, lock| inject_registry_deps_into_crate(path, &expected(), lock),
        )
        .unwrap();
    let record = &evidence.receipt.archives[0];
    assert_eq!(record.changes.len(), 1);
    assert_eq!(record.changes[0].member, "Cargo.toml");
    assert_eq!(
        fs::read(
            evidence
                .root()
                .join(&record.original.as_ref().unwrap().path)
        )
        .unwrap(),
        original_bytes
    );
    assert_eq!(
        fs::read(prepared.extracted.path().join("fixture-1.0.0/binary.dat")).unwrap(),
        [0, 255, 128, 13, 10, 195, 169, 0, 254]
    );
    assert_ne!(
        record.original.as_ref().unwrap().sha256,
        record.served.as_ref().unwrap().sha256
    );
    evidence.finished().unwrap();
    let root = evidence.root().to_path_buf();
    drop(prepared);
    drop(evidence);
    assert_eq!(
        fs::read(root.join("original/fixture-1.0.0.crate")).unwrap(),
        original_bytes
    );
    assert!(
        root.join("registry/crates/fixture/1.0.0/download")
            .is_file()
    );
    let receipt: Value = serde_json::from_slice(&fs::read(root.join(RECEIPT)).unwrap()).unwrap();
    assert_eq!(receipt["harness_status"], "completed_unqualified");
    assert_eq!(receipt["package_first_qualified"], false);
    assert_eq!(receipt["archive_preparation_complete"], false);
    assert_eq!(
        receipt["archives"][0]["original"]["path"],
        "original/fixture-1.0.0.crate"
    );
}

#[test]
fn test_provenance_unapproved_changes_fail_and_keep_partial_evidence() {
    for mutation in ["source", "add", "remove", "lock"] {
        let fixture = archive_fixture();
        let parent = tempfile::tempdir().unwrap();
        let mut evidence = new_evidence(fixture.path(), parent.path());
        let original_bytes = fs::read(fixture.path().join("input.crate")).unwrap();
        let result = evidence.prepare_archive(
            "fixture",
            "1.0.0",
            &fixture.path().join("input.crate"),
            None,
            |path, _| {
                let root = fixture.path().join("fixture-1.0.0");
                match mutation {
                    "source" => fs::write(root.join("src/lib.rs"), "changed source")?,
                    "add" => fs::write(root.join("extra.txt"), "new member")?,
                    "remove" => fs::remove_file(root.join("binary.dat"))?,
                    "lock" => fs::write(root.join("Cargo.lock"), "unproved lock rewrite")?,
                    _ => unreachable!(),
                }
                pack_fixture(fixture.path(), path, &["fixture-1.0.0"]);
                Ok(())
            },
        );
        let error = match result {
            Ok(_) => panic!("accepted {mutation}"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("transformation"), "{error:#}");
        evidence.failed(&error).unwrap();
        let root = evidence.root().to_path_buf();
        drop(evidence);
        assert_eq!(
            fs::read(root.join("original/fixture-1.0.0.crate")).unwrap(),
            original_bytes
        );
        assert!(
            root.join("registry/crates/fixture/1.0.0/download")
                .is_file()
        );
        let receipt: Value =
            serde_json::from_slice(&fs::read(root.join(RECEIPT)).unwrap()).unwrap();
        assert_eq!(receipt["harness_status"], "failed");
        assert_eq!(receipt["stage"], "archive:fixture:transform");
        assert_eq!(receipt["package_first_qualified"], false);
        assert_eq!(receipt["archive_preparation_complete"], false);
    }
}

#[test]
fn test_provenance_replaced_original_served_manifest_and_index_are_rejected() {
    let fixture = archive_fixture();
    let parent = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(fixture.path(), parent.path());
    let prepared = evidence
        .prepare_archive(
            "fixture",
            "1.0.0",
            &fixture.path().join("input.crate"),
            None,
            |path, lock| inject_registry_deps_into_crate(path, &expected(), lock),
        )
        .unwrap();
    let index = evidence.root().join("registry/index/fixture");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(&index, "verified index bytes\n").unwrap();
    evidence.record_index(prepared.slot, &index).unwrap();
    let record = &evidence.receipt.archives[0];
    let paths = [
        record.original.as_ref().unwrap(),
        record.served.as_ref().unwrap(),
        record.served_manifest.as_ref().unwrap(),
        record.sparse_index.as_ref().unwrap(),
    ]
    .map(|a| evidence.root().join(&a.path));
    for path in paths {
        evidence.verify_archive_artifacts().unwrap();
        let original = fs::read(&path).unwrap();
        fs::write(&path, "replaced retained artifact").unwrap();
        assert!(
            evidence
                .verify_archive_artifacts()
                .unwrap_err()
                .to_string()
                .contains("artifact changed")
        );
        fs::write(path, original).unwrap();
    }
    prepared.verify_extraction().unwrap();
    fs::write(&prepared.manifest_path, "replaced served extraction").unwrap();
    assert!(
        prepared
            .verify_extraction()
            .unwrap_err()
            .to_string()
            .contains("extraction changed")
    );
}

#[test]
fn test_provenance_archive_manifest_is_exact_root_not_first_nested_match() {
    let fixture = tempfile::tempdir().unwrap();
    let package = fixture.path().join("fixture-1.0.0");
    fs::create_dir_all(package.join("nested")).unwrap();
    fs::write(package.join("nested/Cargo.toml"), "nested only").unwrap();
    let archive = fixture.path().join("input.crate");
    pack_fixture(fixture.path(), &archive, &["fixture-1.0.0"]);
    assert!(
        archive_manifest_member(&archive)
            .unwrap_err()
            .to_string()
            .contains("exact root Cargo.toml")
    );
    fs::write(package.join("Cargo.toml"), "root manifest").unwrap();
    pack_fixture(
        fixture.path(),
        &archive,
        &["fixture-1.0.0/nested", "fixture-1.0.0/Cargo.toml"],
    );
    assert_eq!(
        archive_manifest_member(&archive).unwrap(),
        "fixture-1.0.0/Cargo.toml"
    );
    pack_fixture(
        fixture.path(),
        &archive,
        &["fixture-1.0.0", "fixture-1.0.0"],
    );
    assert!(
        archive_manifest_member(&archive)
            .unwrap_err()
            .to_string()
            .contains("repeats member")
    );
}

fn metadata_fixture(manifest_text: &str) -> (TempDir, IsolatedRegistry, PathBuf, String) {
    let fixture = tempfile::Builder::new()
        .prefix("adze metadata λ with spaces-")
        .tempdir()
        .unwrap();
    fs::create_dir(fixture.path().join("src")).unwrap();
    fs::write(fixture.path().join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
    let manifest = fixture.path().join("Cargo.toml");
    fs::write(&manifest, manifest_text).unwrap();
    let registry = IsolatedRegistry::new().unwrap();
    // --no-deps must interpret this manifest without resolving/fetching this index.
    let index_url = "sparse+http://127.0.0.1:1/index/".to_string();
    write_registry_config(
        &registry.cargo_home,
        &index_url,
        &registry.index_dir,
        "http://127.0.0.1:1/crates/",
    )
    .unwrap();
    (fixture, registry, manifest, index_url)
}

#[test]
fn test_provenance_served_metadata_retains_alias_target_flags_and_features2_version() {
    let (fixture, registry, manifest, index_url) = metadata_fixture(
        "[package]\nname='fixture'\nversion='1.0.0'\nedition='2021'\n[workspace]\n[dependencies]\nalias={package='adze',version='=0.10.0',registry='adze-local',optional=true,default-features=false}\n[target.'cfg(unix)'.build-dependencies]\nbuilder={package='adze',version='=0.10.0',registry='adze-local',default-features=false}\n[features]\nselected=['dep:alias']\n",
    );
    let output = served_metadata_output(
        &manifest,
        registry.cargo_home.path(),
        registry.target_dir.path(),
    )
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let package = validate_served_metadata(
        &output.stdout,
        &manifest,
        "fixture",
        "1.0.0",
        &expected(),
        &index_url,
    )
    .unwrap();
    assert_eq!(package.dependencies.len(), 2);
    assert!(package.dependencies.iter().all(|d| !d.default_features));
    write_sparse_index_entry(
        &registry.index_dir,
        &package,
        &expected(),
        "archive-sha-fixture",
    )
    .unwrap();
    let index: Value = serde_json::from_slice(
        &fs::read(sparse_index_file(&registry.index_dir, "fixture")).unwrap(),
    )
    .unwrap();
    assert_eq!(index["v"], 2);
    assert_eq!(index["features2"]["selected"], json!(["dep:alias"]));
    let deps = index["deps"].as_array().unwrap();
    let alias = deps.iter().find(|d| d["name"] == "alias").unwrap();
    let builder = deps.iter().find(|d| d["name"] == "builder").unwrap();
    for dep in [alias, builder] {
        assert_eq!(dep["package"], "adze");
        assert_eq!(dep["registry"], Value::Null);
        assert_eq!(dep["req"], "=0.10.0");
        assert_eq!(dep["default_features"], false);
    }
    assert_eq!(alias["optional"], true);
    assert_eq!(alias["kind"], "normal");
    assert_eq!(alias["target"], Value::Null);
    assert_eq!(builder["optional"], false);
    assert_eq!(builder["kind"], "build");
    assert_eq!(builder["target"], "cfg(unix)");
    let mut wrong: Value = serde_json::from_slice(&output.stdout).unwrap();
    wrong["workspace_members"] = json!([]);
    assert!(
        validate_served_metadata(
            &serde_json::to_vec(&wrong).unwrap(),
            &manifest,
            "fixture",
            "1.0.0",
            &expected(),
            &index_url
        )
        .is_err()
    );
    assert!(
        validate_served_metadata(
            &output.stdout,
            &manifest,
            "fixture",
            "1.0.1",
            &expected(),
            &index_url
        )
        .is_err()
    );
    let other = fixture.path().join("other.toml");
    fs::write(&other, "different manifest").unwrap();
    assert!(
        validate_served_metadata(
            &output.stdout,
            &other,
            "fixture",
            "1.0.0",
            &expected(),
            &index_url
        )
        .is_err()
    );
}

#[test]
fn test_provenance_native_cargo_package_removed_dev_edge_is_absent_from_served_index() {
    let (fixture, registry, manifest, index_url) = metadata_fixture(
        "[package]\nname='fixture'\nversion='1.0.0'\nedition='2021'\n[workspace]\n[dev-dependencies]\nlocal-dev={path='dev'}\n[features]\nts-compat=['local-dev/ts-compat']\n",
    );
    fs::create_dir_all(fixture.path().join("dev/src")).unwrap();
    fs::write(fixture.path().join("dev/src/lib.rs"), "").unwrap();
    fs::write(
        fixture.path().join("dev/Cargo.toml"),
        "[package]\nname='local-dev'\nversion='1.0.0'\nedition='2021'\n[features]\nts-compat=[]\n",
    )
    .unwrap();
    let before = served_metadata_output(
        &manifest,
        registry.cargo_home.path(),
        registry.target_dir.path(),
    )
    .unwrap();
    assert!(
        before.status.success(),
        "{}",
        String::from_utf8_lossy(&before.stderr)
    );
    let source: CargoMetadata = serde_json::from_slice(&before.stdout).unwrap();
    let source_package = source
        .packages
        .iter()
        .find(|p| p.name == "fixture")
        .unwrap();
    assert_eq!(source_package.dependencies.len(), 1);
    assert_eq!(
        source_package.features["ts-compat"],
        vec!["local-dev/ts-compat".to_string()]
    );
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let packaged = Command::new(cargo)
        .args([
            "package",
            "-p",
            "fixture",
            "--offline",
            "--allow-dirty",
            "--no-verify",
            "--manifest-path",
        ])
        .arg(&manifest)
        .current_dir(fixture.path())
        .envs(super::super::cargo_directories(
            registry.cargo_home.path(),
            registry.target_dir.path(),
        ))
        .output()
        .unwrap();
    assert!(
        packaged.status.success(),
        "{}",
        String::from_utf8_lossy(&packaged.stderr)
    );
    let parent = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(fixture.path(), parent.path());
    let archive = registry
        .target_dir
        .path()
        .join("package/fixture-1.0.0.crate");
    let prepared = evidence
        .prepare_archive("fixture", "1.0.0", &archive, None, |path, lock| {
            inject_registry_deps_into_crate(path, &BTreeMap::new(), lock)
        })
        .unwrap();
    let output = served_metadata_output(
        &prepared.manifest_path,
        registry.cargo_home.path(),
        registry.target_dir.path(),
    )
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let served = validate_served_metadata(
        &output.stdout,
        &prepared.manifest_path,
        "fixture",
        "1.0.0",
        &BTreeMap::new(),
        &index_url,
    )
    .unwrap();
    assert!(served.dependencies.is_empty());
    assert_eq!(served.features["ts-compat"], Vec::<String>::new());
    write_sparse_index_entry(
        &registry.index_dir,
        &served,
        &BTreeMap::new(),
        &prepared.checksum,
    )
    .unwrap();
    let index: Value = serde_json::from_slice(
        &fs::read(sparse_index_file(&registry.index_dir, "fixture")).unwrap(),
    )
    .unwrap();
    assert_eq!(index["deps"], json!([]));
    assert_eq!(index["features"]["ts-compat"], json!([]));
    assert_eq!(index["cksum"], prepared.checksum);
}

#[test]
fn test_provenance_native_metadata_foreign_git_and_path_origins_fail_closed() {
    for dependency in [
        "foreign={version='1',registry='foreign'}",
        "foreign={git='https://example.invalid/foreign',version='1'}",
        "foreign={path='foreign',version='1'}",
    ] {
        let text = format!(
            "[package]\nname='fixture'\nversion='1.0.0'\nedition='2021'\n[workspace]\n[dependencies]\n{dependency}\n"
        );
        let (fixture, registry, manifest, index_url) = metadata_fixture(&text);
        let config = registry.cargo_home.path().join("config.toml");
        let mut file = fs::OpenOptions::new().append(true).open(config).unwrap();
        writeln!(
            file,
            "\n[registries.foreign]\nindex='sparse+https://example.invalid/index/'"
        )
        .unwrap();
        fs::create_dir_all(fixture.path().join("foreign/src")).unwrap();
        fs::write(fixture.path().join("foreign/src/lib.rs"), "").unwrap();
        fs::write(
            fixture.path().join("foreign/Cargo.toml"),
            "[package]\nname='foreign'\nversion='1.0.0'\nedition='2021'\n",
        )
        .unwrap();
        // Exclude the path fixture so even that case has one independently parsed root.
        let text = fs::read_to_string(&manifest)
            .unwrap()
            .replace("[workspace]\n", "[workspace]\nexclude=['foreign']\n");
        fs::write(&manifest, text).unwrap();
        let output = served_metadata_output(
            &manifest,
            registry.cargo_home.path(),
            registry.target_dir.path(),
        )
        .unwrap();
        assert!(
            output.status.success(),
            "{dependency}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let error = validate_served_metadata(
            &output.stdout,
            &manifest,
            "fixture",
            "1.0.0",
            &BTreeMap::new(),
            &index_url,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("origin") || error.to_string().contains("path dependency"),
            "{dependency}: {error:#}"
        );
    }
}

#[test]
fn test_provenance_late_harness_failure_remains_failed_after_registry_drop() {
    let source = source_fixture();
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("evidence");
    let mut registry =
        IsolatedRegistry::new_for_release(source.path(), Some(&root), "1.0.0", &["fixture".into()])
            .unwrap();
    registry
        .evidence_stage("cargo_install_unqualified")
        .unwrap();
    let error = registry
        .finish_evidence(Err(anyhow::anyhow!(
            "original installer failure: status 23"
        )))
        .unwrap_err();
    assert_eq!(error.to_string(), "original installer failure: status 23");
    drop(registry);
    let receipt: Value = serde_json::from_slice(&fs::read(root.join(RECEIPT)).unwrap()).unwrap();
    assert_eq!(receipt["harness_status"], "failed");
    assert_eq!(receipt["stage"], "cargo_install_unqualified");
    assert_eq!(receipt["error"], "original installer failure: status 23");
    assert_eq!(receipt["package_first_qualified"], false);
}

#[path = "local_registry_lock_fixture.rs"]
mod lock_fixture;

fn prepare_install_fixture(
    evidence: &mut Provenance,
) -> (PreparedArchive, super::super::PublishedCrate) {
    let snapshot = evidence.snapshot().unwrap();
    evidence.verify_source(&snapshot).unwrap();
    let fixture = archive_fixture();
    let root = fixture.path().join("fixture-1.0.0");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='1.0.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        root.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"fixture\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        "fn main() { println!(\"42\"); }\n",
    )
    .unwrap();
    pack_fixture(
        fixture.path(),
        &fixture.path().join("input.crate"),
        &["fixture-1.0.0"],
    );

    let prepared = evidence
        .prepare_archive(
            "fixture",
            "1.0.0",
            &fixture.path().join("input.crate"),
            None,
            |_, _| Ok(()),
        )
        .unwrap();
    let index = sparse_index_file(&evidence.root.join("registry/index"), "fixture");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    let valid = json!({"name":"fixture", "vers":"1.0.0", "cksum":prepared.checksum, "deps":[], "features":{}, "yanked":false});
    fs::write(&index, valid.to_string()).unwrap();
    evidence.record_index(prepared.slot, &index).unwrap();
    evidence.archives_prepared().unwrap();
    let package = super::super::PublishedCrate {
        name: "fixture".into(),
        version: "1.0.0".into(),
        checksum: prepared.checksum.clone(),
    };
    (prepared, package)
}

#[test]
fn install_archive_inputs_require_complete_consistent_digest_identities() {
    let source = source_fixture();
    let artifacts = tempfile::tempdir().unwrap();
    let mut evidence = new_evidence(source.path(), artifacts.path());
    let (prepared, package) = prepare_install_fixture(&mut evidence);
    let published = [package];
    let index = sparse_index_file(&evidence.root.join("registry/index"), "fixture");
    let valid: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    let check = |p: &Provenance| {
        let site = tempfile::tempdir().unwrap();
        p.stage_install_archives(&published, site.path())
    };
    let site = tempfile::tempdir().unwrap();
    evidence
        .stage_install_archives(&published, site.path())
        .unwrap();
    let download = site.path().join("crates/fixture/1.0.0/download");
    let expected = fs::read(&prepared.download).unwrap();
    assert_eq!(fs::read(&download).unwrap(), expected);
    fs::write(&prepared.download, "changed retained bytes").unwrap();
    assert!(
        check(&evidence)
            .unwrap_err()
            .to_string()
            .contains("install artifact changed")
    );
    assert_eq!(fs::read(&download).unwrap(), expected);
    fs::write(&prepared.download, expected).unwrap();

    let original = evidence.receipt.archives[0].original.take();
    assert!(
        check(&evidence)
            .unwrap_err()
            .to_string()
            .contains("missing install artifact original/")
    );
    evidence.receipt.archives[0].original = original;
    let served = evidence.receipt.archives[0].served.take();
    assert!(
        check(&evidence)
            .unwrap_err()
            .to_string()
            .contains("missing install artifact registry/crates/")
    );
    evidence.receipt.archives[0].served = served;
    let index_record = evidence.receipt.archives[0].sparse_index.take();
    assert!(
        check(&evidence)
            .unwrap_err()
            .to_string()
            .contains("missing install artifact registry/index/")
    );
    evidence.receipt.archives[0].sparse_index = index_record;
    let guard = tempfile::tempdir().unwrap();
    assert!(
        evidence
            .stage_install_archives(&[], guard.path())
            .unwrap_err()
            .to_string()
            .contains("incomplete install archive inventory")
    );

    for (field, value) in [("name", "other"), ("vers", "2.0.0"), ("cksum", "wrong")] {
        let mut row = valid.clone();
        row[field] = json!(value);
        fs::write(&index, row.to_string()).unwrap();
        // The file digest is accurate; its assertion about the archive is false.
        evidence.record_index(prepared.slot, &index).unwrap();
        assert!(
            check(&evidence)
                .unwrap_err()
                .to_string()
                .contains("disagrees with served archive")
        );
    }
    fs::write(&index, r#"{"name":"fixture","vers":"1.0.0"}"#).unwrap();
    evidence.record_index(prepared.slot, &index).unwrap();
    assert!(
        check(&evidence)
            .unwrap_err()
            .to_string()
            .contains("invalid sparse-index identity")
    );
    assert!(evidence.receipt.verified_install_index.is_none());
    assert!(!evidence.receipt.package_first_qualified);
}

#[test]
fn staged_install_handoff_uses_fresh_home_and_verified_index() {
    let source = source_fixture();
    let artifacts = tempfile::tempdir().unwrap();
    let root = artifacts.path().join("evidence");
    let mut registry =
        IsolatedRegistry::new_for_release(source.path(), Some(&root), "1.0.0", &["fixture".into()])
            .unwrap();
    let (archive, package) = prepare_install_fixture(registry.provenance.as_mut().unwrap());
    registry.published.push(package);
    let url = registry.activate_http_registry().unwrap();
    let expected_url = format!(
        "sparse+http://127.0.0.1:{}/verified/index/",
        registry.http_server.as_ref().unwrap().1
    );
    assert_eq!(url, expected_url);
    let old_home = registry.cargo_home.path().to_owned();
    fs::write(old_home.join("warm-cache-marker"), b"old home").unwrap();
    let launched = artifacts.path().join("launched.json");
    let probe = || {
        let mut command = super::super::tests::fake_server_command(
            r#"import json, os, pathlib, sys
marker = pathlib.Path(sys.argv[1])
marker.write_text(json.dumps([os.getcwd(), os.environ['CARGO_HOME'], sys.argv[2:]]))
assert not (pathlib.Path(os.environ['CARGO_HOME']) / 'registry').exists()
binary = pathlib.Path(sys.argv[-1]) / 'bin' / ('fixture.exe' if os.name == 'nt' else 'fixture')
binary.parent.mkdir()
binary.write_bytes(b'fixture')
"#,
        );
        command.arg(&launched);
        command
    };

    let original = fs::read(&archive.download).unwrap();
    fs::write(&archive.download, b"changed before staging").unwrap();
    let err = registry
        .stage_and_install_cli("fixture", "fixture", "1.0.0", probe())
        .err()
        .unwrap();
    assert!(
        err.to_string().contains("install artifact changed"),
        "{err:#}"
    );
    assert!(!launched.exists());
    assert!(!root.join("install").exists());

    fs::write(&archive.download, original).unwrap();
    // The probe observes the real request but only writes arbitrary bytes to
    // bin/. An exit-zero process without a compiler artifact is not an install.
    let err = registry
        .stage_and_install_cli("fixture", "fixture", "1.0.0", probe())
        .err()
        .expect("accepted installed bytes without any Cargo build evidence");
    assert!(format!("{err:#}").contains("compiler artifact"), "{err:#}");
    let (cwd, home, args): (PathBuf, PathBuf, Vec<String>) =
        serde_json::from_slice(&fs::read(launched).unwrap()).unwrap();
    let owned = registry.cargo_home.path().canonicalize().unwrap();
    assert_eq!(cwd.canonicalize().unwrap(), owned);
    assert_eq!(home.canonicalize().unwrap(), owned);
    assert_eq!(
        owned.parent().unwrap(),
        registry._root.path().canonicalize().unwrap()
    );
    assert_ne!(home, old_home);
    assert!(!home.join("warm-cache-marker").exists());
    assert_eq!(
        args[..6],
        [
            "--config",
            &format!("registries.adze-local.index=\"{expected_url}\""),
            "install",
            "--locked",
            "--registry",
            "adze-local"
        ]
    );
    let receipt: Value = serde_json::from_slice(&fs::read(root.join(RECEIPT)).unwrap()).unwrap();
    assert_eq!(receipt["verified_install_index"], expected_url);
    assert_eq!(receipt["package_first_qualified"], false);
}

#[test]
fn staged_install_matches_cargo_output_and_rechecks_the_retained_image() {
    let source = source_fixture();
    let artifacts = tempfile::tempdir().unwrap();
    let root = artifacts.path().join("evidence");
    let mut registry =
        IsolatedRegistry::new_for_release(source.path(), Some(&root), "1.0.0", &["fixture".into()])
            .unwrap();
    let (_, package) = prepare_install_fixture(registry.provenance.as_mut().unwrap());
    registry.published.push(package);
    registry.activate_http_registry().unwrap();
    let install = registry.install_cli("fixture", "fixture", "1.0.0").unwrap();
    let resolve = root.join("install-lock");
    let metadata = resolve.join("commands/00000001");
    let json_file = |path: PathBuf| -> Value {
        serde_json::from_slice(
            &fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        )
        .unwrap()
    };
    let intent = json_file(metadata.join("intent.json"));
    let completion = json_file(metadata.join("completion.json"));
    let verified = json_file(resolve.join("verified.json"));
    assert_eq!(intent["request"]["name"], "install-locked-metadata");
    assert_eq!(intent["source"]["selected_version"], "1.0.0");
    assert_eq!(intent["source"], verified["source"]);
    assert_eq!(intent["request"]["arguments"].as_array().unwrap().len(), 6);
    let env = intent["request"]["environment"].as_array().unwrap();
    assert_eq!(env.len(), 3);
    assert_eq!(env[1]["name"]["display"], "CARGO_TARGET_DIR");
    assert_eq!(env[2]["name"]["display"], "CARGO_BUILD_BUILD_DIR");
    assert_eq!(env[1]["value"], env[2]["value"]);
    super::super::tests::assert_cargo_intent(
        &json_file(root.join("install/commands/00000001/intent.json")),
        registry.cargo_home.path(),
        registry.target_dir.path(),
    );
    assert_eq!(
        verified["intent_sha256"],
        sha256_hex_file(&metadata.join("intent.json")).unwrap()
    );
    assert_eq!(verified["intent_sha256"], completion["intent_sha256"]);
    assert!(completion["natural_status"].is_object());
    assert!(completion["observed_failure"].is_null());
    assert_eq!(
        verified["locked_metadata_sha256"],
        completion["stdout"]["sha256"]
    );
    assert_eq!(
        fs::read(metadata.join("stdout.bin")).unwrap(),
        fs::read(resolve.join("metadata.json")).unwrap()
    );
    assert!(metadata.join("stderr.bin").is_file());
    let bytes = fs::read(metadata.join("completion.json")).unwrap();
    fs::write(metadata.join("completion.json"), b"changed").unwrap();
    assert!(
        registry
            .provenance
            .as_ref()
            .unwrap()
            .verify_archive_artifacts()
            .is_err()
    );
    fs::write(metadata.join("completion.json"), bytes).unwrap();
    let retained = root.join("install/compiler-image.bin");
    assert_eq!(
        fs::read(&retained).unwrap(),
        fs::read(install.binary_path()).unwrap()
    );
    let verified: Value =
        serde_json::from_slice(&fs::read(root.join("install/verified-build.json")).unwrap())
            .unwrap();
    assert_eq!(verified["binary_artifact"]["target"]["name"], "fixture");
    assert_eq!(verified["tracking"]["profile"], "release");
    assert_eq!(
        verified["installed"]["sha256"],
        verified["retained"]["sha256"]
    );
    assert_eq!(
        verified["verified_package_archives"]["fixture"],
        registry.published[0].checksum
    );
    // Exercise the same locked postflight on a real standalone root. In this
    // fixture the entire selected release consists of the installed CLI.
    let project = artifacts.path().join("standalone");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/lib.rs"),
        "#[test] fn consumes_standalone_root() {}\n",
    )
    .unwrap();
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='calc'\nversion='0.1.0'\nedition='2021'\n[workspace]\n",
    )
    .unwrap();
    let source = registry
        .provenance
        .as_ref()
        .unwrap()
        .command_source()
        .unwrap();
    let (mut inputs, generated) =
        crate::local_registry::starter_inputs::StarterInputs::create(&root, source, &project)
            .unwrap();
    inputs.expect_effective(generated.as_bytes()).unwrap();
    inputs.observe(None, "not_started").unwrap();
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let test = Command::new(&cargo)
        .arg("test")
        .current_dir(&project)
        .envs(super::super::cargo_directories(
            registry.cargo_home.path(),
            registry.target_dir.path(),
        ))
        .output()
        .unwrap();
    assert!(test.status.success(), "{test:?}");
    assert!(String::from_utf8_lossy(&test.stdout).contains("consumes_standalone_root ... ok"));
    inputs
        .observe(Some((1, "starter-cargo-test")), "status_success")
        .unwrap();
    registry.verify_starter_resolution(&inputs, cargo).unwrap();
    super::super::tests::assert_cargo_intent(
        &json_file(root.join("starter-resolution/commands/00000001/intent.json")),
        registry.cargo_home.path(),
        registry.target_dir.path(),
    );
    let resolution_path = root.join("starter-resolution/verified.json");
    let report = fs::read(&resolution_path).unwrap();
    let resolved: Value = serde_json::from_slice(&report).unwrap();
    assert_eq!(resolved["installed_cli"], "fixture");
    assert_eq!(resolved["resolved_packages"], 1);
    assert_eq!(
        resolved["lock_sha256"],
        sha256_hex_file(&project.join("Cargo.lock")).unwrap()
    );
    fs::write(&resolution_path, b"changed").unwrap();
    assert!(
        registry
            .provenance
            .as_ref()
            .unwrap()
            .verify_archive_artifacts()
            .is_err()
    );
    fs::write(&resolution_path, report).unwrap();

    let proof = registry.provenance.as_ref().unwrap();
    proof.verify_archive_artifacts().unwrap();

    // Cargo's successful exit and unchanged compiler output cannot excuse
    // modified cached package bytes or an altered extraction.
    let manifest = Path::new(
        verified["binary_artifact"]["manifest_path"]
            .as_str()
            .unwrap(),
    );
    let archive = &proof.receipt.archives[0];
    let home = registry.cargo_home.path();
    let verify = || {
        install_build::verify_package(
            manifest,
            home,
            "fixture-1.0.0",
            &registry.published[0].checksum,
            &root.join(&archive.served_members.as_ref().unwrap().path),
        )
    };
    let source = manifest.parent().unwrap();
    let bucket = source.parent().unwrap().file_name().unwrap();
    let cache = home
        .join("registry/cache")
        .join(bucket)
        .join("fixture-1.0.0.crate");
    for path in [cache, source.join("src/main.rs"), source.join("Cargo.lock")] {
        let original = fs::read(&path).unwrap();
        let mut changed = original.clone();
        changed[0] ^= 1;
        fs::write(&path, &changed).unwrap();
        assert!(verify().is_err(), "accepted changed {}", path.display());
        fs::write(&path, original).unwrap();
        verify().unwrap();
    }
    fs::write(&retained, b"wrong image").unwrap();
    assert!(proof.verify_archive_artifacts().is_err());
}
