//! Compare Adze with upstream Tree-sitter on ambiguous grammars (#870, #878).
//!
//! The fixture is a separate crate because it links upstream C parsers.

const TESTS: [&str; 8] = [
    "both_parsers_choose_a_derivation_and_adze_reports_all",
    "imported_grammars_choose_the_tree_that_upstream_does",
    "compatibility_trees_repeat_the_selected_tree",
    "a_tie_after_recovery_does_not_hang",
    "a_failed_repair_keeps_the_first_mistake",
    "ties_differ_only_where_recorded",
    "queries_return_every_match_that_upstream_does",
    "query_differences_are_the_recorded_ones",
];

#[test]
fn test_ambiguous_input_matches_upstream_and_every_derivation() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let fixture = tempfile::Builder::new()
        .prefix("adze-ambiguous-")
        .tempdir()
        .unwrap();
    let path = fixture.path();
    std::fs::create_dir_all(path.join("src")).unwrap();
    let manifest = format!(
        r#"[package]
name = "adze-ambiguous-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
adze = {{ path = {:?}, default-features = false, features = ["pure-rust", "glr", "ts-compat", "query"] }}
tree-sitter = "0.25.10"
tree-sitter-language = "0.1.7"
[build-dependencies]
adze-tool = {{ path = {:?} }}
adze-ir = {{ path = {:?} }}
serde_json = "1.0"
tree-sitter = "0.25.10"
tree-sitter-generate = "0.25.10"
cc = "1"
"#,
        repository.join("runtime"),
        repository.join("tool"),
        repository.join("ir")
    );
    for (name, content) in [
        ("Cargo.toml", manifest.as_str()),
        (
            "build.rs",
            include_str!("fixtures/ambiguous_equivalence/build.rs"),
        ),
        (
            "src/grammars.rs",
            include_str!("fixtures/ambiguous_equivalence/src/grammars.rs"),
        ),
        (
            "src/lib.rs",
            include_str!("fixtures/ambiguous_equivalence/src/lib.rs"),
        ),
    ] {
        std::fs::write(path.join(name), content).unwrap();
    }
    std::fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock")).unwrap();
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("ambiguous-equivalence-consumer");
    let output = std::process::Command::new(env!("CARGO"))
        .args(["test", "--offline", "--lib", "--manifest-path"])
        .arg(path.join("Cargo.toml"))
        .args(["--", "--format", "pretty", "--color", "never"])
        .current_dir(path)
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "stdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in TESTS {
        let passed = format!("test {name} ... ok");
        assert_eq!(
            stdout.lines().filter(|line| *line == passed).count(),
            1,
            "{name} must run: {stdout}"
        );
    }
}
