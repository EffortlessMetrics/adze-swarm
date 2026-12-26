//! Synthetic two-crate reports for the real packet CLI. These tests do
//! not install a CLI or stand in for a native qualification.
use super::*;

const BASE: &str = "docs/release/linux/adze-release-evidence";
const EXPORT: &str = "docs/release/linux/receipt.json";
const WRAPPER: &str = "docs/release/linux.json";
const AUTHORITY: &str = "policy/release-graph.toml";
const VERSION: &str = "0.10.0";
const TARGET: &str = "x86_64-unknown-linux-gnu";
const REGISTRY: &str = "sparse+http://127.0.0.1:4957/verified/index/";
const TESTS: &str = concat!(
    "running 3 tests\n",
    "test test_generated_parser_respects_precedence ... ok\n",
    "test test_parse_document_exposes_recovered_document ... ok\n",
    "test test_bad_input_reports_diagnostics ... ok\n",
    "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
);
const VALID: &str = "Add(Number(1), (), Mul(Number(2), (), Number(3)))";
const INVALID: &str = concat!(
    "unexpected token \"@\", expected one of: number at 1:5 (bytes 4..5)\n1 + @\n    ^\n",
    "unexpected end of input, expected one of: number at 1:6 (bytes 5..5)\n1 + @\n     ^"
);

fn hash(bytes: &str) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes.as_bytes()))
}

fn entry(path: &str, content: &str) -> Value {
    json!({"path":path, "bytes":content.len(), "sha256":hash(content)})
}

fn reports(root: &Path) {
    reports_for_index(root, REGISTRY);
}

// The older producer keeps the token diagnostic in its summary, even if
// Cargo and the EOF diagnostic are in the journal. The quiet producer
// requires the entire pair. Exercise the plan advertised by this binary.
fn rejection() -> (Vec<&'static str>, &'static str, String) {
    let result = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "verify-local-release-install",
            "--version",
            VERSION,
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let plan = String::from_utf8(result.stdout).unwrap();
    let mut argv = vec!["cargo", "run"];
    let (summary, output) = match plan.lines().find(|line| line.contains("1 + @")) {
        Some(r#"  cargo run --example parse -- "1 + @""#) => (
            INVALID.split_once("\nunexpected end").unwrap().0,
            format!("    Finished dev profile\n{INVALID}\nerror: process exited with status 1\n"),
        ),
        Some(r#"  cargo run --quiet --example parse -- "1 + @""#) => {
            argv.push("--quiet");
            (INVALID, format!("{INVALID}\n"))
        }
        other => panic!("unknown rejection plan {other:?}"),
    };
    argv.extend(["--example", "parse", "--", "1 + @"]);
    (argv, summary, output.replace('\n', "\r\n"))
}

fn reports_for_index(root: &Path, index: &str) {
    let (argv, summary, stderr) = rejection();
    let cli = "adze-cli";
    fs::create_dir(root.join("cli")).unwrap();
    fs::write(
        root.join("cli/Cargo.toml"),
        "[package]\nname='adze-cli'\nversion='0.10.0'\n",
    )
    .unwrap();
    fs::write(
        root.join(AUTHORITY),
        "ordered_crates=['fixture','adze-cli']\n",
    )
    .unwrap();
    fs::write(
        root.join("policy/package-boundary.toml"),
        "[[package]]\nname='fixture'\npath='.'\n[[package]]\nname='adze-cli'\npath='cli'\n",
    )
    .unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "include CLI in release graph"]);
    let commit = git(root, &["rev-parse", "HEAD"]);
    let tree = git(root, &["rev-parse", "HEAD^{tree}"]);
    let source = json!({"source_commit":commit,"source_tree":tree,"selected_version":VERSION});
    let write = |path: &str, content: &str| {
        let file = root.join(BASE).join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        entry(path, content)
    };
    let rows = [
        "clean_source_and_release_graph",
        "original_and_served_archives",
        "locked_dependency_resolution",
        "journaled_cargo_install",
        "compiler_image_matches_installed",
        "installed_cli_and_starter_execution",
        "aggregate_receipt_derived",
    ]
    .map(|id| json!({"id":id,"derived":true,"evidence":["retained"]}));
    let verdict = json!({"schema_version":1,"kind":"local-release-qualification",
        "selected_version":VERSION,"release_graph_authority":AUTHORITY,
        "package_first_qualified":true,"predicates":rows});
    write("qualification.json", &verdict.to_string());
    let packages = ["fixture", cli];
    let checksum = |name: &str| hash(&format!("{name} served"));
    let archives = packages.map(|name| json!({"name":name,"version":VERSION,
        "state":"indexed_from_served_manifest","cargo_metadata_exit_code":0,
        "original":entry(&format!("original/{name}-{VERSION}.crate"),&format!("{name} original")),
        "served":entry(&format!("registry/crates/{name}/{VERSION}/download"),&format!("{name} served")),
        "sparse_index":entry(&format!("registry/index/{}/{name}",if name==cli {"ad/ze"} else {"fi/xt"}),name)}));
    let installed = json!({"size_bytes":5,"sha256":hash("image")});
    let retained = entry("install/compiler-image.bin", "image");
    let verified = json!({
        "source":source, "installed":installed, "retained":retained,
        "intent_sha256":hash("install intent"),"stdout_sha256":hash("compiler output"),
        "compiler_units":2, "matching_deps_image":"/scratch/release/deps/adze-0123456789abcdef",
        "binary_artifact":{
            "reason":"compiler-artifact", "fresh":false,
            "package_id":format!("{index}#{cli}@{VERSION}"),
            "target":{"kind":["bin"],"crate_types":["bin"],"name":"adze"},
            "profile":{"test":false}, "executable":"/scratch/release/adze",
            "filenames":["/scratch/release/adze"]
        },
        "tracking":{"target":TARGET,"rustc":format!("rustc 1.95.0\nhost: {TARGET}\nrelease: 1.95.0\n"),
            "bins":["adze"],"version_req":format!("={VERSION}"),"profile":"release"},
        "installed_package":format!("{cli} {VERSION} ({index})"),"locked_metadata_sha256":hash("metadata"),
        "verified_package_archives":{"fixture":checksum("fixture"),"adze-cli":checksum(cli)}
    });
    let lock = json!({"source":source,"intent_sha256":hash("lock intent"),"root":cli,"version":VERSION,"registry":index,
        "original_lock_sha256":hash("original"),"served_lock_sha256":hash("served"),
        "external_root_archive_sha256":checksum(cli),"dependency_checksums":{"fixture":checksum("fixture")},
        "locked_metadata_sha256":hash("metadata")});
    let starter = json!({"source":source,"registry":index,"installed_cli":cli,
        "intent_sha256":hash("starter intent"),"metadata_sha256":hash("starter metadata"),
        "lock_sha256":hash("starter lock"),"manifest_sha256":hash("manifest"),
        "verified_package_archives":{"fixture":checksum("fixture")}});
    let report = json!({
        "schema_version":"3", "kind":"local-release-archive-preparation",
        "harness_status":"completed_qualified","stage":"qualification","error":null,
        "package_first_qualified":true,"qualification":verdict,"archive_preparation_complete":true,
        "selected_version":VERSION, "release_graph_authority":AUTHORITY,"ordered_crates":packages,
        "source":{"commit":commit,"tree":tree,"clean_tracked_and_untracked":true,
            "checked_after_packaging":true,"gitlinks_outside_selected_packages":true},
        "archives":archives, "verified_install_index":index,
        "installed_image_observation":{"requested_package":cli,"requested_version":VERSION,
            "install_root_relative_path":"bin/adze",
            "matched_after_init_exit_zero":true,"observed_image":installed},
        "install_lock_artifacts":[entry("install-lock/original.Cargo.lock","original"),
            entry("install-lock/served.Cargo.lock","served"),entry("install-lock/metadata.json","metadata"),
            entry("install-lock/commands/00000001/intent.json","lock intent"),
            entry("install-lock/commands/00000001/stdout.bin","metadata"),
            write("install-lock/verified.json",&lock.to_string())],
        "install_build_artifacts":[retained, write("install/verified-build.json",&verified.to_string()),
            entry("install/commands/00000001/intent.json","install intent"),
            entry("install/commands/00000001/stdout.bin","compiler output")],
        "starter_resolution_artifacts":[
            write("starter-resolution/verified.json",&starter.to_string()),
            entry("starter-resolution/commands/00000001/intent.json","starter intent"),
            entry("starter-resolution/commands/00000001/stdout.bin","starter metadata"),
            entry("starter-inputs/effective-Cargo.toml","manifest"),
            entry(&format!("starter-inputs/lock-{}.lock",hash("starter lock")),"starter lock")],
        "starter_journal_artifacts":[write("commands/00000001/stdout.bin",TESTS),
            write("commands/00000002/stdout.bin",&format!("{VALID}\n")),
            entry("commands/00000003/stdout.bin",""),
            write("commands/00000003/stderr.bin",&stderr)],
    });
    write("archive-provenance.json", &report.to_string());
    let crates: Vec<_> = packages
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({
        "name":name,"version":VERSION,"publish_order":i+1,"checksum":checksum(name)})
        })
        .collect();
    let export = json!({
        "schema_version":"3","kind":"local-registry-package-first","claim_boundary":"fixture",
        "source_commit":commit,"artifact_directory":"never-follow-this","archive_provenance":"archive-provenance.json",
        "package_first_qualified":true,"qualification":verdict, "crates":crates,
        "target":TARGET,"version":VERSION,"rust_version":"rustc 1.95.0",
        "authority":AUTHORITY,"registry":"adze-local","starter_project":"never-follow-this",
        "commands":[
            {"name":"starter-cargo-test","argv":["cargo","test"],"exit_code":0,"success":true,"stdout_excerpt":format!("{}…",&TESTS[..240])},
            {"name":"starter-parse-valid","argv":["cargo","run","--example","parse","--","1 + 2 * 3"],"exit_code":0,"success":true,"stdout_excerpt":VALID},
            {"name":"starter-parse-invalid","argv":argv,"exit_code":1,"success":false,"stderr_excerpt":summary},
        ]
    });
    fs::write(root.join(EXPORT), export.to_string()).unwrap();
    let wrapper = json!({"name":"Installed starter", "kind":"journey",
        "command":"cargo xtask verify-local-release-install --version 0.10.0",
        "exit_code":0, "executed_counts":{"passed":3}, "source_commit":commit,
        "timestamp_utc":git(root, &["log","-1","--format=%cI"]), "artifact":EXPORT});
    fs::write(root.join(WRAPPER), wrapper.to_string()).unwrap();
    git(root, &["add", "-f", "docs/release"]);
}

fn run(root: &Path, check: bool, reason: Option<&str>) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_xtask"));
    cmd.current_dir(root).args([
        "promotion-packet",
        "--source",
        "HEAD",
        "--public-target",
        "HEAD^",
        "--receipt",
        WRAPPER,
    ]);
    if check {
        cmd.arg("--check");
    } else {
        cmd.args(["--output", "docs/release"]);
    }
    let result = cmd.output().unwrap();
    assert_eq!(
        result.status.success(),
        reason.is_none(),
        "{cmd:?}: {result:?}"
    );
    if let Some(needle) = reason {
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(needle), "expected {needle:?} in {stderr:?}");
    }
}

#[test]
fn reports_install_hashes_in_both_formats_and_detects_companion_drift() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    run(root, false, None);
    run(root, true, None);
    let json = fs::read_to_string(root.join(JSON)).unwrap();
    let md = fs::read_to_string(root.join(MARKDOWN)).unwrap();
    for digest in [
        "fixture original",
        "fixture served",
        "adze-cli original",
        "adze-cli served",
        "image",
        "original",
        "served",
        "starter lock",
        "manifest",
    ] {
        assert!(json.contains(&hash(digest)) && md.contains(&hash(digest)));
    }
    assert!(md.contains("same-candidate Linux and Windows qualification"));
    let path = format!("{BASE}/archive-provenance.json");
    let file = root.join(&path);
    let original = fs::read_to_string(&file).unwrap();
    fs::write(
        &file,
        original.replace(&hash("fixture original"), &hash("another crate")),
    )
    .unwrap();
    run(root, true, Some("unstaged changes"));
    git(root, &["add", &path]);
    run(root, true, Some("committed packet differs"));
    fs::remove_file(root.join(BASE).join("qualification.json")).unwrap();
    run(root, false, Some("qualification.json"));
}

#[test]
fn rejection_summary_matches_the_producer_even_with_crlf_stderr() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    run(root, false, None);
    run(root, true, None);

    let file = root.join(EXPORT);
    let mut export: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let invalid = &mut export["commands"][2];
    // Swap the two summaries. Both are real projections, but only one
    // belongs to the command and full stderr in this fixture.
    invalid["stderr_excerpt"] = if invalid["stderr_excerpt"] == INVALID {
        json!(INVALID.split_once("\nunexpected end").unwrap().0)
    } else {
        json!(INVALID)
    };
    fs::write(file, export.to_string()).unwrap();
    git(root, &["add", EXPORT]);
    run(root, false, Some("parse results"));
    run(root, true, Some("parse results"));
}

#[test]
fn a_matching_summary_cannot_replace_the_retained_rejection() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let dir = root.join(BASE);
    let path = "commands/00000003/stderr.bin";
    let stderr = fs::read_to_string(dir.join(path)).unwrap();
    let changed = stderr.replacen("    ^", "   ^", 1);
    assert_ne!(stderr, changed);
    fs::write(dir.join(path), &changed).unwrap();
    let provenance = dir.join("archive-provenance.json");
    let mut report: Value = serde_json::from_slice(&fs::read(&provenance).unwrap()).unwrap();
    report["starter_journal_artifacts"][3] = entry(path, &changed);
    fs::write(provenance, report.to_string()).unwrap();
    git(root, &["add", BASE]);
    run(root, false, Some("starter invalid parse"));
    run(root, true, Some("starter invalid parse"));
}

#[test]
fn a_current_wrapper_cannot_relabel_a_different_installation() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let provenance = format!("{BASE}/archive-provenance.json");
    for (path, key, replacement, error) in [
        (
            EXPORT,
            "/source_commit",
            json!(git(root, &["rev-parse", "HEAD^"])),
            "receipt source",
        ),
        (
            EXPORT,
            "/package_first_qualified",
            json!(false),
            "unqualified",
        ),
        (
            EXPORT,
            "/qualification/predicates/1/derived",
            json!(false),
            "qualification",
        ),
        (
            EXPORT,
            "/crates/0/checksum",
            json!(hash("wrong")),
            "checksum",
        ),
        (
            EXPORT,
            "/target",
            json!("x86_64-pc-windows-msvc"),
            "host mismatch",
        ),
        (
            EXPORT,
            "/commands/2/stderr_excerpt",
            json!("partial"),
            "parse results",
        ),
        (
            WRAPPER,
            "/executed_counts/passed",
            json!(1),
            "starter test count",
        ),
        (
            &provenance,
            "/source/tree",
            json!("9".repeat(40)),
            "archive source",
        ),
        (
            &provenance,
            "/installed_image_observation/observed_image/sha256",
            json!(hash("other")),
            "image mismatch",
        ),
        (
            &provenance,
            "/installed_image_observation/install_root_relative_path",
            json!("bin/some-other-name"),
            "compiler record",
        ),
        (
            &provenance,
            "/archives/0/cargo_metadata_exit_code",
            json!(101),
            "metadata check",
        ),
        (
            &provenance,
            "/harness_status",
            json!("unqualified"),
            "qualification",
        ),
        (
            &provenance,
            "/install_lock_artifacts/0/sha256",
            json!(hash("other")),
            "lock mismatch",
        ),
        (
            &provenance,
            "/starter_resolution_artifacts/4/sha256",
            json!(hash("other")),
            "starter resolution",
        ),
        (
            &provenance,
            "/install_build_artifacts/3/sha256",
            json!(hash("other")),
            "compiler output",
        ),
        (
            EXPORT,
            "/commands/0/stdout_excerpt",
            json!("running 0 tests"),
            "test summary",
        ),
        (
            EXPORT,
            "/commands/1/argv/5",
            json!("9 - 2"),
            "starter command",
        ),
        (
            WRAPPER,
            "/executed_counts",
            json!({"passed":3,"ignored":1}),
            "starter test count",
        ),
        (
            EXPORT,
            "/commands/2/argv/4",
            json!("another-example"),
            "starter command",
        ),
    ] {
        let original = fs::read(root.join(path)).unwrap();
        let mut data: Value = serde_json::from_slice(&original).unwrap();
        *data.pointer_mut(key).unwrap() = replacement;
        fs::write(root.join(path), data.to_string()).unwrap();
        git(root, &["add", path]);
        run(root, false, Some(error));
        run(root, true, Some(error));
        assert!(!root.join(JSON).exists() && !root.join(MARKDOWN).exists());
        fs::write(root.join(path), original).unwrap();
        git(root, &["add", path]);
    }
    run(root, false, None);
}

#[test]
fn remote_journeys_are_labelled_as_unverified_references() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let file = root.join(WRAPPER);
    let mut wrapper: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    wrapper["artifact"] = json!(JOB);
    fs::write(file, wrapper.to_string()).unwrap();
    run(root, false, None);
    run(root, true, None);
    let json = fs::read_to_string(root.join(JSON)).unwrap();
    assert!(!json.contains("local_journeys"));
    for path in [JSON, MARKDOWN] {
        assert!(
            fs::read_to_string(root.join(path))
                .unwrap()
                .contains("not verified offline")
        );
    }
}

#[test]
fn rejects_incomplete_starter_even_when_the_new_report_digest_matches() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let provenance = root.join(BASE).join("archive-provenance.json");
    let path = "starter-resolution/verified.json";
    let file = root.join(BASE).join(path);
    let mut resolution: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    resolution["verified_package_archives"] = json!({});
    let changed = resolution.to_string();
    fs::write(file, &changed).unwrap();
    let mut record: Value = serde_json::from_slice(&fs::read(&provenance).unwrap()).unwrap();
    record["starter_resolution_artifacts"][0] = entry(path, &changed);
    fs::write(provenance, record.to_string()).unwrap();
    git(root, &["add", BASE]);
    run(root, false, Some("starter packages"));
    run(root, true, Some("starter packages"));
}

fn stage_report(root: &Path, group: &str, name: &str, bytes: &str) {
    let dir = root.join(BASE);
    let provenance = dir.join("archive-provenance.json");
    fs::write(dir.join(name), bytes).unwrap();
    let mut record: Value = serde_json::from_slice(&fs::read(&provenance).unwrap()).unwrap();
    let artifact = record[group]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["path"] == name)
        .expect("fixture retains this report");
    *artifact = entry(name, bytes);
    fs::write(provenance, record.to_string()).unwrap();
    git(root, &["add", BASE]);
}

fn stage_build(root: &Path, build: &Value) {
    stage_report(
        root,
        "install_build_artifacts",
        "install/verified-build.json",
        &build.to_string(),
    );
}

#[test]
fn refuses_duplicate_package_checksums_before_json_can_discard_one() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    run(root, false, None);
    for (group, name) in [
        (
            "starter_resolution_artifacts",
            "starter-resolution/verified.json",
        ),
        ("install_build_artifacts", "install/verified-build.json"),
        ("install_lock_artifacts", "install-lock/verified.json"),
    ] {
        let original = fs::read_to_string(root.join(BASE).join(name)).unwrap();
        let key = r#""fixture":"#;
        assert_eq!(original.matches(key).count(), 1);
        // Use the escaped spelling of the same key, then the valid value.
        let conflicting = format!(r#""\u0066ixture":"{}",{key}"#, hash("other"));
        let changed = original.replace(key, &conflicting);
        stage_report(root, group, name, &changed);
        for check in [false, true] {
            run(root, check, Some("duplicate package checksum"));
        }
        stage_report(root, group, name, &original);
        run(root, true, None);
    }
}

#[test]
fn refuses_an_unqualified_rust_release_even_when_both_reports_agree() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let export = root.join(EXPORT);
    let file = root.join(BASE).join("install/verified-build.json");
    let mut build: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let mut receipt: Value = serde_json::from_slice(&fs::read(&export).unwrap()).unwrap();
    receipt["rust_version"] = json!("rustc 1.94.0");
    fs::write(export, receipt.to_string()).unwrap();
    git(root, &["add", EXPORT]);
    build["tracking"]["rustc"] = json!(format!("rustc 1.94.0\nhost: {TARGET}\nrelease: 1.94.0\n"));
    stage_build(root, &build);
    for check in [false, true] {
        run(root, check, Some("compiler record"));
    }
}

#[test]
fn refuses_a_different_dependency_image_even_with_a_fresh_digest() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let file = root.join(BASE).join("install/verified-build.json");
    let original: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    for path in [
        "/other/release/deps/adze-0123456789abcdef",
        "/scratch/release/deps/other-0123456789abcdef",
        "/scratch/release/adze-0123456789abcdef",
        "/scratch/release/deps/adze-0123456789abcde",
        "/scratch/release/deps/adze-0123456789abcdef.exe",
        "/scratch/release/deps/adze-0123456789abcdeg",
        "scratch/release/deps/adze-0123456789abcdef",
    ] {
        let mut changed = original.clone();
        changed["matching_deps_image"] = json!(path);
        stage_build(root, &changed);
        for check in [false, true] {
            run(root, check, Some("dependency image"));
        }
    }
    stage_build(root, &original);
    run(root, false, None);
    run(root, true, None);
}

#[test]
fn rejects_a_different_registry_even_when_the_reports_agree() {
    for index in [
        "sparse+https://registry.example.invalid/verified/index/",
        "sparse+http://127.0.0.1:4957/index/",
        "sparse+http://127.0.0.1:0/verified/index/",
        "sparse+http://127.0.0.1:65536/verified/index/",
        "",
    ] {
        let temp = repository();
        reports_for_index(temp.path(), index);
        for check in [false, true] {
            run(temp.path(), check, Some("verified loopback index"));
        }
    }
}

#[test]
fn rejects_contradictory_compiler_records_even_with_a_fresh_digest() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    let path = root.join(BASE).join("install/verified-build.json");
    let original: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    for (key, replacement) in [
        ("/compiler_units", json!(0)),
        ("/compiler_units", json!(1)),
        ("/binary_artifact/reason", json!("compiler-message")),
        ("/binary_artifact/fresh", json!(true)),
        (
            "/binary_artifact/package_id",
            json!(format!("{REGISTRY}#fixture@{VERSION}")),
        ),
        ("/binary_artifact/target/kind", json!(["example"])),
        ("/binary_artifact/target/crate_types", json!(["lib"])),
        ("/binary_artifact/target/name", json!("another")),
        ("/binary_artifact/profile/test", json!(true)),
        ("/binary_artifact/filenames", json!([])),
        ("/tracking/bins", json!([])),
        ("/tracking/bins", json!(["adze", "other"])),
        ("/tracking/version_req", json!("=0.9.0")),
        ("/tracking/profile", json!("debug")),
        (
            "/tracking/rustc",
            json!(format!(
                "rustc 1.95.0\nhost: {TARGET}\nhost: other\nrelease: 1.95.0"
            )),
        ),
        (
            "/tracking/rustc",
            json!(format!("rustc 1.95.0\nhost: {TARGET}\nrelease: 1.94.0")),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(key).unwrap() = replacement;
        stage_build(root, &changed);
        for check in [false, true] {
            run(root, check, Some("compiler record"));
        }
    }
    for path in [
        "/scratch/debug/adze",
        "/scratch/release/other",
        "/scratch/release/adze.exe",
        "scratch/release/adze",
    ] {
        let mut changed = original.clone();
        changed["binary_artifact"]["executable"] = json!(path);
        changed["binary_artifact"]["filenames"] = json!([path]);
        stage_build(root, &changed);
        run(root, false, Some("compiler record"));
        run(root, true, Some("compiler record"));
    }
    stage_build(root, &original);
    run(root, false, None);
    run(root, true, None);
}

#[test]
fn reads_executable_name_for_the_reported_host_instead_of_the_packet_host() {
    let temp = repository();
    let root = temp.path();
    reports(root);
    // Synthetic report only. A packet can be assembled away from the native runner.
    let target = "x86_64-pc-windows-msvc";
    let executable = r"C:\scratch\release\adze.exe";
    let provenance = root.join(BASE).join("archive-provenance.json");
    let mut report: Value = serde_json::from_slice(&fs::read(&provenance).unwrap()).unwrap();
    report["installed_image_observation"]["install_root_relative_path"] = json!("bin/adze.exe");
    fs::write(provenance, report.to_string()).unwrap();
    let file = root.join(EXPORT);
    fs::write(
        &file,
        fs::read_to_string(&file).unwrap().replace(TARGET, target),
    )
    .unwrap();
    git(root, &["add", EXPORT]);
    let path = root.join(BASE).join("install/verified-build.json");
    let mut build: Value =
        serde_json::from_str(&fs::read_to_string(path).unwrap().replace(TARGET, target)).unwrap();
    build["tracking"]["bins"] = json!(["adze.exe"]);
    build["binary_artifact"]["executable"] = json!(executable);
    build["binary_artifact"]["filenames"] = json!([executable]);
    build["matching_deps_image"] = json!(r"\\?\C:\scratch\release\deps\adze-0123456789abcdef.exe");
    stage_build(root, &build);
    run(root, false, None);
    run(root, true, None);
    let mut other = build.clone();
    for image in [
        r"D:\scratch\release\deps\adze-0123456789abcdef.exe",
        r"\\?\C:\scratch\release\deps/adze-0123456789abcdef.exe",
    ] {
        other["matching_deps_image"] = json!(image);
        stage_build(root, &other);
        run(root, false, Some("dependency image"));
        run(root, true, Some("dependency image"));
    }
    // Compare the release directory as Windows would, even on a Unix packet
    // host. An ordinary path can lose a trailing dot or space. A candidate
    // must also leave one UTF-16 code unit for the NUL below MAX_PATH.
    let mut compare = |dir: &str, canonical: &str, expected: Option<&str>| {
        let executable = format!(r"{dir}\release\adze.exe");
        let image = format!(r"{canonical}\release\deps\adze-0123456789abcdef.exe");
        other["binary_artifact"]["executable"] = json!(executable);
        other["binary_artifact"]["filenames"] = json!([executable]);
        other["matching_deps_image"] = json!(image);
        stage_build(root, &other);
        for check in [false, true] {
            run(root, check, expected);
        }
    };
    for dir in [r"C:\scratch.", r"C:\scratch ", r"C:\scratch.\sub"] {
        compare(dir, &format!(r"\\?\{dir}"), Some("dependency image"));
    }
    let long = format!(r"C:\{}\{}", "🦀".repeat(60), "x".repeat(128));
    assert_eq!(format!(r"{long}\release").encode_utf16().count(), 260);
    compare(&long, &format!(r"\\?\{long}"), Some("dependency image"));
    let short = long.strip_suffix('x').unwrap();
    compare(short, &format!(r"\\?\{short}"), None);
    compare(r"\\host\share\dir", r"\\?\UNC\host\share\dir", None);
    compare(r"\\?\C:\scratch.", r"\\?\C:\scratch.", None);
    compare(r"\\?\C:\scratch", r"C:\scratch", Some("dependency image"));
    compare(
        r"\\?\C:/scratch",
        r"\\?\C:\scratch",
        Some("compiler record"),
    );
    compare(r"C:/scratch", r"\\?\C:\scratch", None);
    build["tracking"]["bins"] = json!(["adze"]);
    stage_build(root, &build);
    run(root, false, Some("compiler record"));
    run(root, true, Some("compiler record"));
}
