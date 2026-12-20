//! Offline command contract only. These tiny Cargo packages and their
//! synthetic timings live in a tempdir and supply no performance evidence.
use std::{fs, path::Path, process::Command};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const TEST: &str = "benchmarks/tests/verify_fixture_parsing.rs";
const ID: &str = "verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar";

fn run(root: &Path, program: &str, args: &[&str], error: Option<&str>) {
    // The seed and the measured CLI share a package name and version. Give
    // each its own intermediates too, including under an outer build.build-dir.
    let seed = program == "cargo";
    let target = root.join(if seed { "target" } else { "separate target" });
    let out = Command::new(program)
        .args(args)
        .current_dir(root)
        .env("CARGO_NET_OFFLINE", "true")
        .env_remove("CARGO_BUILD_TARGET")
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target)
        .env("CLI_MARKER", if seed { "stale" } else { "built" })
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
                "oracle": "parse ok; parse_document ok; zero diagnostics; typed AST ok; JSON schema+tree present",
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
        &["build", "--release", "--offline", "--bin", "adze"],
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

fn request(root: &Path, output: &str, extra: &[&str], error: Option<&str>) {
    let mut args = vec![
        "perf-receipt",
        "--run",
        "--iterations",
        "1",
        "--warmup",
        "0",
        "--output",
        output,
    ];
    args.extend_from_slice(extra);
    run(root, env!("CARGO_BIN_EXE_xtask"), &args, error);
}

fn smoke(root: &Path, error: Option<&str>) {
    request(
        root,
        "out.json",
        &["--runner-class", "synthetic-fixture"],
        error,
    );
    assert_eq!(root.join("out.json").exists(), error.is_none());
}

#[test]
fn caller_build_directory_is_not_used_by_smoke_fixtures() {
    // Give only this child a path Cargo cannot use. The existing end-to-end
    // test must still see the seeded, newly built and reused executables.
    let caller = tempfile::tempdir().unwrap();
    let reserved = caller.path().join("caller build");
    fs::write(&reserved, b"reserved").unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .env("CARGO_BUILD_BUILD_DIR", &reserved)
        .args([
            "--exact",
            "measures_the_cargo_artifact_even_with_an_old_same_version_binary",
            "--format=pretty",
            "--color=never",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success()
            && String::from_utf8_lossy(&result.stdout)
                .lines()
                .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;")),
        "{result:?}"
    );
    assert_eq!(fs::read(reserved).unwrap(), b"reserved");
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

#[test]
fn comparison_never_overwrites_its_baseline_or_aliases() {
    let tmp = setup();
    let root = tmp.path();
    smoke(root, None);
    let reference = root.join("out.json");
    let bytes = fs::read(&reference).unwrap();
    fs::hard_link(&reference, root.join("hardlink.json")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&reference, root.join("symlink.json")).unwrap();
    for alias in [
        "./out.json",
        "hardlink.json",
        #[cfg(unix)]
        "symlink.json",
    ] {
        request(root, alias, &["--compare", "out.json"], Some("same file"));
        assert_eq!(fs::read(&reference).unwrap(), bytes);
    }
    request(root, "replay.json", &["--compare", "out.json"], None);
    assert_eq!(fs::read(&reference).unwrap(), bytes);
}

#[test]
fn invalid_comparison_cannot_replace_an_existing_output() {
    let tmp = setup();
    let root = tmp.path();
    smoke(root, None);
    let original = fs::read(root.join("out.json")).unwrap();
    let mut wrong: Value = serde_json::from_slice(&original).unwrap();
    wrong["cases"][1]["fixture_sha256"] = json!("0".repeat(64));
    for reference in ["{}".to_owned(), "{invalid".to_owned(), wrong.to_string()] {
        fs::write(root.join("ref.json"), reference).unwrap();
        request(
            root,
            "out.json",
            &["--compare", "ref.json"],
            Some("baseline"),
        );
        assert_eq!(fs::read(root.join("out.json")).unwrap(), original);
    }
}

#[test]
fn comparison_accepts_the_two_historical_receipt_formats() {
    let tmp = setup();
    let root = tmp.path();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/perf/receipts");
    for suffix in [
        "",
        "-ryzen9-9950x3d-20261214-run1",
        "-ryzen9-9950x3d-20261214-run2",
        "-ryzen9-9950x3d-20261214-run3",
    ] {
        let path = dir.join(format!("0.10.0-product-smoke-windows-x86_64{suffix}.json"));
        fs::copy(path, root.join("ref.json")).unwrap();
        request(root, "out.json", &["--compare", "ref.json"], None);
    }

    // The next producer added --locked, source and oracle facts together,
    // before the command ran in release mode or the CLI had a digest.
    let mut locked: Value =
        serde_json::from_slice(&fs::read(root.join("ref.json")).unwrap()).unwrap();
    let current: Value = serde_json::from_slice(&fs::read(root.join("out.json")).unwrap()).unwrap();
    locked["oracle_command"] = json!(
        locked["oracle_command"]
            .as_str()
            .unwrap()
            .replace("-q -p", "-q --locked -p")
    );
    locked["commit"] = current["commit"].clone();
    locked["source"] = current["source"].clone();
    locked["oracle_facts"] = current["oracle_facts"].clone();
    fs::write(root.join("ref.json"), locked.to_string()).unwrap();
    request(root, "out.json", &["--compare", "ref.json"], None);
    locked.as_object_mut().unwrap().remove("oracle_facts");
    fs::write(root.join("ref.json"), locked.to_string()).unwrap();
    request(
        root,
        "out.json",
        &["--compare", "ref.json"],
        Some("invalid comparison baseline"),
    );
}

#[test]
fn comparison_rejects_partial_or_contradictory_current_receipts() {
    let tmp = setup();
    let root = tmp.path();
    smoke(root, None);
    let current: Value = serde_json::from_slice(&fs::read(root.join("out.json")).unwrap()).unwrap();
    let reject = |reference: Value| {
        fs::write(root.join("ref.json"), reference.to_string()).unwrap();
        request(
            root,
            "replay.json",
            &["--compare", "ref.json"],
            Some("invalid comparison baseline"),
        );
        assert!(!root.join("replay.json").exists());
    };
    for path in [
        "/oracle_command",
        "/grammar",
        "/source",
        "/oracle_facts",
        "/environment/rustc",
        "/environment/features",
        "/source/tracked_dirty",
        "/source/tracked_dirty_status",
        "/cases/12/cli_sha256",
        "/cases/12/cargo_fresh",
    ] {
        let mut broken = current.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        broken
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key)
            .unwrap();
        reject(broken);
    }
    let other_width = if current["commit"].as_str().unwrap().len() == 40 {
        64
    } else {
        40
    };
    for (path, value) in [
        ("/oracle_command", json!("cargo test wrong")),
        ("/environment/cargo", json!(" ")),
        ("/cases/12/cargo_fresh", json!("false")),
        (
            "/cases/12/oracle",
            json!("every spawn exits 0 with non-empty --version output"),
        ),
        ("/source/tree", json!("a".repeat(other_width))),
        ("/source/tracked_dirty_status", json!([" M file"])),
        ("/source/tracked_dirty", json!(true)),
    ] {
        let mut broken = current.clone();
        *broken.pointer_mut(path).unwrap() = value;
        reject(broken);
    }
    let mut clean = current.clone();
    clean["source"]["tracked_diff_sha256"] = json!("a".repeat(64));
    reject(clean);
    let mut dirty = current;
    dirty["source"]["tracked_dirty"] = json!(true);
    dirty["source"]["tracked_dirty_status"] = json!([" M file"]);
    reject(dirty.clone());
    dirty["source"]["tracked_diff_sha256"] = json!("a".repeat(64));
    fs::write(root.join("ref.json"), dirty.to_string()).unwrap();
    request(root, "replay.json", &["--compare", "ref.json"], None);
}

#[test]
fn refuses_wrong_grammar_failed_oracle_and_impossible_times() {
    let tmp = setup();
    let root = tmp.path();
    let path = root.join("cases.json");
    let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (field, value) in [
        ("/grammar", json!("wrong parser")),
        ("/cases/1/oracle", json!("FAILED: typed AST invalid")),
        ("/cases/1/timing/min_ns", json!(0)),
        ("/cases/1/timing/max_ns", json!(100)),
    ] {
        let mut broken = original.clone();
        *broken.pointer_mut(field).unwrap() = value;
        fs::write(&path, broken.to_string()).unwrap();
        smoke(root, Some("case"));
    }
}

#[test]
fn refuses_blank_runner_and_new_content_in_an_already_dirty_path() {
    let tmp = setup();
    let root = tmp.path();
    request(
        root,
        "out.json",
        &["--runner-class", "  "],
        Some("runner-class"),
    );
    let cases = root.join("cases.json");
    let mut before = fs::read(&cases).unwrap();
    before.push(b' ');
    fs::write(cases, before).unwrap();
    fs::write(
        root.join("cli/src/main.rs"),
        r#"
        fn main() {
            std::fs::write("cases.json","further tracked change").unwrap();
            println!("adze 0.10.0");
        }
    "#,
    )
    .unwrap();
    smoke(root, Some("source identity changed"));
}

#[cfg(unix)]
#[test]
fn refuses_executable_replaced_during_last_launch() {
    let tmp = setup();
    let root = tmp.path();
    fs::write(
        root.join("cli/src/main.rs"),
        r#"
        fn main() {
            let n=std::fs::read_to_string("count").unwrap_or_default()+"1";
            std::fs::write("count",&n).unwrap();
            if n.len()==4 {
                let path=std::env::current_exe().unwrap();
                std::fs::rename(&path,"original").unwrap();
                std::fs::write(path,"untimed replacement").unwrap();
            }
            println!("adze 0.10.0");
        }
    "#,
    )
    .unwrap();
    smoke(root, Some("CLI image changed"));
    assert_eq!(fs::read_to_string(root.join("count")).unwrap(), "1111");
}
