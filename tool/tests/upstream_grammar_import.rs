//! Compare imported grammars with the parsers Tree-sitter builds from them.
//!
//! The consumer crate imports `grammar.js` files in its build script, then
//! parses the same source with Adze and with Tree-sitter and expects equal
//! trees: node kinds, fields, byte ranges and anonymous tokens.
use std::path::{Path, PathBuf};
use std::process::Command;

fn cargo(directory: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO"));
    command.args(arguments).current_dir(directory);
    command
}

/// The published crate ships the grammar beside the generated C parser.
fn grammar_of(directory: &Path, package: &str) -> anyhow::Result<PathBuf> {
    let output = cargo(
        directory,
        &["metadata", "--format-version", "1", "--all-features"],
    )
    .output()?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let manifest = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["name"] == package)
        .and_then(|entry| entry["manifest_path"].as_str())
        .ok_or_else(|| anyhow::anyhow!("{package} is not a dependency"))?;
    let grammar = Path::new(manifest).with_file_name("grammar.js");
    anyhow::ensure!(grammar.is_file(), "{package} does not ship grammar.js");
    Ok(grammar)
}

fn run(go: bool) -> anyhow::Result<()> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| anyhow::anyhow!("the tool belongs to a repository"))?;
    let consumer = tempfile::Builder::new()
        .prefix("adze-upstream-grammar-")
        .tempdir()?;
    let path = consumer.path();
    std::fs::create_dir(path.join("src"))?;
    let go_dependency = if go {
        "tree-sitter-go = { version = \"=0.25.0\", optional = true }"
    } else {
        ""
    };
    let go_feature = if go {
        "go = [\"dep:tree-sitter-go\"]"
    } else {
        ""
    };
    std::fs::write(
        path.join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-upstream-grammar-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[lints.rust]
unexpected_cfgs = {{ level = "allow", check-cfg = ["cfg(feature, values(\"go\"))"] }}
[features]
{go_feature}
[dependencies]
adze = {{ path = {:?}, default-features = false, features = ["pure-rust", "glr", "query", "ts-compat"] }}
tree-sitter = "0.25.10"
tree-sitter-language = "0.1.7"
tree-sitter-json = "0.24.8"
{go_dependency}
[build-dependencies]
adze-tool = {{ path = {:?} }}
tree-sitter = "0.25.10"
tree-sitter-generate = "0.25.10"
cc = "1"
[profile.dev.build-override]
opt-level = 2
"#,
            repository.join("runtime"),
            repository.join("tool"),
        ),
    )?;
    std::fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock"))?;
    for (name, text) in [
        (
            "build.rs",
            include_str!("fixtures/upstream_grammar_import/build.rs"),
        ),
        (
            "features.js",
            include_str!("fixtures/upstream_grammar_import/features.js"),
        ),
        (
            "features.json",
            include_str!("fixtures/upstream_grammar_import/features.json"),
        ),
        (
            "joined.js",
            include_str!("fixtures/upstream_grammar_import/joined.js"),
        ),
        (
            "scanned.js",
            include_str!("fixtures/upstream_grammar_import/scanned.js"),
        ),
        (
            "scanner.c",
            include_str!("fixtures/upstream_grammar_import/scanner.c"),
        ),
        (
            "tokens.js",
            include_str!("fixtures/upstream_grammar_import/tokens.js"),
        ),
        (
            "tokens.json",
            include_str!("fixtures/upstream_grammar_import/tokens.json"),
        ),
        (
            "trivia.js",
            include_str!("fixtures/upstream_grammar_import/trivia.js"),
        ),
        (
            "wrapped.js",
            include_str!("fixtures/upstream_grammar_import/wrapped.js"),
        ),
        (
            "src/lib.rs",
            include_str!("fixtures/upstream_grammar_import/lib.rs"),
        ),
        (
            "src/sample.go",
            include_str!("fixtures/upstream_grammar_import/sample.go"),
        ),
    ] {
        std::fs::write(path.join(name), text)?;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| repository.join("target"), PathBuf::from)
        .join("upstream-grammar-consumer");
    let mut command = cargo(path, &["test", "--lib"]);
    command
        .env("CARGO_TARGET_DIR", target)
        .env("UPSTREAM_JSON", grammar_of(path, "tree-sitter-json")?);
    if go {
        command
            .args(["--features", "go"])
            .env("UPSTREAM_GO", grammar_of(path, "tree-sitter-go")?);
    }
    command.args(["--", "--format", "pretty", "--color", "never"]);
    let output = command.output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    anyhow::ensure!(
        output.status.success(),
        "stdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let passed = format!("test result: ok. {} passed; 0 failed", 17 + usize::from(go));
    anyhow::ensure!(stdout.contains(&passed), "{stdout}");
    Ok(())
}

#[test]
fn imported_grammars_match_tree_sitter() -> anyhow::Result<()> {
    run(false)
}

#[test]
#[ignore = "downloads tree-sitter-go and compiles its full parser, about three minutes"]
fn imported_go_grammar_matches_tree_sitter() -> anyhow::Result<()> {
    run(true)
}
