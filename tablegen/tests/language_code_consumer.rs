//! Build and call the output of both `generate_language_code` methods from a
//! separate crate, the way callers include it.

use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;
use adze_tablegen::{LanguageBuilder, StaticLanguageGenerator};

const CONSUMER: &str = r#"#![deny(warnings)]
mod parser {
    use adze::pure_parser::TSLanguage;
    include!("generated.rs");
}
mod sums {
    include!("sums.rs");
}
mod packed_sums {
    include!("packed_sums.rs");
}

fn check_sums(language: *const adze::pure_parser::TSLanguage) {
    // SAFETY: `language()` returns a pointer to a static.
    let language = unsafe { &*language };
    let mut parser = adze::pure_parser::Parser::new();
    parser.set_language(language).unwrap();
    let parsed = parser.parse_string("12+3+4");
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let root = parsed.root.unwrap();
    assert_eq!((root.start_byte, root.end_byte), (0, 6));
    // Left recursion: ((12) + 3) + 4.
    let spans = |node: &adze::pure_parser::ParsedNode| -> Vec<_> {
        node.children().iter().map(|c| (c.start_byte, c.end_byte)).collect()
    };
    assert_eq!(spans(&root), [(0, 4), (4, 5), (5, 6)]);
    assert_eq!(spans(&root.children()[0]), [(0, 2), (2, 3), (3, 4)]);
    assert!(!parser.parse_string("12+").errors.is_empty());
}

fn main() {
    let language: *const adze::pure_parser::TSLanguage = parser::language();
    assert!(!language.is_null());
    // SAFETY: `language()` returns a pointer to a static.
    let language = unsafe { &*language };
    let mut parser = adze::pure_parser::Parser::new();
    parser.set_language(language).unwrap();
    let parsed = parser.parse_string("0");
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(parsed.root.unwrap().end_byte, 1);
    check_sums(sums::language());
    check_sums(sums::tree_sitter_sums());
    check_sums(packed_sums::language());
    println!("version={} tokens={}", language.version, language.token_count);
}
"#;

#[test]
fn test_language_code_builds_and_returns_a_usable_language()
-> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("numbers")
        .token("number", "0")
        .rule("value", vec!["number"])
        .start("value")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar)?;
    let table = build_lr1_automaton(&grammar, &sets)?
        .normalize_eof_to_zero()
        .with_detected_goto_indexing();
    let code = LanguageBuilder::new(grammar, table).generate_language_code();

    let mut grammar = GrammarBuilder::new("sums")
        .token("number", "[0-9]+")
        .token("plus", "+")
        .rule("sum", vec!["number"])
        .rule("sum", vec!["sum", "plus", "number"])
        .start("sum")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar)?;
    let table = build_lr1_automaton(&grammar, &sets)?
        .normalize_eof_to_zero()
        .with_detected_goto_indexing();
    let mut generator = StaticLanguageGenerator::new(grammar, table);
    let sums = generator.generate_language_code().to_string();
    generator.compress_tables()?;
    let packed_sums = generator.generate_language_code().to_string();
    assert_ne!(sums, packed_sums);

    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("no repository root")?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("adze-language-code-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&path)?;
    std::fs::create_dir(path.join("src"))?;
    let manifest = format!(
        r#"[package]
name = "adze-language-code-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
adze = {{ path = {:?} }}
"#,
        repository.join("runtime"),
    );
    std::fs::write(path.join("Cargo.toml"), manifest)?;
    std::fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock"))?;
    std::fs::write(path.join("src/generated.rs"), code.to_string())?;
    std::fs::write(path.join("src/sums.rs"), sums)?;
    std::fs::write(path.join("src/packed_sums.rs"), packed_sums)?;
    std::fs::write(path.join("src/main.rs"), CONSUMER)?;

    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("language-code-consumer");
    // The fixture needs `adze`, whose dependencies this package does not all
    // share. Let Cargo download the locked versions that a package-only test run
    // has not fetched. Without network access, run `cargo fetch` first.
    let output = std::process::Command::new(env!("CARGO"))
        .args(["run", "--manifest-path"])
        .arg(path.join("Cargo.toml"))
        .current_dir(&path)
        .env("CARGO_TARGET_DIR", target)
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "fixture retained at {}\nstdout:\n{stdout}\nstderr:\n{}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("version="), "{stdout}");
    std::fs::remove_dir_all(path)?;
    Ok(())
}
