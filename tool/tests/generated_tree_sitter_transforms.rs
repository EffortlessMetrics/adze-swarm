//! Run generated fallible leaves outside workspace feature unification.
#[test]
fn generated_tree_sitter_transforms() -> anyhow::Result<()> {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("tool belongs to repository");
    let dir = tempfile::Builder::new()
        .prefix("adze-ts-transform-")
        .tempdir()?;
    std::fs::create_dir(dir.path().join("src"))?;
    std::fs::write(
        dir.path().join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-ts-transform-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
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
        r#"fn main() {
    adze_tool::build_parsers(std::path::Path::new("src/lib.rs"));
}"#,
    )?;
    std::fs::write(
        dir.path().join("src/lib.rs"),
        include_str!("fixtures/tree_sitter_transforms/lib.rs"),
    )?;

    // Share build dependencies with the other downstream build-script test.
    // Each consumer is an independent Cargo project.
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repo.join("target"));
    let target = std::path::absolute(target)?.join("build-script-error-consumer");
    for backend in ["standard", "c2rust"] {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(dir.path())
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .env_remove("CARGO_FEATURE_PURE_RUST")
            .env_remove("ADZE_USE_PURE_RUST")
            .args([
                "test",
                "--offline",
                "--lib",
                "--no-default-features",
                "--features",
                backend,
            ])
            .args([
                "--",
                "--format",
                "pretty",
                "--color",
                "never",
                "--test-threads=1",
                "--nocapture",
            ])
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        println!("{backend}\n{stdout}");
        assert!(output.status.success(), "{backend}: {stdout}\n{stderr}");
        assert!(
            stdout.contains(
                "test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
            ),
            "{backend}: {stdout}"
        );
        for case in [
            "exact_value",
            "conversion_refusal",
            "syntax_refusal",
            "enum_and_hidden_roots",
            "root_contract",
            "tuple_labels_and_skips",
            "anonymous_leaves",
            "nested_left_associative_conversions",
            "lexical_newtype",
            "transformed_reference",
        ] {
            let line = format!("test tests::{case} ... ok");
            assert_eq!(
                stdout.lines().filter(|l| *l == line).count(),
                1,
                "{backend}: {stdout}"
            );
        }
    }
    Ok(())
}
