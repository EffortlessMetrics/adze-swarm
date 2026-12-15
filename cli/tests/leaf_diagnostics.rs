//! The tool sees grammar attributes before the Rust macro can diagnose them.

use std::fs;

use assert_cmd::cargo::cargo_bin_cmd;

#[test]
fn test_missing_leaf_comma_reports_the_starter_declaration_and_preserves_the_parser() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(dir.path())
        .args(["init", "calc"])
        .assert()
        .success();
    let project = dir.path().join("calc");
    let source = project.join("src/grammar.rs");
    let parser = project.join("target/adze-build/grammar_calc/parser_calc.rs");
    let valid = fs::read_to_string(&source).unwrap();
    let broken = valid.replacen(", try_transform", " try_transform", 1);
    assert_ne!(valid, broken);
    let (index, line) = broken
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("try_transform"))
        .unwrap();
    let column = line.find("try_transform").unwrap() + 1;
    let location = format!("grammar.rs:{}:{column}", index + 1);

    let build = || {
        cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(["build", "."])
            .assert()
            .success();
    };
    build();
    let before = fs::read(&parser).unwrap();
    fs::write(&source, &broken).unwrap();
    for args in [["check", "src/grammar.rs"], ["build", "."]] {
        let failed = cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        for message in [&location, "adze::leaf", "Expr::Number", "expected `,`"] {
            assert!(stderr.contains(message), "missing {message:?}: {stderr}");
        }
        assert!(!stderr.contains("Symbol 'i32'"), "{stderr}");
        assert!(!stderr.contains("grammar.js"), "{stderr}");
        assert_eq!(fs::read(&parser).unwrap(), before);
        assert_eq!(fs::read_to_string(&source).unwrap(), broken);
    }
    fs::write(&source, valid).unwrap();
    build();
}

#[test]
fn test_malformed_operator_leaf_cannot_become_an_ordinary_field() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("syntax.rs");
    let grammar = r#"
        #[adze::grammar("words")]
        mod words {
            #[adze::language]
            enum Expr {
                Word(#[adze::leaf(text = "word")] ()),
                #[adze::prec_left(1)]
                Add(Box<Expr>, #[adze::leaf(text = "+" transform = |_| ())] (), Box<Expr>),
            }
        }
    "#;
    fs::write(&file, grammar).unwrap();
    let failed = cargo_bin_cmd!("adze")
        .arg("check")
        .arg(&file)
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    for message in ["syntax.rs:8:", "adze::leaf", "Expr::Add", "expected `,`"] {
        assert!(stderr.contains(message), "missing {message:?}: {stderr}");
    }
    fs::write(&file, grammar.replace(" transform", ", transform")).unwrap();
    cargo_bin_cmd!("adze")
        .arg("check")
        .arg(file)
        .assert()
        .success();
}

#[test]
fn test_ambiguous_inlined_declarations_never_guess_a_filename() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("lib.rs");
    fs::write(&root, "mod first; mod other;").unwrap();
    let grammar = r#"
        #[adze::grammar("left")]
        mod grammar {
            #[adze::language]
            pub struct Token {
                #[adze::leaf(pattern = "[a-z]+" transform = |s| s.to_owned())]
                pub word: String,
            }
        }
    "#;
    fs::write(dir.path().join("first.rs"), grammar).unwrap();
    let other = grammar.replace("left", "also");
    for (second, unique) in [(other.clone(), false), (other.replace("a-z", "A-Z"), true)] {
        // Same token and offset in both files. Only the second case has a
        // unique match for the entire malformed declaration.
        fs::write(dir.path().join("other.rs"), second).unwrap();
        let failed = cargo_bin_cmd!("adze")
            .arg("check")
            .arg(&root)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        for message in [
            "left",
            "Token",
            "field `word`",
            "adze::leaf",
            "expected `,`",
        ] {
            assert!(stderr.contains(message), "missing {message:?}: {stderr}");
        }
        assert!(!stderr.contains("other.rs:"), "{stderr}");
        assert_eq!(stderr.contains("first.rs:6:"), unique, "{stderr}");
    }
}
