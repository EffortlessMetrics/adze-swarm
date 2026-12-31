//! Parse one grammar through its C scanner with every backend.
//!
//! The typed values are the shared expectation: the Tree-sitter build and
//! both Rust engines run the same scanner source on the same input.
use std::path::{Path, PathBuf};

fn run(backend: &str, features: &str, scanner: &str, passed: usize) -> anyhow::Result<()> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| anyhow::anyhow!("the tool belongs to a repository"))?;
    let dir = tempfile::Builder::new()
        .prefix("adze-external-scanners-")
        .tempdir()?;
    let path = dir.path();
    std::fs::create_dir(path.join("src"))?;
    std::fs::write(
        path.join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-external-scanners-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
standard = ["adze/tree-sitter-standard"]
pure-rust = ["adze/pure-rust"]
glr = ["pure-rust", "adze/glr"]
[dependencies]
adze = {{ path = {:?}, default-features = false }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
"#,
            repo.join("runtime"),
            repo.join("tool"),
        ),
    )?;
    std::fs::copy(repo.join("Cargo.lock"), path.join("Cargo.lock"))?;
    std::fs::write(
        path.join("build.rs"),
        r#"fn main() {
    adze_tool::try_build_parsers("src/lib.rs".as_ref()).unwrap();
}"#,
    )?;
    let mut library = include_str!("fixtures/external_scanners/lib.rs").to_owned();
    // Tree-sitter rejects the undeclared ambiguity in `native.rs`.
    if backend != "tree-sitter" {
        library.push_str("\nmod native;\n");
    }
    for (name, text) in [
        ("lib.rs", library.as_str()),
        (
            "native.rs",
            include_str!("fixtures/external_scanners/native.rs"),
        ),
        (
            scanner,
            include_str!("fixtures/external_scanners/scanner.c"),
        ),
    ] {
        std::fs::write(path.join("src").join(name), text)?;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| repo.join("target"), PathBuf::from)
        .join(format!("external-scanners-{backend}"));
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(path)
        .env("CARGO_TARGET_DIR", std::path::absolute(target)?)
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .env_remove("CARGO_FEATURE_PURE_RUST")
        .env_remove("ADZE_USE_PURE_RUST")
        .args(["test", "--lib", "--no-default-features"])
        .args(["--features", features])
        .args(["--", "--format", "pretty", "--color", "never"])
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    anyhow::ensure!(
        output.status.success(),
        "{backend} with {scanner}: {stdout}\n{stderr}"
    );
    anyhow::ensure!(
        stdout.contains(&format!("test result: ok. {passed} passed; 0 failed")),
        "{backend} with {scanner}: {stdout}"
    );
    Ok(())
}

#[test]
fn tree_sitter_backend_runs_the_scanner() -> anyhow::Result<()> {
    run("tree-sitter", "standard", "scanner.c", 5)
}

#[test]
fn rust_backend_runs_the_scanner() -> anyhow::Result<()> {
    run("rust", "pure-rust", "scanner.c", 11)
}

#[test]
fn glr_engine_runs_the_scanner() -> anyhow::Result<()> {
    run("glr", "glr", "scanner.c", 13)
}

#[test]
fn rust_backend_runs_a_cpp_scanner() -> anyhow::Result<()> {
    run("rust", "pure-rust", "scanner.cc", 11)
}
