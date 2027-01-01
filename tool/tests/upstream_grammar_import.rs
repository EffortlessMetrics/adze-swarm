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
    std::fs::create_dir(path.join("readings"))?;
    std::fs::create_dir(path.join("marks"))?;
    std::fs::create_dir(path.join("again"))?;
    std::fs::create_dir(path.join("strays"))?;
    std::fs::create_dir(path.join("shell"))?;
    std::fs::create_dir(path.join("twigs"))?;
    std::fs::create_dir(path.join("lines"))?;
    std::fs::create_dir(path.join("notes"))?;
    std::fs::create_dir(path.join("blocks"))?;
    std::fs::create_dir(path.join("parts"))?;
    std::fs::create_dir(path.join("calls"))?;
    std::fs::create_dir(path.join("stars"))?;
    std::fs::create_dir(path.join("breaks"))?;
    std::fs::create_dir(path.join("tails"))?;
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
adze = {{ path = {:?}, default-features = false, features = ["pure-rust", "glr", "query", "ts-compat", "runtime-e2e"] }}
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
            "behind.js",
            include_str!("fixtures/upstream_grammar_import/behind.js"),
        ),
        (
            "twins.js",
            include_str!("fixtures/upstream_grammar_import/twins.js"),
        ),
        (
            "lists.js",
            include_str!("fixtures/upstream_grammar_import/lists.js"),
        ),
        (
            "strays/grammar.js",
            include_str!("fixtures/upstream_grammar_import/strays.js"),
        ),
        (
            "strays/scanner.c",
            include_str!("fixtures/upstream_grammar_import/strays_scanner.c"),
        ),
        (
            "bounds.js",
            include_str!("fixtures/upstream_grammar_import/bounds.js"),
        ),
        (
            "brackets.js",
            include_str!("fixtures/upstream_grammar_import/brackets.js"),
        ),
        (
            "orders.js",
            include_str!("fixtures/upstream_grammar_import/orders.js"),
        ),
        (
            "tails/grammar.js",
            include_str!("fixtures/upstream_grammar_import/tails.js"),
        ),
        (
            "tails/scanner.c",
            include_str!("fixtures/upstream_grammar_import/tails_scanner.c"),
        ),
        (
            "breaks/grammar.js",
            include_str!("fixtures/upstream_grammar_import/breaks.js"),
        ),
        (
            "breaks/scanner.c",
            include_str!("fixtures/upstream_grammar_import/breaks_scanner.c"),
        ),
        (
            "notes/grammar.js",
            include_str!("fixtures/upstream_grammar_import/notes.js"),
        ),
        (
            "notes/scanner.c",
            include_str!("fixtures/upstream_grammar_import/notes_scanner.c"),
        ),
        (
            "calls/grammar.js",
            include_str!("fixtures/upstream_grammar_import/calls.js"),
        ),
        (
            "calls/scanner.c",
            include_str!("fixtures/upstream_grammar_import/calls_scanner.c"),
        ),
        (
            "stars/grammar.js",
            include_str!("fixtures/upstream_grammar_import/stars.js"),
        ),
        (
            "stars/scanner.c",
            include_str!("fixtures/upstream_grammar_import/stars_scanner.c"),
        ),
        (
            "parts/grammar.js",
            include_str!("fixtures/upstream_grammar_import/parts.js"),
        ),
        (
            "parts/scanner.c",
            include_str!("fixtures/upstream_grammar_import/parts_scanner.c"),
        ),
        (
            "blocks/grammar.js",
            include_str!("fixtures/upstream_grammar_import/blocks.js"),
        ),
        (
            "blocks/scanner.c",
            include_str!("fixtures/upstream_grammar_import/blocks_scanner.c"),
        ),
        (
            "ties.js",
            include_str!("fixtures/upstream_grammar_import/ties.js"),
        ),
        (
            "comments.js",
            include_str!("fixtures/upstream_grammar_import/comments.js"),
        ),
        (
            "comments.c",
            include_str!("fixtures/upstream_grammar_import/comments.c"),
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
            "helpers.js",
            include_str!("fixtures/upstream_grammar_import/helpers.js"),
        ),
        (
            "joined.js",
            include_str!("fixtures/upstream_grammar_import/joined.js"),
        ),
        (
            "keywords.js",
            include_str!("fixtures/upstream_grammar_import/keywords.js"),
        ),
        (
            "queried.js",
            include_str!("fixtures/upstream_grammar_import/queried.js"),
        ),
        (
            "choices.js",
            include_str!("fixtures/upstream_grammar_import/choices.js"),
        ),
        (
            "reserved.js",
            include_str!("fixtures/upstream_grammar_import/reserved.js"),
        ),
        (
            "overlap.js",
            include_str!("fixtures/upstream_grammar_import/overlap.js"),
        ),
        (
            "readings/grammar.js",
            include_str!("fixtures/upstream_grammar_import/readings.js"),
        ),
        (
            "readings/scanner.c",
            include_str!("fixtures/upstream_grammar_import/readings_scanner.c"),
        ),
        (
            "shell/grammar.js",
            include_str!("fixtures/upstream_grammar_import/shell.js"),
        ),
        (
            "shell/scanner.c",
            include_str!("fixtures/upstream_grammar_import/shell_scanner.c"),
        ),
        (
            "twigs/grammar.js",
            include_str!("fixtures/upstream_grammar_import/twigs.js"),
        ),
        (
            "twigs/scanner.c",
            include_str!("fixtures/upstream_grammar_import/twigs_scanner.c"),
        ),
        (
            "again/grammar.js",
            include_str!("fixtures/upstream_grammar_import/again.js"),
        ),
        (
            "again/scanner.c",
            include_str!("fixtures/upstream_grammar_import/again_scanner.c"),
        ),
        (
            "marks/grammar.js",
            include_str!("fixtures/upstream_grammar_import/marks.js"),
        ),
        (
            "marks/scanner.c",
            include_str!("fixtures/upstream_grammar_import/marks_scanner.c"),
        ),
        (
            "lines/grammar.js",
            include_str!("fixtures/upstream_grammar_import/lines.js"),
        ),
        (
            "lines/scanner.c",
            include_str!("fixtures/upstream_grammar_import/lines_scanner.c"),
        ),
        (
            "stacks.js",
            include_str!("fixtures/upstream_grammar_import/stacks.js"),
        ),
        (
            "renamed.js",
            include_str!("fixtures/upstream_grammar_import/renamed.js"),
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
            "openings.js",
            include_str!("fixtures/upstream_grammar_import/openings.js"),
        ),
        (
            "scores.js",
            include_str!("fixtures/upstream_grammar_import/scores.js"),
        ),
        (
            "spaces.js",
            include_str!("fixtures/upstream_grammar_import/spaces.js"),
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
    // Counted, so that two changes can each add a test. One test needs Go.
    let tests = include_str!("fixtures/upstream_grammar_import/lib.rs")
        .matches("#[test]")
        .count();
    let passed = format!(
        "test result: ok. {} passed; 0 failed",
        tests - usize::from(!go)
    );
    anyhow::ensure!(stdout.contains(&passed), "{stdout}");
    Ok(())
}

/// The code blocks of a guide in one language, in order.
fn code_blocks<'a>(guide: &'a str, language: &str) -> Vec<&'a str> {
    let mut parts = guide.split("```");
    let mut found = Vec::new();
    while let (Some(_), Some(block)) = (parts.next(), parts.next()) {
        if let Some((name, code)) = block.split_once('\n')
            && name == language
        {
            found.push(code);
        }
    }
    found
}

/// Build the project that the guide describes and compare what it prints.
#[test]
fn the_import_guide_prints_what_it_says() -> anyhow::Result<()> {
    // A Windows checkout can have CRLF line ends.
    let guide =
        include_str!("../../docs/how-to/import-a-tree-sitter-grammar.md").replace("\r\n", "\n");
    let (tables, rust, text) = (
        code_blocks(&guide, "toml"),
        code_blocks(&guide, "rust"),
        code_blocks(&guide, "text"),
    );
    let (&[tables], &[build, program], &[_, printed, mistake]) =
        (&tables[..], &rust[..], &text[..])
    else {
        anyhow::bail!("the guide has other code blocks now, so update this test");
    };
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| anyhow::anyhow!("the tool belongs to a repository"))?;
    let project = tempfile::Builder::new()
        .prefix("adze-import-guide-")
        .tempdir()?;
    let path = project.path();
    // A backslash starts an escape in TOML, so Windows paths need slashes.
    let checkout = repository.display().to_string().replace('\\', "/");
    // The guide names the released packages. Build it against this checkout.
    let mut tables = tables.to_string();
    for (released, local) in [
        (
            concat!("adze = { version = \"", env!("CARGO_PKG_VERSION"), "\""),
            format!("adze = {{ path = \"{checkout}/runtime\""),
        ),
        (
            concat!("adze-tool = \"", env!("CARGO_PKG_VERSION"), "\""),
            format!("adze-tool = {{ path = \"{checkout}/tool\" }}"),
        ),
    ] {
        anyhow::ensure!(tables.contains(released), "the guide must use {released}");
        tables = tables.replace(released, &local);
    }
    std::fs::create_dir(path.join("src"))?;
    // The guide asks for no edition, so the parser has to compile in an old one.
    std::fs::write(
        path.join("Cargo.toml"),
        format!(
            "[package]\nname = \"json-app\"\nversion = \"0.0.0\"\nedition = \"2018\"\n\
             [workspace]\n{tables}\n[dev-dependencies]\ntree-sitter-json = \"=0.24.8\"\n"
        ),
    )?;
    std::fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock"))?;
    std::fs::write(path.join("build.rs"), build)?;
    std::fs::write(path.join("src/main.rs"), program)?;
    let grammar = grammar_of(path, "tree-sitter-json")?;
    std::fs::copy(grammar, path.join("grammar.js"))?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| repository.join("target"), PathBuf::from)
        .join("upstream-grammar-consumer");
    let run = || {
        cargo(path, &["run", "--quiet"])
            .env("CARGO_TARGET_DIR", &target)
            .output()
    };
    let output = run()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    anyhow::ensure!(output.status.success(), "{stderr}");
    anyhow::ensure!(
        !stderr.contains("never used"),
        "the guide's program has warnings:\n{stderr}"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), printed);

    // The guide then breaks the input.
    let (valid, broken) = (
        r##"r#"{"name": "adze", "tags": [1, 2, true]}"#"##,
        r##"r#"{"name" "adze"}"#"##,
    );
    anyhow::ensure!(
        program.contains(valid) && guide.contains(r#"`{"name" "adze"}`"#),
        "the guide has another input now, so update this test"
    );
    std::fs::write(path.join("src/main.rs"), program.replace(valid, broken))?;
    let output = run()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    anyhow::ensure!(!output.status.success(), "the broken input was accepted");
    assert!(stderr.starts_with(mistake), "{stderr}");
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
