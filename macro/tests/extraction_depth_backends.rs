//! Isolate C runtime feature selection from the workspace's native dev dependencies.
//! Uses the same offline fixture pattern as the native extraction controls.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
fn generated_c_backends_enforce_the_typed_limit() -> Result<(), Box<dyn std::error::Error>> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let fixture = tempfile::Builder::new().prefix("adze-c-depth-").tempdir()?;
    let path = fixture.path();
    fs::create_dir(path.join("src"))?;
    fs::write(
        path.join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-c-depth-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
adze = {{ path = {:?}, default-features = false }}
tree-sitter-json = "0.24"
"#,
            repo.join("runtime")
        ),
    )?;
    fs::copy(repo.join("Cargo.lock"), path.join("Cargo.lock"))?;
    fs::write(
        path.join("src/lib.rs"),
        include_str!("fixtures/depth_backends/lib.rs"),
    )?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("target"))
        .join("extraction-depth-backends");
    for feature in ["adze/tree-sitter-standard", "adze/tree-sitter-c2rust"] {
        let output = Command::new(env!("CARGO"))
            .args(["test", "--offline", "--lib", "--features", feature])
            .current_dir(path)
            .env("CARGO_TARGET_DIR", &target)
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success()
                && stdout.contains("c_backend_enforces_the_same_depth_limit ... ok")
                && stdout.contains("conversion_stays_distinct_from_depth ... ok")
                && stdout
                    .contains("c_backend_reports_the_invalid_leaf_before_typed_extraction ... ok")
                && stdout
                    .contains("ordinary_leaf_checks_source_and_transform_before_conversion ... ok")
                && stdout.contains(
                    "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
                ),
            "{feature} consumer failed\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        println!("{feature}\n{stdout}");
    }
    Ok(())
}
