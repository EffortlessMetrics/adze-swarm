//! Evidence fixtures for the package-first predicate derivation (#1065).
//!
//! Every fixture here is synthetic: it proves that the derivation accepts a
//! self-consistent chain and refuses each specific defect. It is not a package
//! build, install or journey receipt.

use super::*;
use crate::local_release_command::{
    CapturePolicy, CommandJournal, CommandObservation, JournalLimits, JournalSlice,
    RecordedObservation, ReleaseCommand, SourceBinding, write_multi_journal_whole_run_receipt,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const VERSION: &str = "0.10.0";
const INDEX: &str = "sparse+http://127.0.0.1:5000/verified/index/";
const COMMIT: &str = "1b3af6191a4ef65b79e2ea33e74dace586ddc10c";
const TREE: &str = "5f9e65e78e45a49f42f7806cf12cb0d34041f454";
const GRAPH: [&str; 3] = ["demo-dep", "demo-runtime", "demo-cli"];
const BIN: &str = "demo";

fn graph() -> Vec<String> {
    GRAPH.map(str::to_owned).to_vec()
}

fn source() -> Value {
    json!({
        "source_commit": COMMIT,
        "source_tree": TREE,
        "selected_version": VERSION,
    })
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, bytes).expect("write fixture file");
}

fn write_json(path: &Path, value: &Value) {
    write(
        path,
        serde_json::to_vec_pretty(value).expect("serialize fixture"),
    );
}

fn read_value(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).expect("fixture bytes")).expect("fixture JSON")
}

/// Pack one `.crate` through Python's tarfile, as the production fixture does.
fn pack(parent: &Path, archive: &Path, members: &[&str]) {
    const PACK: &str = "import sys,tarfile\nwith tarfile.open(sys.argv[1],'w:gz') as t:\n for m in sys.argv[3:]: t.add(sys.argv[2]+'/'+m, arcname=m)\n";
    for interpreter in ["python3", "python"] {
        let status = Command::new(interpreter)
            .args(["-c", PACK])
            .arg(archive)
            .arg(parent)
            .args(members)
            .env("PYTHONUTF8", "1")
            .status();
        match status {
            Ok(status) if status.success() => return,
            Ok(status) => panic!("packing {archive:?} through {interpreter} failed: {status}"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => panic!("packing fixture archive: {error}"),
        }
    }
    panic!("fixture archives require python3 or python");
}

fn file_sha256(path: &Path) -> String {
    sha256(
        &fs::read(path)
            .unwrap_or_else(|error| panic!("reading fixture bytes {}: {error}", path.display())),
    )
}

fn artifact(root: &Path, relative: &str) -> Value {
    let bytes = fs::read(root.join(relative)).expect("retained fixture artifact");
    json!({
        "path": relative,
        "bytes": bytes.len(),
        "sha256": sha256(&bytes),
    })
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("copy destination");
    for entry in fs::read_dir(from).expect("copy source") {
        let entry = entry.expect("copy entry");
        let destination = to.join(entry.file_name());
        if entry.file_type().expect("copy entry type").is_dir() {
            copy_tree(&entry.path(), &destination);
        } else {
            fs::copy(entry.path(), &destination).expect("copy fixture file");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Journey {
    Complete,
    OtherInstallRoot,
    CallerInitDirectory,
    OtherCargo,
    OtherProject,
    OtherPostflight,
    OtherInput,
    InvalidValue,
    NonUtf8Diagnostic,
    MissingQuiet,
    MissingEofDiagnostic,
    ExtraFailure,
    MissingCompilerDependency,
    UnlockedCompilerPackage,
    MissingCompilerSource,
    ExtraCompilerMessage,
    MalformedCompilerMessage,
    OtherCompilerImage,
    OtherCompilerCount,
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    provenance: Value,
}

impl Fixture {
    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn artifact(&self, relative: &str) -> Value {
        let bytes = fs::read(self.path(relative)).expect("retained fixture artifact");
        json!({
            "path": relative,
            "bytes": bytes.len(),
            "sha256": sha256(&bytes),
        })
    }

    fn derive(&self) -> Qualification {
        let graph = graph();
        if self.provenance.get("qualification").is_some() {
            derive(&self.root, Some(&graph), VERSION)
        } else {
            derive_initial(&self.root, Some(&graph), VERSION)
        }
    }

    fn starter_predicate(&self) -> Result<Vec<String>> {
        installed_cli_and_starter_execution(&Scope {
            root: &self.root,
            provenance: Some(&self.provenance),
            source: Some(&SourceId::parse(&self.provenance)?),
            graph: Some(&graph()),
            version: VERSION,
        })
    }

    /// Write the record the harness checkpoints, mirroring `Provenance`.
    fn checkpoint(&mut self) {
        write_json(&self.path(PROVENANCE_RECEIPT), &self.provenance);
    }

    fn set(&mut self, pointer: &str, value: Value) {
        *self
            .provenance
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("fixture has no {pointer}")) = value;
        self.checkpoint();
    }

    /// Emulate `Provenance::qualify`: derive, retain the vector, record it.
    fn qualify(&mut self) {
        let qualification = self.derive();
        assert!(
            qualification.package_first_qualified,
            "fixture must qualify first: {qualification:#?}"
        );
        let recorded = serde_json::to_value(&qualification).expect("qualification serializes");
        write_json(&self.path(QUALIFICATION_FILE), &recorded);
        self.provenance["qualification"] = recorded;
        self.provenance["package_first_qualified"] = json!(true);
        self.checkpoint();
    }

    fn refresh_artifacts(&mut self, pointer: &str) {
        let paths = pointer_value(&self.provenance, pointer)
            .ok()
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("fixture has no {pointer}"))
            .iter()
            .map(|artifact| artifact["path"].as_str().expect("artifact path").to_owned())
            .collect::<Vec<_>>();
        let artifacts = paths
            .iter()
            .map(|path| self.artifact(path))
            .collect::<Vec<_>>();
        self.set(pointer, Value::Array(artifacts));
    }

    /// Change only whitespace, preserving valid JSON and every journal and
    /// artifact digest. The metadata report should no longer bind the output.
    fn change_metadata_stdout(&mut self, journal: &str, artifacts: &str) {
        let slot = self.path(&format!("{journal}/commands/00000001"));
        let channel = slot.join("stdout.bin");
        let mut bytes = fs::read(&channel).expect("metadata stdout");
        bytes.push(b'\n');
        write(&channel, &bytes);
        let path = slot.join("completion.json");
        let mut completion = read_value(&path);
        completion["stdout"]["observed_bytes"] = json!(bytes.len());
        completion["stdout"]["retained_bytes"] = json!(bytes.len());
        completion["stdout"]["sha256"] = json!(sha256(&bytes));
        write_json(&path, &completion);
        self.refresh_artifacts(artifacts);
    }

    /// Rewrite one journaled intent and repair every cross-reference that names
    /// its bytes, so the mutation reaches the check under test.
    fn rewrite_intent(&mut self, journal: &str, mutate: impl FnOnce(&mut Value)) {
        let relative = format!("{journal}/commands/00000001/intent.json");
        let path = self.path(&relative);
        let mut intent = read_value(&path);
        mutate(&mut intent);
        write_json(&path, &intent);
        let digest = file_sha256(&path);
        let completion = self.path(&format!("{journal}/commands/00000001/completion.json"));
        let mut record = read_value(&completion);
        record["intent_sha256"] = json!(digest);
        write_json(&completion, &record);
        let binding = match journal {
            "install" => Some("install/verified-build.json"),
            "install-lock" => Some("install-lock/verified.json"),
            "starter-resolution" => Some("starter-resolution/verified.json"),
            _ => None,
        };
        if let Some(binding) = binding {
            let path = self.path(binding);
            let mut report = read_value(&path);
            report["intent_sha256"] = json!(digest);
            write_json(&path, &report);
        }
        for pointer in [
            "/install_lock_artifacts",
            "/install_build_artifacts",
            "/starter_resolution_artifacts",
        ] {
            self.refresh_artifacts(pointer);
        }
    }

    fn journey(journey: Journey) -> Self {
        let dir = tempfile::tempdir().unwrap();
        build(dir.path(), journey);
        let root = dir.path().join("evidence");
        Self {
            _dir: dir,
            provenance: read_value(&root.join(PROVENANCE_RECEIPT)),
            root,
        }
    }

    fn new() -> Self {
        use std::sync::OnceLock;
        // Packing archives through Python dominates a fixture build, so
        // build once and copy the tree for each control.
        static TEMPLATE: OnceLock<TempDir> = OnceLock::new();
        let template = TEMPLATE.get_or_init(|| {
            let dir = tempfile::Builder::new()
                .prefix("adze-predicate-template-")
                .tempdir()
                .expect("template directory");
            build(dir.path(), Journey::Complete);
            dir
        });
        let dir = tempfile::Builder::new()
            .prefix("adze-predicate-fixture-")
            .tempdir()
            .expect("fixture directory");
        copy_tree(template.path(), dir.path());
        let root = dir.path().join("evidence");
        let provenance = read_value(&root.join(PROVENANCE_RECEIPT));
        Self {
            _dir: dir,
            root,
            provenance,
        }
    }
}

/// The CLI uses only demo-dep. The generated project also needs demo-runtime,
/// so no single lock or compiler report covers the entire release graph.
fn build(dir: &Path, journey: Journey) {
    let root = dir.join("evidence");
    fs::create_dir_all(&root).expect("evidence root");
    let stage = dir.join("stage");

    let dep = stage.join("demo-dep-0.10.0");
    write(
        &dep.join("Cargo.toml"),
        "[package]\nname = \"demo-dep\"\nversion = \"0.10.0\"\nedition = \"2024\"\n",
    );
    write(&dep.join("src/lib.rs"), "pub fn value() -> u8 { 42 }\n");
    let dep_original_members = file_inventory(&dep).expect("dep inventory");
    let original_dep = root.join("original/demo-dep-0.10.0.crate");
    fs::create_dir_all(original_dep.parent().expect("original dir")).expect("original dir");
    pack(&stage, &original_dep, &["demo-dep-0.10.0"]);

    let served_stage = dir.join("stage-served");
    let served_dep = served_stage.join("demo-dep-0.10.0");
    write(
        &served_dep.join("Cargo.toml"),
        "[package]\nname = \"demo-dep\"\nversion = \"0.10.0\"\nedition = \"2024\"\n# exact-version local-registry manifest rewrite\n",
    );
    write(
        &served_dep.join("src/lib.rs"),
        "pub fn value() -> u8 { 42 }\n",
    );
    let dep_served_members = file_inventory(&served_dep).expect("served dep inventory");
    let dep_download = root.join("registry/crates/demo-dep/0.10.0/download");
    fs::create_dir_all(dep_download.parent().expect("download dir")).expect("download dir");
    pack(&served_stage, &dep_download, &["demo-dep-0.10.0"]);
    let dep_checksum = file_sha256(&dep_download);

    let runtime = stage.join("demo-runtime-0.10.0");
    let runtime_manifest =
        "[package]\nname = \"demo-runtime\"\nversion = \"0.10.0\"\nedition = \"2024\"\n";
    write(&runtime.join("Cargo.toml"), runtime_manifest);
    write(&runtime.join("src/lib.rs"), "pub fn runtime() {}\n");
    let runtime_members = file_inventory(&runtime).expect("runtime inventory");
    let runtime_crate = root.join("original/demo-runtime-0.10.0.crate");
    pack(&stage, &runtime_crate, &["demo-runtime-0.10.0"]);
    let runtime_download = root.join("registry/crates/demo-runtime/0.10.0/download");
    write(&runtime_download, fs::read(&runtime_crate).unwrap());
    let runtime_checksum = file_sha256(&runtime_download);
    for suffix in ["original", "served"] {
        write(
            &root.join(format!("metadata/demo-runtime-0.10.0/Cargo.toml.{suffix}")),
            runtime_manifest,
        );
    }

    let cli = stage.join("demo-cli-0.10.0");
    let original_lock = "version = 4\n\n[[package]]\nname = \"demo-cli\"\nversion = \"0.10.0\"\n\n[[package]]\nname = \"demo-dep\"\nversion = \"0.10.0\"\n\n[[patch.unused]]\nname = \"demo-runtime\"\nversion = \"0.10.0\"\n";
    write(
        &cli.join("Cargo.toml"),
        "[package]\nname = \"demo-cli\"\nversion = \"0.10.0\"\nedition = \"2024\"\n\n[dependencies]\ndemo-dep = \"0.10.0\"\n",
    );
    write(&cli.join("Cargo.lock"), original_lock);
    write(&cli.join("src/main.rs"), "fn main() {}\n");
    let cli_original_members = file_inventory(&cli).expect("cli inventory");
    pack(
        &stage,
        &root.join("original/demo-cli-0.10.0.crate"),
        &["demo-cli-0.10.0"],
    );

    let served_lock = format!(
        "version = 4\n\n[[package]]\nname = \"demo-cli\"\nversion = \"0.10.0\"\n\n[[package]]\nname = \"demo-dep\"\nversion = \"0.10.0\"\nsource = \"{INDEX}\"\nchecksum = \"{dep_checksum}\"\n\n[[patch.unused]]\nname = \"demo-runtime\"\nversion = \"0.10.0\"\n"
    );
    let served_cli = served_stage.join("demo-cli-0.10.0");
    write(
        &served_cli.join("Cargo.toml"),
        "[package]\nname = \"demo-cli\"\nversion = \"0.10.0\"\nedition = \"2024\"\n\n[dependencies]\ndemo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }\n",
    );
    write(&served_cli.join("Cargo.lock"), &served_lock);
    write(&served_cli.join("src/main.rs"), "fn main() {}\n");
    let cli_served_members = file_inventory(&served_cli).expect("served cli inventory");
    let cli_download = root.join("registry/crates/demo-cli/0.10.0/download");
    fs::create_dir_all(cli_download.parent().expect("download dir")).expect("download dir");
    pack(&served_stage, &cli_download, &["demo-cli-0.10.0"]);
    let cli_checksum = file_sha256(&cli_download);

    for (name, members) in [
        ("demo-dep-0.10.0", &dep_original_members),
        ("demo-runtime-0.10.0", &runtime_members),
        ("demo-cli-0.10.0", &cli_original_members),
    ] {
        write_json(
            &root.join(format!("metadata/{name}/original-files.json")),
            &serde_json::to_value(members).expect("inventory"),
        );
    }
    for (name, members) in [
        ("demo-dep-0.10.0", &dep_served_members),
        ("demo-runtime-0.10.0", &runtime_members),
        ("demo-cli-0.10.0", &cli_served_members),
    ] {
        write_json(
            &root.join(format!("metadata/{name}/served-files.json")),
            &serde_json::to_value(members).expect("inventory"),
        );
    }
    for (name, source_path) in [
        ("demo-dep-0.10.0", dep.join("Cargo.toml")),
        ("demo-dep-0.10.0", served_dep.join("Cargo.toml")),
        ("demo-cli-0.10.0", cli.join("Cargo.toml")),
        ("demo-cli-0.10.0", served_cli.join("Cargo.toml")),
    ] {
        let served = source_path
            .to_str()
            .is_some_and(|path| path.contains("stage-served"));
        let suffix = if served { "served" } else { "original" };
        write(
            &root.join(format!("metadata/{name}/Cargo.toml.{suffix}")),
            fs::read(&source_path).expect("manifest"),
        );
    }

    for (name, checksum) in [
        ("demo-dep", &dep_checksum),
        ("demo-runtime", &runtime_checksum),
        ("demo-cli", &cli_checksum),
    ] {
        write_json(
            &root.join(index_row_path(name)),
            &json!({"name": name, "vers": VERSION, "cksum": checksum}),
        );
    }

    write(&root.join("source.tar"), "fixture source archive\n");
    write(&root.join("source-files.json"), b"{}");

    write(
        &root.join("install-lock/original.Cargo.lock"),
        original_lock.as_bytes(),
    );
    write(
        &root.join("install-lock/served.Cargo.lock"),
        served_lock.as_bytes(),
    );
    let cli_source = if journey == Journey::MissingCompilerSource {
        "src/absent.rs"
    } else {
        "src/main.rs"
    };
    let dep_id = format!("{INDEX}#demo-dep@{VERSION}");
    let metadata = json!({
        "workspace_members": ["path+fixture#demo-cli@0.10.0"],
        "resolve": {
            "root": "path+fixture#demo-cli@0.10.0",
            "nodes": [
                {"id": "path+fixture#demo-cli@0.10.0", "dependencies": [dep_id]},
                {"id": dep_id, "dependencies": []},
            ],
        },
        "packages": [
            {
                "name": "demo-cli",
                "version": VERSION,
                "id": "path+fixture#demo-cli@0.10.0",
                "source": Value::Null,
                "manifest_path": cli.join("Cargo.toml"),
                "targets": [{"kind": ["bin"], "name": BIN, "src_path": cli.join(cli_source)}],
            },
            {
                "name": "demo-dep",
                "version": VERSION,
                "id": dep_id,
                "source": INDEX,
                "manifest_path": dep.join("Cargo.toml"),
                "targets": [{"kind": ["lib"], "name": "demo_dep", "src_path": dep.join("src/lib.rs")}],
            },
        ],
    });
    write_json(&root.join("install-lock/metadata.json"), &metadata);
    let metadata_bytes = fs::read(root.join("install-lock/metadata.json")).expect("metadata");

    let locked = command_record(
        &mut journal(&root.join("install-lock")),
        "install-locked-metadata",
        "cargo",
        &[
            "--config",
            "registries.adze-local.index=\"sparse+http://127.0.0.1:5000/verified/index/\"",
            "metadata",
            "--locked",
            "--format-version",
            "1",
        ],
        &dir.join("checkout").display().to_string(),
        0,
        [&metadata_bytes, b""],
    );
    write_json(
        &root.join("install-lock/verified.json"),
        &json!({
            "source": source(),
            "intent_sha256": locked.intent_sha256(),
            "root": "demo-cli",
            "version": VERSION,
            "external_root_archive_sha256": cli_checksum,
            "registry": INDEX,
            "dependency_checksums": {"demo-dep": dep_checksum},
            "original_lock_sha256": sha256(original_lock.as_bytes()),
            "served_lock_sha256": sha256(served_lock.as_bytes()),
            "locked_metadata_sha256": sha256(&metadata_bytes),
            "package_first_qualified": false,
        }),
    );

    let tracking_record = json!({
        "bins": [format!("{BIN}{}", std::env::consts::EXE_SUFFIX)],
        "profile": "release",
        "version_req": format!("={VERSION}"),
        "rustc": "rustc 1.95.0\nhost: fixture-host\nrelease: 1.95.0",
        "target": "fixture-host",
    });
    let package_key = format!("demo-cli {VERSION} ({INDEX})");
    let mut installs = serde_json::Map::new();
    installs.insert(package_key.clone(), tracking_record.clone());
    write_json(
        &root.join("install/cargo-tracking.json"),
        &json!({"installs": Value::Object(installs)}),
    );
    let image = b"compiler produced demo binary bytes\n";
    write(&root.join("install/compiler-image.bin"), image);
    // Cargo's installation home is disposable. The retained reader must use
    // the archived files even when this absolute source path no longer exists.
    let installed_dep = dir.join("expired-home/demo-dep");
    let installed_cli = dir.join("expired-home/demo-cli");
    let executable = dir
        .join("target/release")
        .join(format!("{BIN}{}", std::env::consts::EXE_SUFFIX));
    let dep_artifact = json!({
        "reason": "compiler-artifact", "package_id": dep_id,
        "target": {"kind":["lib"],"name":"demo_dep","src_path":installed_dep.join("src/lib.rs")},
        "manifest_path": installed_dep.join("Cargo.toml"), "profile":{"test":false},
        "fresh":false,"executable":null,
    });
    let mut cli_artifact = json!({
        "reason": "compiler-artifact", "package_id": format!("{INDEX}#demo-cli@{VERSION}"),
        "target": {"kind":["bin"],"name":BIN,"src_path":installed_cli.join(cli_source)},
        "manifest_path": installed_cli.join("Cargo.toml"), "profile":{"test":false},
        "fresh":false,"executable":executable,"filenames":[executable],
    });
    let mut messages = Vec::new();
    if journey != Journey::MissingCompilerDependency {
        messages.push(dep_artifact);
    }
    if journey == Journey::UnlockedCompilerPackage {
        messages.push(json!({
            "reason":"compiler-artifact","package_id":format!("{INDEX}#demo-runtime@{VERSION}")
        }));
    }
    messages.push(cli_artifact.clone());
    messages.push(json!({"reason":"build-finished","success":true}));
    if journey == Journey::ExtraCompilerMessage {
        messages.push(json!({"reason":"compiler-message","package_id":dep_id}));
    }
    if journey == Journey::OtherCompilerImage {
        cli_artifact["executable"] = json!("unrelated");
    }
    let mut installed_stdout = messages
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    if journey == Journey::MalformedCompilerMessage {
        installed_stdout.insert_str(0, "not JSON\n");
    }
    let install_root = dir.join("install-root");
    let requested_root = if journey == Journey::OtherInstallRoot {
        dir.join("unrelated")
    } else {
        install_root.clone()
    };
    let install = command_record(
        &mut journal(&root.join("install")),
        "cargo-install-cli",
        "cargo",
        &[
            "--config",
            "registries.adze-local.index=\"sparse+http://127.0.0.1:5000/verified/index/\"",
            "install",
            "--locked",
            "--registry",
            "adze-local",
            "demo-cli",
            "--bin",
            BIN,
            "--version",
            VERSION,
            "--message-format=json",
            "--root",
            requested_root.to_str().unwrap(),
        ],
        &dir.join("cargo-home").display().to_string(),
        0,
        [installed_stdout.as_bytes(), b""],
    );
    let artifact = |relative: &str| {
        let path = root.join(relative);
        let bytes = fs::read(&path).expect("fixture artifact");
        json!({"path": relative, "bytes": bytes.len(), "sha256": sha256(&bytes)})
    };
    write_json(
        &root.join("install/verified-build.json"),
        &json!({
            "source": source(),
            "intent_sha256": install.intent_sha256(),
            "stdout_sha256": sha256(install.stdout()),
            "locked_metadata_sha256": sha256(&metadata_bytes),
            "compiler_units": if journey == Journey::OtherCompilerCount { 3 } else { 2 },
            "verified_package_archives": {"demo-dep": dep_checksum, "demo-cli": cli_checksum},
            "binary_artifact": cli_artifact,
            "installed_package": package_key,
            "tracking": tracking_record,
            "matching_deps_image": dir.join("target/release/deps").join(format!("{BIN}-0123456789abcdef{}", std::env::consts::EXE_SUFFIX)),
            "retained": artifact("install/compiler-image.bin"),
            "installed": {"size_bytes": image.len(), "sha256": sha256(image)},
            "scope": "fixture",
        }),
    );

    let binary = install_root.join(format!("bin/{BIN}{}", std::env::consts::EXE_SUFFIX));
    let starter_parent = dir.join("starter-parent");
    let init_cwd = if journey == Journey::CallerInitDirectory {
        dir.join("checkout")
    } else {
        starter_parent.clone()
    };
    let init = command_record(
        &mut journal(&root.join("init")),
        "installed-cli-init",
        &binary.display().to_string(),
        &[
            "init",
            "calc",
            "--output",
            starter_parent.display().to_string().as_str(),
        ],
        &init_cwd.display().to_string(),
        0,
        [b"", b"\xffinit"],
    );

    let manifest = "[package]\nname = \"calc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ndemo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }\ndemo-runtime = { version = \"=0.10.0\", registry = \"adze-local\" }\n";
    write(&root.join("starter-inputs/effective-Cargo.toml"), manifest);
    let starter_lock = format!(
        "version = 4\n\n[[package]]\nname = \"calc\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"demo-dep\"\nversion = \"0.10.0\"\nsource = \"{INDEX}\"\nchecksum = \"{dep_checksum}\"\n\n[[package]]\nname = \"demo-runtime\"\nversion = \"0.10.0\"\nsource = \"{INDEX}\"\nchecksum = \"{runtime_checksum}\"\n"
    );
    let lock_digest = sha256(starter_lock.as_bytes());
    write(
        &root.join(format!("starter-inputs/lock-{lock_digest}.lock")),
        starter_lock.as_bytes(),
    );
    let project = starter_parent.join("calc").display().to_string();
    // Hand the production journal and its actual receipt format to the
    // qualification reader. The command outcomes themselves are synthetic.
    let other = dir.join("other-project").display().to_string();
    let starter = starter_records(
        &root,
        if journey == Journey::OtherProject {
            &other
        } else {
            &project
        },
        journey,
    );
    write_multi_journal_whole_run_receipt(
        &root,
        &[
            JournalSlice {
                name: "install",
                root: &root.join("install"),
                ordered_names: &["cargo-install-cli"],
                observations: std::slice::from_ref(&install),
            },
            JournalSlice {
                name: "init",
                root: &root.join("init"),
                ordered_names: &["installed-cli-init"],
                observations: std::slice::from_ref(&init),
            },
            JournalSlice {
                name: "starter",
                root: &root,
                ordered_names: &STARTER_PLAN.map(|(name, _)| name),
                observations: &starter,
            },
        ],
    )
    .expect("whole-run receipt");

    let resolution = command_record(
        &mut journal(&root.join("starter-resolution")),
        "starter-locked-metadata",
        "cargo",
        &["metadata", "--locked", "--format-version", "1"],
        if journey == Journey::OtherPostflight {
            &other
        } else {
            &project
        },
        0,
        [b"{}", b""],
    );
    write_json(
        &root.join("starter-resolution/verified.json"),
        &json!({
            "source": source(),
            "intent_sha256": resolution.intent_sha256(),
            "metadata_sha256": sha256(resolution.stdout()),
            "manifest_sha256": sha256(manifest.as_bytes()),
            "lock_sha256": lock_digest,
            "registry": INDEX,
            "root": "path+fixture#calc@0.1.0",
            "resolved_packages": 3,
            "verified_package_archives": {"demo-dep": dep_checksum, "demo-runtime": runtime_checksum},
            "installed_cli": "demo-cli",
            "package_first_qualified": false,
            "scope": "fixture",
        }),
    );

    let provenance = build_provenance(&root, dep_checksum.as_str(), cli_checksum.as_str());
    write_json(&root.join(PROVENANCE_RECEIPT), &provenance);
}

fn build_provenance(root: &Path, _dep_checksum: &str, _cli_checksum: &str) -> Value {
    let manifest_change = |member: &str, original: &str, served: &str| {
        json!({
            "member": member,
            "before_sha256": file_sha256(&root.join(original)),
            "after_sha256": file_sha256(&root.join(served)),
            "reason": if member == "Cargo.lock" {
                "prepared install-root registry source and checksums"
            } else {
                "existing local-registry exact-version manifest rewrite"
            },
        })
    };
    let archive = |name: &str, changes: Vec<Value>| {
        let member = format!("{name}-{VERSION}");
        json!({
            "name": name,
            "version": VERSION,
            "state": "indexed_from_served_manifest",
            "transformation": "fixture",
            "inventory_scope": "fixture",
            "original": artifact(root, &format!("original/{member}.crate")),
            "served": artifact(root, &format!("registry/crates/{name}/{VERSION}/download")),
            "original_manifest": artifact(root, &format!("metadata/{member}/Cargo.toml.original")),
            "served_manifest": artifact(root, &format!("metadata/{member}/Cargo.toml.served")),
            "original_members": artifact(root, &format!("metadata/{member}/original-files.json")),
            "served_members": artifact(root, &format!("metadata/{member}/served-files.json")),
            "changes": changes,
            "sparse_index": artifact(root, &index_row_path(name)),
            "metadata_claim": "fixture",
            "lock_claim": "fixture",
        })
    };
    let mut provenance = json!({
        "schema_version": "2",
        "kind": "local-release-archive-preparation",
        "package_first_qualified": false,
        "harness_status": "in_progress",
        "stage": "qualification",
        "error": Value::Null,
        "selected_version": VERSION,
        "release_graph_authority": GRAPH_AUTHORITY,
        "ordered_crates": GRAPH,
        "archive_preparation_complete": true,
        "verified_install_index": INDEX,
        "source": {
            "commit": COMMIT,
            "tree": TREE,
            "clean_tracked_and_untracked": true,
            "ignored_files": "excluded by git archive; no working-tree files copied",
            "gitlinks": [],
            "gitlinks_outside_selected_packages": true,
            "selected_package_roots": {"demo-dep": "dep", "demo-runtime": "runtime", "demo-cli": "cli"},
            "archive": artifact(root, "source.tar"),
            "inventory": artifact(root, "source-files.json"),
            "checked_after_packaging": true,
        },
        "archives": [
            archive("demo-dep", vec![manifest_change(
                "Cargo.toml",
                "metadata/demo-dep-0.10.0/Cargo.toml.original",
                "metadata/demo-dep-0.10.0/Cargo.toml.served",
            )]),
            archive("demo-runtime", vec![]),
            archive("demo-cli", vec![
                manifest_change(
                    "Cargo.toml",
                    "metadata/demo-cli-0.10.0/Cargo.toml.original",
                    "metadata/demo-cli-0.10.0/Cargo.toml.served",
                ),
                manifest_change(
                    "Cargo.lock",
                    "install-lock/original.Cargo.lock",
                    "install-lock/served.Cargo.lock",
                ),
            ]),
        ],
        "installed_image_observation": {
            "requested_package": "demo-cli",
            "requested_version": VERSION,
            "install_root_relative_path": format!("bin/{BIN}{}", std::env::consts::EXE_SUFFIX),
            "observed_image": {
                "size_bytes": fs::metadata(root.join("install/compiler-image.bin")).expect("image").len(),
                "sha256": file_sha256(&root.join("install/compiler-image.bin")),
            },
            "matched_after_init_exit_zero": true,
            "scope": "fixture",
        },
        "pending_claims": ["fixture"],
    });
    provenance["install_lock_artifacts"] = json!(
        [
            "original.Cargo.lock",
            "served.Cargo.lock",
            "commands/00000001/intent.json",
            "commands/00000001/stdout.bin",
            "commands/00000001/stderr.bin",
            "commands/00000001/completion.json",
            "metadata.json",
            "verified.json",
        ]
        .map(|name| artifact(root, &format!("install-lock/{name}")))
    );
    provenance["install_build_artifacts"] = json!([
        artifact(root, "install/compiler-image.bin"),
        artifact(root, "install/verified-build.json"),
        artifact(root, "install/cargo-tracking.json"),
        artifact(root, "install/commands/00000001/intent.json"),
        artifact(root, "install/commands/00000001/stdout.bin"),
        artifact(root, "install/commands/00000001/stderr.bin"),
        artifact(root, "install/commands/00000001/completion.json"),
    ]);
    let resolution = read_value(&root.join("starter-resolution/verified.json"));
    let digest = resolution["lock_sha256"]
        .as_str()
        .expect("starter lock digest");
    provenance["starter_resolution_artifacts"] = json!([
        artifact(root, "starter-resolution/verified.json"),
        artifact(root, "starter-inputs/effective-Cargo.toml"),
        artifact(root, &format!("starter-inputs/lock-{digest}.lock")),
        artifact(root, "starter-resolution/commands/00000001/intent.json"),
        artifact(root, "starter-resolution/commands/00000001/stdout.bin"),
        artifact(root, "starter-resolution/commands/00000001/stderr.bin"),
        artifact(root, "starter-resolution/commands/00000001/completion.json"),
    ]);
    provenance["starter_journal_artifacts"] = json!(
        starter_journal_paths()
            .iter()
            .map(|path| artifact(root, path))
            .collect::<Vec<_>>()
    );
    provenance
}

fn journal(root: &Path) -> CommandJournal {
    fs::create_dir_all(root).expect("journal root");
    CommandJournal::create(
        root,
        SourceBinding {
            source_commit: COMMIT.into(),
            source_tree: TREE.into(),
            selected_version: VERSION.into(),
        },
        JournalLimits {
            commands: 3,
            request_bytes: 64 * 1024,
            completion_bytes: 64 * 1024,
        },
    )
    .expect("new command journal")
}

fn command_record(
    journal: &mut CommandJournal,
    name: &str,
    program: &str,
    arguments: &[&str],
    cwd: &str,
    exit: u8,
    [stdout, stderr]: [&[u8]; 2],
) -> RecordedObservation {
    let request = ReleaseCommand::new(
        name.to_owned(),
        program.into(),
        arguments.iter().map(Into::into).collect(),
        cwd.into(),
        Vec::new(),
        CapturePolicy {
            stdout_bytes: 64 * 1024,
            stderr_bytes: 64 * 1024,
            total_millis: 100,
            drain_millis: 20,
            cleanup_millis: 20,
        },
    )
    .expect("command");
    #[cfg(unix)]
    let status = {
        use std::os::unix::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(i32::from(exit) << 8)
    };
    #[cfg(windows)]
    let status = {
        use std::os::windows::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(u32::from(exit))
    };
    journal
        .begin(request)
        .expect("intent")
        .complete(CommandObservation::natural(
            status,
            stdout.to_vec(),
            stderr.to_vec(),
        ))
        .expect("completion")
}

fn starter_records(root: &Path, project: &str, journey: Journey) -> [RecordedObservation; 3] {
    let mut commands = journal(root);
    let tests = "running 3 tests\ntest test_generated_parser_respects_precedence ... ok\ntest test_parse_document_exposes_recovered_document ... ok\ntest test_bad_input_reports_diagnostics ... ok\n\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s\n";
    let mut diagnostic =
        b"unexpected token \"@\", expected one of: number at 1:5 (bytes 4..5)\n1 + @\n    ^\n"
            .to_vec();
    if journey != Journey::MissingEofDiagnostic {
        diagnostic.extend_from_slice(
            b"unexpected end of input, expected one of: number at 1:6 (bytes 5..5)\n1 + @\n     ^\n",
        );
    }
    if journey == Journey::ExtraFailure {
        diagnostic.extend_from_slice(b"error: unrelated failure\n");
    }
    if journey == Journey::NonUtf8Diagnostic {
        diagnostic.splice(..0, [0xff, b'\n']);
    }
    let expression = if journey == Journey::OtherInput {
        "9"
    } else {
        "1 + 2 * 3"
    };
    [
        command_record(
            &mut commands,
            "starter-cargo-test",
            if journey == Journey::OtherCargo {
                "other-cargo"
            } else {
                "cargo"
            },
            &["test"],
            project,
            0,
            [tests.as_bytes(), b""],
        ),
        command_record(
            &mut commands,
            "starter-parse-valid",
            "cargo",
            &["run", "--example", "parse", "--", expression],
            project,
            0,
            [b"Add(Number(1), (), Mul(Number(2), (), Number(3)))\n", b""],
        ),
        command_record(
            &mut commands,
            "starter-parse-invalid",
            "cargo",
            if journey == Journey::MissingQuiet {
                &["run", "--example", "parse", "--", "1 + @"]
            } else {
                &["run", "--quiet", "--example", "parse", "--", "1 + @"]
            },
            project,
            1,
            [
                if journey == Journey::InvalidValue {
                    b"Number(9)"
                } else {
                    b""
                },
                &diagnostic,
            ],
        ),
    ]
}

fn receipt_commands() -> Vec<crate::local_registry::CapturedCommand> {
    [
        "starter-cargo-test",
        "starter-parse-valid",
        "starter-parse-invalid",
    ]
    .map(|name| crate::local_registry::CapturedCommand {
        name: name.to_owned(),
        argv: vec!["cargo".to_owned(), "test".to_owned()],
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    })
    .to_vec()
}

fn build_fixture_receipt(fixture: &Fixture) -> crate::local_release_receipt::LocalReleaseReceipt {
    let published = [
        crate::local_registry::PublishedCrate {
            name: "demo-dep".into(),
            version: VERSION.into(),
            checksum: file_sha256(&fixture.path("registry/crates/demo-dep/0.10.0/download")),
        },
        crate::local_registry::PublishedCrate {
            name: "demo-runtime".into(),
            version: VERSION.into(),
            checksum: file_sha256(&fixture.path("registry/crates/demo-runtime/0.10.0/download")),
        },
        crate::local_registry::PublishedCrate {
            name: "demo-cli".into(),
            version: VERSION.into(),
            checksum: file_sha256(&fixture.path("registry/crates/demo-cli/0.10.0/download")),
        },
    ];
    let graph = graph();
    crate::local_release_receipt::build_receipt_with_graph(
        crate::local_release_receipt::SourceBinding {
            commit: COMMIT,
            artifacts_dir: &fixture.root,
        },
        VERSION,
        GRAPH_AUTHORITY,
        crate::local_registry::REGISTRY_NAME,
        &published,
        Path::new("starter"),
        &receipt_commands(),
        Some(&graph),
    )
    .expect("receipt")
}

fn assert_refused(fixture: &Fixture, predicate: &str) -> Qualification {
    let qualification = fixture.derive();
    assert!(
        !qualification.package_first_qualified,
        "fixture still qualified after the {predicate} defect"
    );
    let entry = qualification
        .predicate(predicate)
        .unwrap_or_else(|| panic!("missing {predicate}"));
    assert!(!entry.derived, "{predicate} did not refuse: {entry:#?}");
    assert!(
        entry
            .reason
            .as_deref()
            .is_some_and(|reason| !reason.is_empty()),
        "{predicate} refused without a reason"
    );
    qualification
}

#[test]
fn test_complete_fixture_derives_every_predicate() {
    let fixture = Fixture::new();
    let qualification = fixture.derive();
    assert!(qualification.package_first_qualified, "{qualification:#?}");
    assert_eq!(qualification.predicates.len(), REQUIRED.len());
    for id in REQUIRED {
        let entry = qualification.predicate(id).expect("required predicate");
        assert!(entry.derived, "{id}: {entry:#?}");
        assert!(!entry.evidence.is_empty(), "{id} cites no evidence");
    }
}

/// Write a fresh, internally consistent journal and receipt for every
/// variant. A stale checksum must not mask a wrong command or parser result.
#[test]
fn test_whole_run_rejects_a_different_executable_project_or_starter_result() {
    let mut accepted = Vec::new();
    for (journey, reason) in [
        (Journey::OtherInstallRoot, "installed binary path"),
        (Journey::CallerInitDirectory, "init working directory"),
        (Journey::OtherCargo, "Cargo program"),
        (Journey::OtherProject, "working directory"),
        (Journey::OtherPostflight, "working directory"),
        (Journey::OtherInput, "arguments"),
        (Journey::InvalidValue, "exit 1 and no value"),
        (Journey::NonUtf8Diagnostic, "UTF-8"),
        (Journey::MissingQuiet, "arguments"),
        (Journey::MissingEofDiagnostic, "both starter diagnostics"),
        (Journey::ExtraFailure, "both starter diagnostics"),
    ] {
        let fixture = Fixture::journey(journey);
        match fixture.starter_predicate() {
            Ok(_) => accepted.push(journey),
            Err(error) => assert!(
                format!("{error:#}").contains(reason),
                "{journey:?}: {error:#}"
            ),
        }
    }
    assert!(
        accepted.is_empty(),
        "qualified invalid journeys: {accepted:?}"
    );
}

#[test]
fn test_whole_run_requires_five_ordered_operations_and_their_digests() {
    let fixture = Fixture::new();
    let path = fixture.path("whole-run-receipt.json");
    let receipt = read_value(&path);
    fixture.starter_predicate().expect("complete journey");
    assert_eq!(receipt["operation_count"], 5);
    assert_eq!(receipt["operations"][1]["stderr"]["utf8"], false);
    let mut reordered = receipt["operations"].clone();
    reordered.as_array_mut().unwrap().swap(0, 1);
    let starter_only = Value::Array(receipt["operations"].as_array().unwrap()[2..].to_vec());
    for (pointer, value) in [
        ("/operations", reordered),
        ("/operations", starter_only),
        ("/operation_count", json!(3)),
        ("/operations/0/journal", json!("init")),
        ("/operations/0/intent_sha256", json!("wrong")),
        ("/operations/1/completion_sha256", json!("wrong")),
        ("/operations/1/stderr/utf8", json!(true)),
        ("/operations/2/stdout/bytes", json!(0)),
        ("/operations/3/stdout/sha256", json!("wrong")),
        ("/operations/4/stderr/sha256", json!("wrong")),
        ("/operations/4/exit_code", json!(0)),
        ("/operations/4/success", json!(true)),
        ("/whole_run_sha256", json!("wrong")),
        ("/package_first_qualified", json!(true)),
    ] {
        let mut changed = receipt.clone();
        assert_ne!(changed.pointer(pointer), Some(&value), "{pointer}");
        *changed.pointer_mut(pointer).unwrap() = value;
        write_json(&path, &changed);
        let error = fixture.starter_predicate().expect_err(pointer);
        assert!(
            error.to_string().contains("whole-run receipt"),
            "{pointer}: {error:#}"
        );
    }
}

#[test]
fn test_whole_run_refuses_incomplete_or_unplanned_journal_evidence() {
    let fixture = Fixture::new();
    let mut mismatched = Fixture::new();
    mismatched.rewrite_intent("install", |intent| {
        intent["request"]["program"]["units_hex"] = json!("00");
    });
    let error = mismatched
        .starter_predicate()
        .expect_err("forged Cargo display");
    assert!(format!("{error:#}").contains("native units"), "{error:#}");

    let path = fixture.path("init/commands/00000001/completion.json");
    let completion = read_value(&path);
    fixture.starter_predicate().expect("complete journey");
    for (pointer, value, reason) in [
        ("/id", json!(2), "journal ID"),
        ("/stdout/path", json!("other.bin"), "stdout path"),
        ("/stderr/observed_bytes", json!(6), "observed_bytes"),
        ("/stderr/retained_bytes", json!(0), "retained_bytes"),
        (
            "/stderr/truncated_by_journal",
            json!(true),
            "incomplete stderr",
        ),
        (
            "/stdout/capture_limit_exceeded",
            json!(true),
            "incomplete stdout",
        ),
    ] {
        let mut changed = completion.clone();
        assert_ne!(changed.pointer(pointer), Some(&value), "{pointer}");
        *changed.pointer_mut(pointer).unwrap() = value;
        write_json(&path, &changed);
        let error = fixture.starter_predicate().expect_err(pointer);
        assert!(error.to_string().contains(reason), "{pointer}: {error:#}");
    }
    write_json(&path, &completion);
    fs::create_dir(fixture.path("commands/00000004")).unwrap();
    let error = fixture.starter_predicate().expect_err("orphan slot");
    assert!(
        error.to_string().contains("journal contains 4 entries"),
        "{error:#}"
    );
}

/// A refusal must name the evidence that failed, not only report `false`.
fn assert_reason(qualification: &Qualification, predicate: &str, needle: &str) {
    let entry = qualification
        .predicate(predicate)
        .unwrap_or_else(|| panic!("missing {predicate}"));
    assert!(!entry.derived, "{predicate} still derived: {entry:#?}");
    let reason = entry.reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains(needle),
        "{predicate} refused with {reason:?}, expected it to mention {needle:?}"
    );
}

#[test]
fn test_every_refusal_names_the_rejected_evidence() {
    let mut fixture = Fixture::new();
    fixture.set("/source/clean_tracked_and_untracked", json!(false));
    assert_reason(&fixture.derive(), CLEAN_SOURCE, "clean tracked/untracked");

    let fixture = Fixture::new();
    fs::remove_file(fixture.path("original/demo-dep-0.10.0.crate")).expect("remove archive");
    assert_reason(
        &fixture.derive(),
        ARCHIVES,
        "missing original/demo-dep-0.10.0.crate",
    );

    let fixture = Fixture::new();
    let completion = fixture.path("install-lock/commands/00000001/completion.json");
    let mut record = read_value(&completion);
    record["natural_status"]["code"] = json!(1);
    write_json(&completion, &record);
    assert_reason(
        &fixture.derive(),
        LOCKED_RESOLUTION,
        "install-lock resolution did not exit zero",
    );

    let mut fixture = Fixture::new();
    fixture.rewrite_intent("install", |intent| {
        let arguments = intent["request"]["arguments"]
            .as_array_mut()
            .expect("arguments");
        arguments.retain(|argument| argument["display"] != json!("--locked"));
    });
    assert_reason(&fixture.derive(), INSTALL_JOURNAL, "missing `--locked`");

    let fixture = Fixture::new();
    let verified = fixture.path("install/verified-build.json");
    let mut report = read_value(&verified);
    report["installed"]["sha256"] = json!("5".repeat(64));
    write_json(&verified, &report);
    assert_reason(
        &fixture.derive(),
        COMPILER_IMAGE,
        "installed CLI bytes differ from the retained compiler image",
    );

    let fixture = Fixture::new();
    let completion = fixture.path("commands/00000003/completion.json");
    let mut record = read_value(&completion);
    record["natural_status"]["code"] = json!(0);
    write_json(&completion, &record);
    assert_reason(
        &fixture.derive(),
        INSTALLED_STARTER,
        "starter command `starter-parse-invalid` exited 0",
    );

    let mut fixture = Fixture::new();
    fixture.set("/package_first_qualified", json!(true));
    assert_reason(
        &fixture.derive(),
        AGGREGATE,
        "declares package-first qualification without a computed aggregate",
    );
}

#[test]
fn test_derivation_is_repeatable_and_agrees_with_the_retained_aggregate() {
    let mut fixture = Fixture::new();
    let first = fixture.derive();
    assert!(first.package_first_qualified, "{first:#?}");
    fixture.qualify();
    let second = fixture.derive();
    assert_eq!(
        second.package_first_qualified,
        first.package_first_qualified
    );
    for id in REQUIRED {
        assert_eq!(second.derived(id), first.derived(id), "{id}");
    }
    let retained: Qualification = read_json_from(&fixture.path(QUALIFICATION_FILE));
    assert!(retained.package_first_qualified);
}

fn read_json_from<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    serde_json::from_slice(&fs::read(path).expect("retained fixture")).expect("retained JSON")
}

#[test]
fn test_receipt_computes_qualification_from_the_same_evidence() {
    let mut fixture = Fixture::new();
    fixture.qualify();
    let receipt = build_fixture_receipt(&fixture);
    assert!(
        receipt.package_first_qualified,
        "{:?}",
        receipt.qualification
    );
    let json = serde_json::to_value(&receipt).expect("serialize");
    assert_eq!(json["package_first_qualified"], true);
    assert_eq!(json["qualification"]["package_first_qualified"], true);
    let refused = json["qualification"]["predicates"]
        .as_array()
        .expect("predicates")
        .iter()
        .filter(|entry| entry["derived"] != true)
        .collect::<Vec<_>>();
    assert!(refused.is_empty(), "{refused:#?}");

    // The same receipt refuses once one retained archive changes.
    write(
        &fixture.path("registry/crates/demo-dep/0.10.0/download"),
        b"replaced archive bytes",
    );
    let refused = build_fixture_receipt(&fixture);
    assert!(!refused.package_first_qualified);
    assert!(!refused.qualification.derived(ARCHIVES));
    assert!(refused.qualification.derived(CLEAN_SOURCE));
}

#[test]
fn test_missing_provenance_receipt_refuses_every_predicate() {
    let dir = tempfile::tempdir().expect("temp dir");
    let graph = graph();
    let qualification = derive(dir.path(), Some(&graph), VERSION);
    assert!(!qualification.package_first_qualified);
    assert_eq!(qualification.predicates.len(), REQUIRED.len());
    for entry in &qualification.predicates {
        assert!(!entry.derived, "{entry:#?}");
        assert!(entry.reason.is_some(), "{entry:#?}");
    }
}

#[test]
fn test_unparseable_provenance_receipt_refuses_without_panicking() {
    let dir = tempfile::tempdir().expect("temp dir");
    write(&dir.path().join(PROVENANCE_RECEIPT), b"{ not json");
    let graph = graph();
    let qualification = derive(dir.path(), Some(&graph), VERSION);
    assert!(!qualification.package_first_qualified);
    assert!(!qualification.derived(CLEAN_SOURCE));
    assert!(!qualification.derived(AGGREGATE));
}

#[test]
fn test_dirty_source_refuses_qualification() {
    let mut fixture = Fixture::new();
    fixture.set("/source/clean_tracked_and_untracked", json!(false));
    assert_refused(&fixture, CLEAN_SOURCE);
}

#[test]
fn test_release_graph_disagreement_refuses_qualification() {
    let fixture = Fixture::new();
    let mut wrong = graph();
    wrong.push("unlisted-crate".to_owned());
    let qualification = derive(&fixture.root, Some(&wrong), VERSION);
    assert!(!qualification.package_first_qualified);
    assert!(!qualification.derived(CLEAN_SOURCE));

    let qualification = derive(&fixture.root, None, VERSION);
    assert!(!qualification.derived(CLEAN_SOURCE));
}

#[test]
fn test_stale_selected_version_refuses_qualification() {
    let fixture = Fixture::new();
    let graph = graph();
    let qualification = derive(&fixture.root, Some(&graph), "0.10.1");
    assert!(!qualification.package_first_qualified);
    assert!(!qualification.derived(CLEAN_SOURCE));
    assert!(!qualification.derived(INSTALL_JOURNAL));
}

#[test]
fn test_changed_source_archive_refuses_qualification() {
    let fixture = Fixture::new();
    write(&fixture.path("source.tar"), b"different source bytes");
    assert_refused(&fixture, CLEAN_SOURCE);
}

#[test]
fn test_stale_source_identity_refuses_journal_bound_predicates() {
    let mut fixture = Fixture::new();
    fixture.set(
        "/source/commit",
        json!("1b3af6191a4ef65b79e2ea33e74dace586ddc0ff"),
    );
    let qualification = assert_refused(&fixture, LOCKED_RESOLUTION);
    assert!(!qualification.derived(INSTALL_JOURNAL));
    assert!(!qualification.derived(INSTALLED_STARTER));
}

#[test]
fn test_missing_or_changed_archives_refuse_qualification() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.path("original/demo-dep-0.10.0.crate")).expect("remove archive");
    assert_refused(&fixture, ARCHIVES);

    let fixture = Fixture::new();
    write(
        &fixture.path("registry/crates/demo-cli/0.10.0/download"),
        b"swapped served archive",
    );
    assert_refused(&fixture, ARCHIVES);

    let fixture = Fixture::new();
    write_json(
        &fixture.path(&index_row_path("demo-dep")),
        &json!({"name": "demo-dep", "vers": VERSION, "cksum": "0".repeat(64)}),
    );
    assert_refused(&fixture, ARCHIVES);
}

#[test]
fn test_declared_transformation_must_match_the_archives() {
    let mut fixture = Fixture::new();
    let changes = fixture.provenance["archives"][0]["changes"]
        .as_array()
        .expect("changes")
        .clone();
    let mut extra = changes.clone();
    extra.push(json!({
        "member": "src/lib.rs",
        "before_sha256": "0".repeat(64),
        "after_sha256": "1".repeat(64),
        "reason": "existing local-registry exact-version manifest rewrite",
    }));
    fixture.set("/archives/0/changes", json!(extra));
    assert_refused(&fixture, ARCHIVES);

    let mut fixture = Fixture::new();
    let mut edited = changes;
    edited[0]["after_sha256"] = json!("2".repeat(64));
    fixture.set("/archives/0/changes", json!(edited));
    assert_refused(&fixture, ARCHIVES);
}

#[test]
fn test_locked_resolution_defects_refuse_qualification() {
    let fixture = Fixture::new();
    let mut graph = read_value(&fixture.path("install-lock/metadata.json"));
    let deps = pstr_and_map(
        &read_value(&fixture.path("install-lock/verified.json")),
        "/dependency_checksums",
    )
    .unwrap();
    graph["packages"].as_array_mut().unwrap().push(json!({
        "name": "demo-runtime",
        "version": VERSION,
        "id": "registry#demo-runtime@0.10.0",
        "source": INDEX
    }));
    let error = verify_locked_metadata(
        &serde_json::to_vec(&graph).unwrap(),
        "demo-cli",
        VERSION,
        INDEX,
        &GRAPH.map(str::to_owned),
        &deps,
    )
    .expect_err("starter-only release archive in CLI metadata");
    assert!(
        error.to_string().contains("outside the CLI lock"),
        "{error:#}"
    );

    let mut fixture = Fixture::new();
    fixture.change_metadata_stdout("install-lock", "/install_lock_artifacts");
    assert_reason(
        &assert_refused(&fixture, LOCKED_RESOLUTION),
        LOCKED_RESOLUTION,
        "install-lock metadata does not match journaled stdout",
    );

    let fixture = Fixture::new();
    let completion = fixture.path("install-lock/commands/00000001/completion.json");
    let mut record = read_value(&completion);
    record["natural_status"]["code"] = json!(1);
    write_json(&completion, &record);
    assert_refused(&fixture, LOCKED_RESOLUTION);

    let fixture = Fixture::new();
    fs::remove_file(fixture.path("install-lock/verified.json")).expect("remove verified lock");
    assert_refused(&fixture, LOCKED_RESOLUTION);

    let fixture = Fixture::new();
    let verified = fixture.path("install-lock/verified.json");
    let mut report = read_value(&verified);
    report["dependency_checksums"]["demo-dep"] = json!("3".repeat(64));
    write_json(&verified, &report);
    assert_refused(&fixture, LOCKED_RESOLUTION);
}

#[test]
fn test_served_lock_must_name_the_verified_registry() {
    // A self-consistent checksum and a valid extra release package cannot
    // justify widening the CLI lock beyond its original packaged inputs.
    let fixture = Fixture::new();
    let served = fixture.path("install-lock/served.Cargo.lock");
    let text = fs::read_to_string(&served).expect("served lock");
    let extra = file_sha256(&fixture.path("registry/crates/demo-runtime/0.10.0/download"));
    write(
        &served,
        format!(
            "{text}\n[[package]]\nname = \"demo-runtime\"\nversion = \"0.10.0\"\nsource = \"{INDEX}\"\nchecksum = \"{extra}\"\n"
        ),
    );
    let path = fixture.path("install-lock/verified.json");
    let mut report = read_value(&path);
    report["served_lock_sha256"] = json!(file_sha256(&served));
    report["dependency_checksums"]["demo-runtime"] = json!(extra);
    write_json(&path, &report);
    assert_reason(
        &assert_refused(&fixture, LOCKED_RESOLUTION),
        LOCKED_RESOLUTION,
        "differs from the prepared original lock",
    );

    let fixture = Fixture::new();
    let served = fixture.path("install-lock/served.Cargo.lock");
    let text = fs::read_to_string(&served).expect("served lock");
    write(
        &served,
        text.replace(
            INDEX,
            "registry+https://github.com/rust-lang/crates.io-index",
        ),
    );
    assert_refused(&fixture, LOCKED_RESOLUTION);

    let fixture = Fixture::new();
    let served = fixture.path("install-lock/served.Cargo.lock");
    let text = fs::read_to_string(&served).expect("served lock");
    let checksum = text
        .lines()
        .find_map(|line| line.strip_prefix("checksum = \""))
        .expect("served checksum")
        .trim_end_matches('"')
        .to_owned();
    write(&served, text.replace(&checksum, &"4".repeat(64)));
    assert_refused(&fixture, LOCKED_RESOLUTION);
}

#[test]
fn test_install_journal_defects_refuse_qualification() {
    let mut accepted = Vec::new();
    for (journey, reason) in [
        (
            Journey::MissingCompilerDependency,
            "missing release package compiler artifacts",
        ),
        (Journey::UnlockedCompilerPackage, "compiler package absent"),
        (
            Journey::MissingCompilerSource,
            "missing from the served archive",
        ),
        (
            Journey::ExtraCompilerMessage,
            "messages follow build-finished",
        ),
        (
            Journey::OtherCompilerImage,
            "different binary compiler artifact",
        ),
        (Journey::OtherCompilerCount, "different compiler unit count"),
        (
            Journey::MalformedCompilerMessage,
            "parsing Cargo install JSON",
        ),
    ] {
        let qualification = Fixture::journey(journey).derive();
        if qualification.derived(INSTALL_JOURNAL) {
            accepted.push(journey);
        } else {
            assert_reason(&qualification, INSTALL_JOURNAL, reason);
            assert!(!qualification.package_first_qualified);
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted bad compiler evidence: {accepted:?}"
    );

    for name in ["demo-dep", "demo-cli", "demo-runtime"] {
        let mut fixture = Fixture::new();
        let path = fixture.path("install/verified-build.json");
        let mut report = read_value(&path);
        let packages = report["verified_package_archives"].as_object_mut().unwrap();
        if name == "demo-runtime" {
            let checksum =
                file_sha256(&fixture.path("registry/crates/demo-runtime/0.10.0/download"));
            packages.insert(name.into(), json!(checksum));
        } else {
            packages.remove(name).expect("required CLI archive");
        }
        write_json(&path, &report);
        fixture.refresh_artifacts("/install_build_artifacts");
        assert_reason(
            &assert_refused(&fixture, INSTALL_JOURNAL),
            INSTALL_JOURNAL,
            "compiled different package bytes",
        );
    }

    let fixture = Fixture::new();
    let completion = fixture.path("install/commands/00000001/completion.json");
    let mut record = read_value(&completion);
    record["natural_status"]["code"] = json!(2);
    write_json(&completion, &record);
    assert_refused(&fixture, INSTALL_JOURNAL);

    let mut fixture = Fixture::new();
    fixture.rewrite_intent("install", |intent| {
        let arguments = intent["request"]["arguments"]
            .as_array_mut()
            .expect("arguments");
        arguments.retain(|argument| argument["display"] != json!("--locked"));
    });
    let qualification = assert_refused(&fixture, INSTALL_JOURNAL);
    assert!(
        format!("{qualification:#?}").contains("--locked"),
        "the refusal must name the missing request option"
    );

    let fixture = Fixture::new();
    let tracking = fixture.path("install/cargo-tracking.json");
    let mut record = read_value(&tracking);
    let key = record["installs"]
        .as_object()
        .expect("installs")
        .keys()
        .next()
        .expect("install key")
        .clone();
    record["installs"][&key]["version_req"] = json!("^0.10");
    write_json(&tracking, &record);
    assert_refused(&fixture, INSTALL_JOURNAL);
}

#[test]
fn test_compiler_image_defects_refuse_qualification() {
    let fixture = Fixture::new();
    let verified = fixture.path("install/verified-build.json");
    let mut report = read_value(&verified);
    let unrelated = fixture
        .path("other/release")
        .join(format!("{BIN}{}", std::env::consts::EXE_SUFFIX));
    report["binary_artifact"]["executable"] = json!(unrelated);
    report["binary_artifact"]["filenames"] = json!([unrelated]);
    write_json(&verified, &report);
    assert_reason(
        &assert_refused(&fixture, COMPILER_IMAGE),
        COMPILER_IMAGE,
        "different release directories",
    );

    let fixture = Fixture::new();
    write(
        &fixture.path("install/compiler-image.bin"),
        b"replaced bytes\n",
    );
    assert_refused(&fixture, COMPILER_IMAGE);

    let fixture = Fixture::new();
    let verified = fixture.path("install/verified-build.json");
    let mut report = read_value(&verified);
    report["installed"]["sha256"] = json!("5".repeat(64));
    write_json(&verified, &report);
    assert_refused(&fixture, COMPILER_IMAGE);

    let mut fixture = Fixture::new();
    fixture.set(
        "/installed_image_observation/matched_after_init_exit_zero",
        json!(false),
    );
    assert_refused(&fixture, COMPILER_IMAGE);
}

#[test]
fn test_installed_starter_defects_refuse_qualification() {
    let mut fixture = Fixture::new();
    let path = fixture.path("starter-resolution/verified.json");
    let mut report = read_value(&path);
    report["verified_package_archives"]
        .as_object_mut()
        .unwrap()
        .remove("demo-runtime")
        .expect("starter-only archive");
    write_json(&path, &report);
    fixture.refresh_artifacts("/starter_resolution_artifacts");
    assert_reason(
        &assert_refused(&fixture, INSTALLED_STARTER),
        INSTALLED_STARTER,
        "did not verify every selected dependency archive",
    );

    let mut fixture = Fixture::new();
    fixture.change_metadata_stdout("starter-resolution", "/starter_resolution_artifacts");
    assert_reason(
        &assert_refused(&fixture, INSTALLED_STARTER),
        INSTALLED_STARTER,
        "starter metadata does not match journaled stdout",
    );

    let fixture = Fixture::new();
    let completion = fixture.path("commands/00000003/completion.json");
    let mut record = read_value(&completion);
    record["natural_status"]["code"] = json!(0);
    write_json(&completion, &record);
    assert_refused(&fixture, INSTALLED_STARTER);

    let fixture = Fixture::new();
    let manifest = fixture.path("starter-inputs/effective-Cargo.toml");
    let text = fs::read_to_string(&manifest).expect("manifest");
    write(
        &manifest,
        text.replace(
            "demo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }",
            "demo-dep = { path = \"../demo-dep\" }",
        ),
    );
    assert_refused(&fixture, INSTALLED_STARTER);

    let fixture = Fixture::new();
    write(
        &fixture.path("commands/00000002/stdout.bin"),
        b"Add(Number(1), (), Number(2))\n",
    );
    assert_refused(&fixture, INSTALLED_STARTER);

    let fixture = Fixture::new();
    write(
        &fixture.path("commands/00000001/stdout.bin"),
        b"running 1 test\ntest test_bad_input_reports_diagnostics ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    );
    assert_refused(&fixture, INSTALLED_STARTER);

    let fixture = Fixture::new();
    fs::remove_file(fixture.path("starter-resolution/verified.json"))
        .expect("remove starter resolution");
    assert_refused(&fixture, INSTALLED_STARTER);
}

#[test]
fn test_declared_aggregate_without_derivation_refuses() {
    let mut fixture = Fixture::new();
    fixture.set("/package_first_qualified", json!(true));
    assert_refused(&fixture, AGGREGATE);

    // The writer can evaluate fresh inputs before either copy is present.
    // A receipt reader must never fall back to that path.
    fixture.set("/package_first_qualified", json!(false));
    assert!(fixture.derive().package_first_qualified);
    let mut admitted = Vec::new();
    if build_fixture_receipt(&fixture).package_first_qualified {
        admitted.push("persisted read without either copy");
    }
    for status in ["completed_qualified", "completed_unqualified", "failed"] {
        fixture.set("/harness_status", json!(status));
        if fixture.derive().derived(AGGREGATE) {
            admitted.push(status);
        }
    }
    fixture.set("/harness_status", json!("in_progress"));
    fixture.qualify();
    fixture.set("/harness_status", json!("completed_qualified"));
    assert!(fixture.derive().package_first_qualified);
    for (pointer, wrong, original) in [
        ("/stage", json!("archives_prepared"), json!("qualification")),
        ("/error", json!("failed"), Value::Null),
        (
            "/harness_status",
            json!("completed_unqualified"),
            json!("completed_qualified"),
        ),
        (
            "/harness_status",
            json!("failed"),
            json!("completed_qualified"),
        ),
    ] {
        fixture.set(pointer, wrong);
        if fixture.derive().derived(AGGREGATE) {
            admitted.push(pointer);
        }
        fixture.set(pointer, original);
    }
    assert!(
        admitted.is_empty(),
        "accepted invalid release states: {admitted:?}"
    );
}

#[test]
fn test_retained_aggregate_must_match_current_evidence() {
    let mut fixture = Fixture::new();
    fixture.qualify();
    let mut block = fixture.provenance["qualification"].clone();
    for entry in block["predicates"].as_array_mut().expect("predicates") {
        if entry["id"] == json!(ARCHIVES) {
            entry["derived"] = json!(false);
            entry["reason"] = json!("edited by hand");
        }
    }
    fixture.set("/qualification", block);
    assert_refused(&fixture, AGGREGATE);

    let mut fixture = Fixture::new();
    fixture.qualify();
    fixture.set("/qualification/package_first_qualified", json!(false));
    assert_refused(&fixture, AGGREGATE);

    // Change both retained copies together to exercise the verdict itself,
    // independently of the check that the two copies agree.
    let mut fixture = Fixture::new();
    fixture.qualify();
    let path = fixture.path(QUALIFICATION_FILE);
    let valid: Qualification = read_json_from(&path);
    let mut admitted = Vec::new();
    let mut probe = |name: &'static str, edit: fn(&mut Qualification)| {
        let mut altered = valid.clone();
        edit(&mut altered);
        let block = serde_json::to_value(&altered).unwrap();
        write_json(&path, &block);
        fixture.set("/qualification", block);
        let current = fixture.derive();
        if current.derived(AGGREGATE)
            || current.package_first_qualified
            || valid.agrees_with(&altered)
            || altered.agrees_with(&valid)
        {
            admitted.push(name);
        }
    };
    probe("schema", |q| q.schema_version += 1);
    probe("kind", |q| q.kind = "unrelated".into());
    probe("authority", |q| {
        q.release_graph_authority = "other.toml".into()
    });
    probe("missing aggregate", |q| {
        q.predicates.retain(|p| p.id != AGGREGATE)
    });
    probe("contradictory aggregate", |q| {
        let row = q.predicates.iter_mut().find(|p| p.id == AGGREGATE).unwrap();
        row.derived = false;
        row.reason = Some("refused".into());
    });
    probe("duplicate", |q| {
        let row = q.predicates.first().unwrap().clone();
        q.predicates.push(row);
    });
    probe("unexpected", |q| {
        let mut row = q.predicates.first().unwrap().clone();
        row.id = "other".into();
        q.predicates.push(row);
    });
    probe("contradictory reason", |q| {
        q.predicates.first_mut().unwrap().reason = Some("refused".into());
    });

    let valid_block = serde_json::to_value(&valid).unwrap();
    fixture.set("/qualification", valid_block.clone());
    if fixture.derive().derived(AGGREGATE) {
        admitted.push("different standalone copy");
    }
    fs::remove_file(&path).unwrap();
    if fixture.derive().derived(AGGREGATE) {
        admitted.push("missing standalone copy");
    }
    write_json(&path, &valid_block);
    fixture
        .provenance
        .as_object_mut()
        .unwrap()
        .remove("qualification");
    fixture.set("/package_first_qualified", json!(false));
    if fixture.derive().derived(AGGREGATE) {
        admitted.push("missing provenance block");
    }
    fs::remove_file(&path).unwrap();
    assert!(fixture.derive().package_first_qualified);
    assert!(
        admitted.is_empty(),
        "accepted malformed verdicts: {admitted:?}"
    );
}

#[test]
fn test_changed_recorded_artifact_refuses_aggregate() {
    let mut accepted = Vec::new();
    for pointer in [
        "/install_lock_artifacts",
        "/install_build_artifacts",
        "/starter_resolution_artifacts",
        "/starter_journal_artifacts",
    ] {
        let mut fixture = Fixture::new();
        fixture.qualify();
        let inventory = parr(&fixture.provenance, pointer).unwrap().to_vec();
        let mut duplicate = inventory.clone();
        duplicate[1] = duplicate[0].clone();
        let mut foreign = inventory.clone();
        foreign[1] = fixture.artifact("source.tar");
        let mut extra = inventory.clone();
        extra.push(fixture.artifact("source.tar"));
        for (kind, records) in [
            ("empty", Vec::new()),
            ("missing", inventory[1..].to_vec()),
            ("duplicate", duplicate),
            ("wrong path", foreign),
            ("extra", extra),
        ] {
            fixture.set(pointer, Value::Array(records));
            let qualification = fixture.derive();
            if qualification.derived(AGGREGATE) {
                accepted.push((pointer, kind));
            } else {
                assert!(!qualification.package_first_qualified);
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted bad inventories: {accepted:?}"
    );

    let mut fixture = Fixture::new();
    fixture.qualify();
    fixture.set("/install_lock_artifacts/0/sha256", json!("6".repeat(64)));
    assert_refused(&fixture, AGGREGATE);
}

#[test]
fn test_verify_lock_rows_refuses_unpinned_dependencies() {
    let expected = BTreeMap::from([("demo-dep".to_owned(), "a".repeat(64))]);
    let good = format!(
        "version = 4\n\n[[package]]\nname = \"demo-cli\"\nversion = \"0.10.0\"\n\n[[package]]\nname = \"demo-dep\"\nversion = \"0.10.0\"\nsource = \"{INDEX}\"\nchecksum = \"{}\"\n",
        "a".repeat(64)
    );
    let unused = BTreeSet::from(["demo-runtime"]);
    let verify = |lock: &str, allowed: &BTreeSet<&str>| {
        verify_lock_rows(
            lock, "demo-cli", VERSION, VERSION, INDEX, &expected, allowed,
        )
    };
    verify(&good, &unused).expect("valid rows without unused patches");
    let row = "\n[[patch.unused]]\nname = \"demo-runtime\"\nversion = \"0.10.0\"\n";
    let recorded = format!("{good}{row}");
    verify(&recorded, &unused).expect("exact unused starter-only entry");
    assert!(
        verify(&recorded, &BTreeSet::new()).is_err(),
        "starter patch"
    );
    let missing = BTreeSet::from(["demo-runtime", "another"]);
    assert!(verify(&recorded, &missing).is_err(), "partial unused set");
    for broken in [
        format!("{good}\n[patch]\n"),
        format!("{good}\n[patch.crates-io]\nother = {{ path = \"local\" }}\n"),
        format!("{recorded}path = \"local\"\n"),
        format!("{recorded}source = \"{INDEX}\"\n"),
        format!("{recorded}{row}"),
        recorded.replace("demo-runtime", "demo-cli"),
        recorded.replace("demo-runtime", "demo-dep"),
        recorded.replace("demo-runtime", "unlisted"),
        format!("{good}{}", row.replace(VERSION, "0.11.0")),
        good.replace(
            INDEX,
            "registry+https://github.com/rust-lang/crates.io-index",
        ),
        good.replace(&"a".repeat(64), &"b".repeat(64)),
        good.replace(
            "name = \"demo-cli\"\nversion = \"0.10.0\"",
            "name = \"demo-cli\"\nversion = \"0.10.0\"\nsource = \"path\"",
        ),
        format!("{good}\n[[package]]\nname = \"local\"\nversion = \"1.0.0\"\n"),
        good.replace("version = 4", "version = 3"),
    ] {
        assert!(verify(&broken, &unused).is_err(), "accepted {broken}");
    }
}

#[test]
fn test_starter_manifest_isolation_rejects_checkout_edges() {
    let ordered = graph();
    let good = "[package]\nname = \"calc\"\nversion = \"0.1.0\"\n\n[dependencies]\ndemo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }\n";
    starter_manifest_is_isolated(good, &ordered, VERSION).expect("isolated manifest");
    let generated = format!("{good}\n[dev-dependencies]\ninsta = \"1.40\"\n\n[workspace]\n");
    starter_manifest_is_isolated(&generated, &ordered, VERSION).expect("generated starter");
    for broken in [
        good.replace(
            "demo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }",
            "demo-dep = { path = \"../demo-dep\" }",
        ),
        good.replace(
            "demo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }",
            "demo-dep = { version = \"0.10.0\" }",
        ),
        good.replace(
            "demo-dep = { version = \"=0.10.0\", registry = \"adze-local\" }",
            "demo-dep = { workspace = true }",
        ),
        format!("{good}\n[patch.crates-io]\ndemo-dep = {{ path = \"../demo-dep\" }}\n"),
        good.replace("=0.10.0", "=0.11.0"),
        format!("{generated}members = [\"other\"]\n"),
        format!("{good}\n[dev-dependencies]\ndemo-dep = \"0.10.0\"\n"),
        format!(
            "{good}\n[dev-dependencies]\ninsta = {{ git = \"https://example.invalid/repo\" }}\n"
        ),
        format!("{good}\n[dev-dependencies]\ninsta = \"../checkout\"\n"),
        good.replace("[package]", "[package]\nworkspace = \"..\""),
    ] {
        assert!(
            starter_manifest_is_isolated(&broken, &ordered, VERSION).is_err(),
            "accepted {broken}"
        );
    }
}
