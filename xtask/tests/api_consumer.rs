//! Exercise the open Extract and generated API from an independent Cargo root.
//! See docs/status/api-snapshot/README.md for the two profile selections.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;
use xtask::executed_proof::proof_process;

const RESULT: &str = "downstream demo passed open Extract, checked override, generated AST, document, diagnostics and shadowing";

fn checked(command: &mut Command) -> Result<String> {
    let output = command
        .output()
        .with_context(|| format!("launch {command:?}"))?;
    ensure!(
        output.status.success(),
        "{command:?} failed with {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn consumer(root: &Path, dir: &Path) -> Result<()> {
    let demo = root.join("samples/downstream-demo");
    fs::create_dir(dir.join("src"))?;
    for source in ["build.rs", "src/lib.rs"] {
        fs::copy(demo.join(source), dir.join(source))?;
    }
    fs::write(dir.join("src/main.rs"), include_str!("api_consumer/app.rs"))?;
    // No inherited dependencies, dev features or workspace lock. The grammar
    // and build script above are byte-for-byte copies of the ordinary demo.
    let manifest = json!({
        "package": {"name": "downstream-demo", "edition": "2024", "version": "0.1.0", "publish": false},
        "workspace": {},
        "dependencies": {"adze": {"path": root.join("runtime")}},
        "build-dependencies": {"adze-tool": {"path": root.join("tool")}},
        "features": {"default": ["pure-rust"], "pure-rust": ["adze/pure-rust"], "glr": ["adze/glr"]}
    });
    fs::write(dir.join("Cargo.toml"), toml::to_string(&manifest)?)?;
    Ok(())
}

fn cargo(dir: &Path) -> Command {
    let mut command = proof_process(env!("CARGO"));
    command
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("CARGO_BUILD_BUILD_DIR", dir.join("target"))
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .env("CARGO_INCREMENTAL", "0");
    command
}

fn select_binary(log: &str, root: &Path, dir: &Path, expected: &[&str]) -> Result<String> {
    // Read the built library's actual features and the binary path from this
    // invocation. A successful build alone cannot stand in for the assertions.
    let mut runtimes = Vec::new();
    let mut binaries = Vec::new();
    for line in log.lines() {
        let row: Value = serde_json::from_str(line)?;
        if row["reason"] != "compiler-artifact" {
            continue;
        }
        let target = &row["target"]["name"];
        if target == "adze" {
            check_source(&row, &root.join("runtime/src/lib.rs"))?;
            let mut features: Vec<String> = serde_json::from_value(row["features"].clone())?;
            features.sort();
            runtimes.push(features);
        } else if target == "downstream-demo"
            && let Some(path) = row["executable"].as_str()
        {
            check_source(&row, &dir.join("src/main.rs"))?;
            binaries.push(path.to_owned());
        }
    }
    ensure!(
        runtimes.len() == 1 && runtimes[0] == expected,
        "runtime feature selections: {runtimes:?}, expected {expected:?}"
    );
    let [app] = binaries.as_slice() else {
        anyhow::bail!("expected one demo binary, got {binaries:?}");
    };
    Ok(app.clone())
}

fn check_source(row: &Value, expected: &Path) -> Result<()> {
    let actual = row["target"]["src_path"]
        .as_str()
        .context("missing target source")?;
    ensure!(
        Path::new(actual).canonicalize()? == expected.canonicalize()?,
        "unexpected source {actual}, expected {}",
        expected.display()
    );
    Ok(())
}

fn run_profile(
    root: &Path,
    dir: &Path,
    name: &str,
    args: &[String],
    expected: &[&str],
) -> Result<()> {
    let log = checked(
        cargo(dir)
            .args([
                "build",
                "--locked",
                "--offline",
                "--message-format=json-render-diagnostics",
            ])
            .args(args),
    )?;
    let app = select_binary(&log, root, dir, expected).with_context(|| format!("select {name}"))?;
    ensure!(
        Path::new(&app)
            .canonicalize()?
            .starts_with(dir.join("target")),
        "{name} expected a private target directory"
    );
    let stdout = checked(proof_process(app).current_dir(dir))?;
    ensure!(
        stdout.trim() == RESULT,
        "{name} unexpected consumer result: {stdout:?}"
    );
    eprintln!("{name} {expected:?}: {RESULT}");
    Ok(())
}

#[test]
fn reject_feature_leakage_and_unrelated_or_missing_artifacts() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let dir = tempfile::tempdir()?;
    consumer(root, dir.path())?;
    let runtime = json!({
        "reason": "compiler-artifact",
        "target": {"name":"adze", "src_path": root.join("runtime/src/lib.rs")},
        "features": ["pure-rust", "default"]
    });
    let mut app = json!({
        "reason": "compiler-artifact",
        "target": {"name":"downstream-demo","src_path":dir.path().join("src/main.rs")},
        "executable": "demo"
    });
    let log = format!("{runtime}\n{app}");
    let pick = |log: &str| select_binary(log, root, dir.path(), &["default", "pure-rust"]);
    assert_eq!(pick(&log)?, "demo");
    assert!(pick(&runtime.to_string()).is_err());
    assert!(pick(&app.to_string()).is_err());
    assert!(pick(&format!("{log}\n{runtime}")).is_err());
    assert!(pick(&format!("{log}\n{app}")).is_err());
    assert!(pick(&log.replace("\"pure-rust\"", "\"pure-rust\",\"ts-compat\"")).is_err());
    app["target"]["src_path"] = runtime["target"]["src_path"].clone();
    assert!(pick(&format!("{runtime}\n{app}")).is_err());
    Ok(())
}

#[test]
#[ignore = "builds the generated downstream demo in an isolated Cargo workspace"]
fn isolated_generated_consumer() -> Result<()> {
    use xtask::api_snapshot::Profile;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("workspace root")?
        .canonicalize()?;
    let temp = tempfile::Builder::new().prefix("adze-profile-").tempdir()?;
    let dir = &temp.path().canonicalize()?;
    ensure!(
        !dir.starts_with(&root),
        "select a temporary directory outside the Adze workspace"
    );
    consumer(&root, dir)?;
    checked(cargo(dir).args(["generate-lockfile", "--offline"]))?;
    let lock = fs::read(dir.join("Cargo.lock"))?;
    for (profile, expected) in [
        (Profile::Default, &["default", "pure-rust"][..]),
        (Profile::NativeGlr, &["default", "glr", "pure-rust"][..]),
    ] {
        run_profile(&root, dir, profile.name(), &profile.cargo_args(), expected)?;
        ensure!(
            fs::read(dir.join("Cargo.lock"))? == lock,
            "consumer resolution changed"
        );
    }
    Ok(())
}
