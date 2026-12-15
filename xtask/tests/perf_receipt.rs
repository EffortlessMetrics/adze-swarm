//! Offline command contract only. These tiny Cargo packages and their
//! synthetic timings live in a tempdir and supply no performance evidence.
use std::{fs, path::Path, process::Command};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const TEST: &str = "benchmarks/tests/verify_fixture_parsing.rs";
const ID: &str = "verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar";

fn run(root: &Path, program: &str, args: &[&str], error: Option<&str>) {
    let out = Command::new(program)
        .args(args)
        .current_dir(root)
        .env("CARGO_NET_OFFLINE", "true")
        .env_remove("CARGO_BUILD_TARGET")
        .env("CARGO_TARGET_DIR", root.join("separate target"))
        .env(
            "CLI_MARKER",
            if program == "cargo" { "stale" } else { "built" },
        )
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        error.is_none(),
        "{program} {args:?}: {out:?}"
    );
    if let Some(needle) = error {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(needle), "expected {needle:?} in {stderr}");
    }
}

fn setup() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in [
        "cli/src",
        "benchmarks/tests",
        "benchmarks/src/bin",
        "benchmarks/fixtures/arithmetic",
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver='3'\nmembers=['cli','benchmarks']\n",
    )
    .unwrap();
    fs::write(
        root.join("cli/Cargo.toml"),
        "[package]\nname='adze-cli'\nversion='0.10.0'\nedition='2024'\n\
         [[bin]]\nname='adze'\npath='src/main.rs'\n",
    )
    .unwrap();
    fs::write(
        root.join("cli/src/main.rs"),
        r#"
        fn main() {
            assert_eq!(std::env::args().nth(1).as_deref(), Some("--version"));
            std::fs::write("chosen", env!("CLI_MARKER")).unwrap();
            println!("adze {}", env!("CARGO_PKG_VERSION"));
        }
    "#,
    )
    .unwrap();
    fs::write(
        root.join("benchmarks/Cargo.toml"),
        "[package]\nname='adze-benchmarks'\nversion='0.10.0'\nedition='2024'\n",
    )
    .unwrap();
    fs::write(
        root.join("benchmarks/src/bin/perf_runner.rs"),
        r#"
        fn main() { print!("{}", std::fs::read_to_string("cases.json").unwrap()); }
    "#,
    )
    .unwrap();
    let mut facts = String::new();
    let mut cases = vec![];
    for (name, pairs, value) in [
        ("small", 25, -22749),
        ("medium", 100, -1363499),
        ("large", 250, -21021249),
    ] {
        let fixture = format!("arithmetic/{name}.expr");
        let path = format!("benchmarks/fixtures/{fixture}");
        let bytes = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(&path)).unwrap();
        fs::write(root.join(&path), &bytes).unwrap();
        let digest = format!("{:x}", Sha256::digest(&bytes));
        facts.push_str(&format!(
            "{fixture}: {} bytes, sha256={digest}, {pairs} ordered products, value={value}\n",
            bytes.len()
        ));
        for surface in [
            "parse",
            "parse_document",
            "typed_ast_projection",
            "json_projection",
        ] {
            cases.push(json!({
                "surface": surface, "fixture": fixture,
                "fixture_bytes": bytes.len(), "fixture_sha256": digest,
                "oracle": "synthetic fixture only",
                "timing": {
                    "warmup": 0, "samples": 1,
                    "min_ns": 1, "mean_ns": 1, "median_ns": 1, "max_ns": 1,
                }
            }));
        }
    }
    fs::write(
        root.join(TEST),
        format!("#[test] fn {ID}() {{ eprint!({facts:?}); }}"),
    )
    .unwrap();
    let runner = json!({
        "schema": 1, "kind": "adze-perf-runner",
        "grammar": "arithmetic (adze-example, pure-rust)", "cases": cases
    });
    fs::write(root.join("cases.json"), runner.to_string()).unwrap();
    // The stale binary reports the same version. A version-only check would miss it.
    run(
        root,
        "cargo",
        &[
            "build",
            "--release",
            "--offline",
            "--target-dir",
            "target",
            "--bin",
            "adze",
        ],
        None,
    );
    run(root, "git", &["init", "-q"], None);
    run(
        root,
        "git",
        &[
            "add",
            "Cargo.toml",
            "Cargo.lock",
            "cases.json",
            "cli",
            "benchmarks",
        ],
        None,
    );
    run(
        root,
        "git",
        &[
            "-c",
            "user.name=Perf fixture",
            "-c",
            "user.email=fixture@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture",
        ],
        None,
    );
    tmp
}

fn smoke(root: &Path, error: Option<&str>) {
    run(
        root,
        env!("CARGO_BIN_EXE_xtask"),
        &[
            "perf-receipt",
            "--run",
            "--iterations",
            "1",
            "--warmup",
            "0",
            "--runner-class",
            "synthetic-fixture",
            "--output",
            "out.json",
        ],
        error,
    );
    assert_eq!(root.join("out.json").exists(), error.is_none());
}

#[test]
fn measures_the_cargo_artifact_even_with_an_old_same_version_binary() {
    let tmp = setup();
    let root = tmp.path();
    smoke(root, None);
    assert_eq!(fs::read_to_string(root.join("chosen")).unwrap(), "built");
    let result: Value = serde_json::from_slice(&fs::read(root.join("out.json")).unwrap()).unwrap();
    assert_eq!(result["source"]["tracked_dirty"], false);
    assert_eq!(result["oracle_facts"].as_array().unwrap().len(), 3);
    assert_eq!(result["cases"].as_array().unwrap().len(), 13);
    let binary = root
        .join("separate target/release")
        .join(format!("adze{}", std::env::consts::EXE_SUFFIX));
    let digest = format!("{:x}", Sha256::digest(fs::read(binary).unwrap()));
    assert_eq!(result["cases"][12]["cli_sha256"], digest);
    assert_eq!(result["cases"][12]["cargo_fresh"], false);
    smoke(root, None);
    let replay: Value = serde_json::from_slice(&fs::read(root.join("out.json")).unwrap()).unwrap();
    assert_eq!(replay["cases"][12]["cargo_fresh"], true);
    assert_eq!(replay["cases"][12]["cli_sha256"], digest);
}

#[test]
fn zero_selected_or_incomplete_oracle_cannot_authorize_timing() {
    let tmp = setup();
    let root = tmp.path();
    fs::write(root.join(TEST), "#[test] fn different() {}").unwrap();
    smoke(root, Some("oracle"));
    fs::write(root.join(TEST), format!("#[test] fn {ID}() {{}}")).unwrap();
    smoke(root, Some("oracle"));
    assert!(!root.join("chosen").exists());
}

#[test]
fn runner_must_cover_each_fixture_and_surface_once() {
    let tmp = setup();
    let root = tmp.path();
    let path = root.join("cases.json");
    let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut broken = original.clone();
    broken["cases"][1] = broken["cases"][0].clone();
    fs::write(&path, broken.to_string()).unwrap();
    smoke(root, Some("case"));
    for (field, value) in [
        ("/fixture_sha256", json!("wrong")),
        ("/timing/samples", json!(0)),
        ("/timing/median_ns", json!(3)),
    ] {
        let mut broken = original.clone();
        *broken["cases"][1].pointer_mut(field).unwrap() = value;
        fs::write(&path, broken.to_string()).unwrap();
        smoke(root, Some("case"));
    }
    let mut broken = original;
    broken["cases"].as_array_mut().unwrap().pop();
    fs::write(&path, broken.to_string()).unwrap();
    smoke(root, Some("missing perf_runner cases"));
    assert!(!root.join("chosen").exists());
}

#[test]
fn git_status_failure_cannot_attest_to_a_clean_checkout() {
    let tmp = setup();
    let root = tmp.path();
    fs::write(root.join(".git/index"), "invalid synthetic index").unwrap();
    smoke(root, Some("status"));
    assert!(!root.join("chosen").exists());
}

#[test]
fn refuses_a_wrong_cli_version_and_source_drift() {
    let tmp = setup();
    let root = tmp.path();
    let main = root.join("cli/src/main.rs");
    fs::write(&main, r#"fn main() { println!("adze 0.9.0"); }"#).unwrap();
    smoke(root, Some("must report adze 0.10.0"));
    fs::write(
        &main,
        r#"
        fn main() {
            std::fs::write("cases.json", "changed during measurement").unwrap();
            println!("adze 0.10.0");
        }
    "#,
    )
    .unwrap();
    smoke(root, Some("source identity changed"));
}
