//! Without the C backend, a build that needs a C parser must fail clearly.
#![cfg(all(feature = "pure_rust_parsers", not(feature = "build_parsers")))]

use std::path::Path;
use std::process::Command;

const GRAMMAR: &str = r#"
#[adze::grammar("numbers")]
mod grammar {
    #[adze::language]
    pub struct Number {
        #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
        value: u32,
    }
}
"#;

/// The build helpers read the environment Cargo gives a build script, so each
/// case runs this test binary again with its own environment.
#[test]
#[ignore = "child process of the tests below"]
fn build_script_child() {
    let grammar = std::env::var_os("GRAMMAR_UNDER_TEST").expect("grammar path");
    if let Err(error) = adze_tool::try_build_parsers(Path::new(&grammar)) {
        panic!("{error:#}");
    }
}

fn build(pure_rust: bool) -> (bool, String, usize) {
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("out");
    let grammar = root.path().join("grammar.rs");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(&grammar, GRAMMAR).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", "build_script_child", "--ignored", "--nocapture"])
        .env("GRAMMAR_UNDER_TEST", &grammar)
        .env("OUT_DIR", &out)
        .env_remove("ADZE_DEBUG_FILE")
        .env_remove("CARGO_FEATURE_PURE_RUST")
        .env_remove("ADZE_USE_PURE_RUST");
    if pure_rust {
        child.env("ADZE_USE_PURE_RUST", "1");
    }
    let output = child.output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    let parsers = std::fs::read_dir(&out)
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().path().is_dir())
        .count();
    (
        output.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
        parsers,
    )
}

#[test]
fn test_c_parser_request_names_the_missing_feature_and_writes_nothing() {
    let (success, output, parsers) = build(false);
    assert!(!success, "{output}");
    assert!(
        output.contains("needs the adze-tool `build_parsers` feature"),
        "{output}"
    );
    assert!(output.contains("grammar.rs"), "{output}");
    assert_eq!(parsers, 0);
}

#[test]
fn test_rust_parser_request_still_builds() {
    let (success, output, parsers) = build(true);
    assert!(success, "{output}");
    assert_eq!(parsers, 1);
}
