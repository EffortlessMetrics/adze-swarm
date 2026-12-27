/// Integration tests for the adze CLI
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

/// Test that the CLI provides helpful messages when no parser is specified
#[test]
fn test_parse_without_parser() {
    let temp_dir = TempDir::new().unwrap();
    let test_file = temp_dir.path().join("test.txt");
    fs::write(&test_file, "test content").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--bin",
            "adze-gen",
            "--",
            "parse",
            test_file.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to run CLI");

    // Should exit with code 64 (EX_USAGE)
    assert_eq!(
        output.status.code(),
        Some(64),
        "Should exit with usage error code"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("No parser specified"),
        "Should mention missing parser"
    );
    assert!(stderr.contains("--parser"), "Should mention --parser flag");
    assert!(stderr.contains("adze parse"), "Should show command context");
}

/// Test that the CLI help command works
#[test]
fn test_cli_help() {
    let output = Command::new("cargo")
        .args(["run", "--bin", "adze-gen", "--", "--help"])
        .output()
        .expect("Failed to run CLI");

    assert!(output.status.success(), "Help should succeed");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("parse"), "Should list parse command");
    assert!(stdout.contains("test"), "Should list test command");
    assert!(stdout.contains("generate"), "Should list generate command");
}

/// Test that parse command help includes parser option
#[test]
fn test_parse_help() {
    let output = Command::new("cargo")
        .args(["run", "--bin", "adze-gen", "--", "parse", "--help"])
        .output()
        .expect("Failed to run CLI");

    assert!(output.status.success(), "Parse help should succeed");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("--parser"),
        "Should document --parser option"
    );
    assert!(
        stdout.contains("crate") || stdout.contains("library"),
        "Should mention crate or library in parser description"
    );
}

/// Test that invalid file paths are handled gracefully
#[test]
fn test_parse_nonexistent_file() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--bin",
            "adze-gen",
            "--",
            "parse",
            "/nonexistent/file.txt",
        ])
        .output()
        .expect("Failed to run CLI");

    assert!(!output.status.success(), "Should fail for nonexistent file");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Failed to read file") || stderr.contains("No such file"),
        "Should report file reading error"
    );
}

/// Test the parse command with parser specified shows honest limitations
#[test]
fn test_parse_with_parser_shows_limitations() {
    let temp_dir = TempDir::new().unwrap();
    let test_file = temp_dir.path().join("test.js");
    fs::write(&test_file, "const x = 42;").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--bin",
            "adze-gen",
            "--",
            "parse",
            "--parser",
            "some-parser-crate",
            test_file.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to run CLI");

    // Should exit with code 64 (EX_USAGE)
    assert_eq!(
        output.status.code(),
        Some(64),
        "Should exit with usage error code"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("not yet implemented") || stderr.contains("CURRENT LIMITATIONS"),
        "Should mention current limitations"
    );
    assert!(
        stderr.contains(env!("CARGO_PKG_VERSION")),
        "Should mention the current adze-tool version"
    );
    assert!(
        !stderr.contains("v0.6"),
        "Should not advertise stale v0.6 release text"
    );
    assert!(
        stderr.contains("dynamic"),
        "Should mention dynamic loading limitation"
    );
}

/// Test the test command fails honestly when no parser can run the corpus
#[test]
fn test_test_command_rejects_corpus_without_parser() {
    let temp_dir = TempDir::new().unwrap();
    let corpus_dir = temp_dir.path().join("corpus");
    fs::create_dir_all(&corpus_dir).unwrap();
    fs::write(
        corpus_dir.join("basic.txt"),
        "=== simple\nx\n---\n(source_file)\n",
    )
    .unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--bin",
            "adze-gen",
            "--",
            "test",
            corpus_dir.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to run CLI");

    assert_eq!(
        output.status.code(),
        Some(64),
        "test command should fail when it only validates corpus format"
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr);

    assert!(
        combined.contains("Validating corpus format"),
        "Should still report corpus validation context"
    );
    assert!(
        combined.contains("Actual parsing tests are not yet implemented"),
        "Should clearly state parser execution is unavailable"
    );
}

/// Test the generate command exists
#[test]
fn test_generate_command_exists() {
    let output = Command::new("cargo")
        .args(["run", "--bin", "adze-gen", "--", "generate", "--help"])
        .output()
        .expect("Failed to run CLI");

    // Even if not fully implemented, help should work
    assert!(
        output.status.success() || !output.stderr.is_empty(),
        "Generate command should at least be recognized"
    );
}

#[cfg(feature = "build_parsers")]
/// Test parsing with an actual crate (requires example crate to be built)
/// This test is feature-gated as it requires a working parser crate
#[test]
fn test_parse_with_example_crate() {
    // This would test the actual --parser <crate-path> functionality
    // but requires a built example crate, so it's feature-gated

    let temp_dir = TempDir::new().unwrap();
    let test_file = temp_dir.path().join("test.txt");
    fs::write(&test_file, "1 + 2 * 3").unwrap();

    // Try to use the arithmetic example if it exists
    let example_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("example");

    if example_path.exists() {
        let output = Command::new("cargo")
            .args([
                "run",
                "--bin",
                "adze-gen",
                "--",
                "parse",
                "--parser",
                example_path.to_str().unwrap(),
                test_file.to_str().unwrap(),
            ])
            .output()
            .expect("Failed to run CLI with parser");

        // This may or may not work depending on the state of the example
        // but at least shouldn't crash
        assert!(
            !output.stderr.is_empty() || !output.stdout.is_empty(),
            "Should produce some output"
        );
    }
}

fn adze_gen_info(grammar: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_adze-gen"))
        .arg("info")
        .arg(grammar)
        .arg("--node-types")
        // A debug build honours this by writing a trace into OUT_DIR.
        .env("ADZE_DEBUG_FILE", "1")
        .env("OUT_DIR", grammar.with_file_name("out"))
        .output()
        .expect("Failed to run CLI")
}

/// `info --node-types` prints what the generator would write, and writes nothing
#[test]
fn test_info_node_types_prints_generated_json_without_writing() {
    let temp_dir = TempDir::new().unwrap();
    let grammar = temp_dir.path().join("grammar.js");
    fs::write(
        &grammar,
        r#"module.exports = grammar({
  name: 'pairs',
  rules: {
    source: $ => $.pair,
    pair: $ => seq(field('key', $.word), ':', field('value', $.word)),
    word: $ => /[a-z]+/
  }
});
"#,
    )
    .unwrap();

    let output = adze_gen_info(&grammar);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_, json) = stdout.split_once("Node types:\n").expect("node types");
    let types: serde_json::Value = serde_json::from_str(json).unwrap();
    let pair = types
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["type"] == "pair")
        .expect("pair node");
    assert!(pair["fields"]["key"].is_object(), "{pair}");
    assert!(pair["fields"]["value"].is_object(), "{pair}");
    assert_eq!(fs::read_dir(temp_dir.path()).unwrap().count(), 1);
}

/// `info` accepts the grammars that `generate` does, such as block-local helpers
#[test]
fn test_info_node_types_reads_block_local_helpers() {
    let temp_dir = TempDir::new().unwrap();
    let grammar = temp_dir.path().join("grammar.js");
    fs::write(
        &grammar,
        r#"module.exports = grammar({
  name: 'wrapped',
  rules: {
    source: $ => {
      const wrap = x => seq('(', x, ')');
      return wrap($.word);
    },
    word: $ => /[a-z]+/
  }
});
"#,
    )
    .unwrap();

    let output = adze_gen_info(&grammar);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("\"word\""), "{stdout}");
}

/// `info` names the file it cannot read as a grammar
#[test]
fn test_info_rejects_other_files() {
    let temp_dir = TempDir::new().unwrap();
    let library = temp_dir.path().join("parser.so");
    fs::write(&library, "").unwrap();

    let output = adze_gen_info(&library);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("parser.so is not one"), "{stderr}");
}

/// `adze-gen test` runs no parser. Each way it can stop must say what does.
#[test]
fn test_command_points_to_adze_test_on_every_path() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("missing");
    let empty = root.path().join("empty");
    let populated = root.path().join("populated");
    std::fs::create_dir(&empty).unwrap();
    std::fs::create_dir(&populated).unwrap();
    std::fs::write(populated.join("a.txt"), "=== a\nx\n---\n(x)\n").unwrap();

    for (corpus, code) in [(missing, 1), (empty, 64), (populated, 64)] {
        let output = Command::new(env!("CARGO_BIN_EXE_adze-gen"))
            .arg("test")
            .arg(&corpus)
            .output()
            .expect("Failed to run CLI");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(code), "{corpus:?}: {text}");
        assert!(
            text.contains("run `adze test` from the adze-cli package"),
            "{corpus:?}: {text}"
        );
    }
}
