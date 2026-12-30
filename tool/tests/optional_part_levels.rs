//! Compare declared levels beside optional parts across the parsing engines.
//! The consumer is a separate crate, so its features stay its own.
#[test]
fn levels_beside_optional_parts() -> anyhow::Result<()> {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("tool belongs to repository");
    let dir = tempfile::Builder::new().prefix("adze-levels-").tempdir()?;
    std::fs::create_dir(dir.path().join("src"))?;
    std::fs::write(
        dir.path().join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-levels-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
pure-rust = ["adze/pure-rust"]
glr = ["pure-rust", "adze/glr"]
standard = ["adze/tree-sitter-standard"]
c2rust = ["adze/tree-sitter-c2rust"]
[dependencies]
adze = {{ path = {:?}, default-features = false }}
[build-dependencies]
adze-tool = {{ path = {:?} }}
"#,
            repo.join("runtime"),
            repo.join("tool"),
        ),
    )?;
    std::fs::copy(repo.join("Cargo.lock"), dir.path().join("Cargo.lock"))?;
    std::fs::write(
        dir.path().join("build.rs"),
        r#"fn main() { adze_tool::build_parsers(std::path::Path::new("src/lib.rs")); }"#,
    )?;
    std::fs::write(
        dir.path().join("src/lib.rs"),
        include_str!("fixtures/level_cases.rs"),
    )?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repo.join("target"));
    let target = std::path::absolute(target)?.join("build-script-error-consumer");
    let mut failed = Vec::new();
    for backend in ["pure-rust", "glr", "standard", "c2rust"] {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(dir.path())
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .env_remove("CARGO_FEATURE_PURE_RUST")
            .env_remove("ADZE_USE_PURE_RUST")
            .args(["test", "--offline", "--lib", "--features", backend])
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        println!("{backend}\n{stdout}");
        if !stdout.contains("test result: ok. 3 passed; 0 failed; 0 ignored;") {
            println!("{}", String::from_utf8_lossy(&output.stderr));
            failed.push(backend);
        }
    }
    assert!(failed.is_empty(), "failed with {failed:?}");
    Ok(())
}
