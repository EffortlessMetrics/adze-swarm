//! The prototype writes files. These controls make no generated-server claim.
use adze_ir::builder::GrammarBuilder;
use adze_lsp_generator::LspConfig;
use std::fs;
use std::process::Command;
use tempfile::tempdir;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_adze-lsp-gen"))
}

#[test]
fn generate_explains_its_input_and_output_boundary() {
    let help = cli().args(["generate", "--help"]).output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("grammar.ir.json"), "{help}");

    let work = tempdir().unwrap();
    let grammar = GrammarBuilder::new("mini")
        .token("NUMBER", "[0-9]+")
        .rule("expr", vec!["NUMBER"])
        .start("expr")
        .build();
    let file = work.path().join("grammar.ir.json");
    fs::write(&file, serde_json::to_vec(&grammar).unwrap()).unwrap();
    let output = work.path().join("directory with spaces");
    let result = cli()
        .args(["generate", "--name", "mini", "--grammar"])
        .arg(&file)
        .arg("--output")
        .arg(&output)
        .arg("--all-features")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    for name in ["Cargo.toml", "main.rs", "server.rs", "handlers.rs"] {
        assert!(output.join(name).is_file(), "{name}");
    }
    let message = String::from_utf8(result.stdout).unwrap();
    assert!(message.contains("prototype files"), "{message}");
    assert!(message.contains("directory with spaces"), "{message}");
    assert!(message.contains("known build issues"), "{message}");
    assert!(!message.contains("cargo build"), "{message}");
}

#[test]
fn rust_source_error_points_to_the_required_artifact() {
    let work = tempdir().unwrap();
    fs::write(work.path().join("lib.rs"), "pub struct Name;").unwrap();
    let result = cli()
        .current_dir(work.path())
        .args(["generate", "--name", "mini", "--grammar", "lib.rs"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let message = String::from_utf8(result.stderr).unwrap();
    assert!(message.contains("lib.rs"), "{message}");
    assert!(message.contains("grammar.ir.json"), "{message}");
    assert!(!work.path().join("lsp-output").exists());
}

#[test]
fn config_without_a_grammar_path_directs_users_to_generate() {
    let work = tempdir().unwrap();
    fs::write(
        work.path().join("config.json"),
        serde_json::to_vec(&LspConfig::default()).unwrap(),
    )
    .unwrap();
    // Even a file at the former placeholder path must remain unrelated.
    let placeholder = work.path().join("path/to");
    fs::create_dir_all(&placeholder).unwrap();
    let grammar = GrammarBuilder::new("unrelated")
        .token("WORD", "[a-z]+")
        .rule("word", vec!["WORD"])
        .start("word")
        .build();
    fs::write(
        placeholder.join("grammar"),
        serde_json::to_vec(&grammar).unwrap(),
    )
    .unwrap();

    let result = cli()
        .current_dir(work.path())
        .args(["from-config", "--config", "config.json"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let message = String::from_utf8(result.stderr).unwrap();
    assert!(message.contains("generate"), "{message}");
    assert!(message.contains("--grammar"), "{message}");
    assert!(!message.contains("path/to/grammar"), "{message}");
    assert!(!work.path().join("lsp-output").exists());
}
