//! An error in a grammar definition names the file, line and column, so that
//! a build can show the source line under it.

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate};

const GRAMMAR: &str = r#"#[adze::grammar("demo")]
pub mod grammar {
    #[adze::language]
    pub struct Program {
        pub items: Vec<Item>,
    }
    pub enum Item {
        Number(#[adze::leaf(pattern = "[0-9]+")] String),
        Name(Name),
    }
    pub struct Name {
        #[adze::leaf(pattern = "[a-z]+")]
        text: String,
    }
}
"#;

/// The whole error for the grammar with `old` replaced by `new`.
fn error(old: &str, new: &str) -> String {
    assert_eq!(GRAMMAR.matches(old).count(), 1, "{old}");
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    std::fs::write(&root, GRAMMAR.replace(old, new)).unwrap();
    let options = BuildOptions {
        out_dir: directory.path().display().to_string(),
        emit_artifacts: false,
        compress_tables: true,
    };
    let error = match build_parser_for_crate(&root, options) {
        Ok(_) => panic!("{new} is accepted"),
        Err(error) => format!("{error:#}"),
    };
    error.replace(&root.display().to_string(), "lib.rs")
}

#[test]
fn every_refused_definition_has_a_place() {
    let field = "        Name(Name),";
    let last = "        text: String,\n    }\n";
    let second = |item: &str| format!("{last}{item}\n");
    for (old, new, place, reason) in [
        (
            field,
            "        Name(&Name),".to_owned(),
            "9:14",
            "a field cannot have this type",
        ),
        (
            field,
            "        Name([Name; 2]),".to_owned(),
            "9:14",
            "a field cannot have this type",
        ),
        (
            field,
            "        Name(super::Name),".to_owned(),
            "9:14",
            "without a path",
        ),
        (
            field,
            "        Pair { a: Name, b: Option<Option<Name>> },".to_owned(),
            "9:28",
            "an `Option` cannot hold another one directly",
        ),
        (
            field,
            "        #[adze::prec_left(40000)] Name(Name),".to_owned(),
            "9:9",
            "precedence level 40000 is out of range",
        ),
        (
            field,
            "        #[adze::prec_left(4294967295)] Name(Name),".to_owned(),
            "9:9",
            "precedence level 4294967295 is out of range",
        ),
        (
            "    pub struct Name {",
            "    #[adze::word]\n    pub struct Name {\n        #[adze::word]".to_owned(),
            "13:9",
            "this is a second `#[adze::word]`",
        ),
        (
            last,
            second(
                "    pub struct Program_items_vec_contents {\n        #[adze::leaf(text = \"q\")]\n        q: (),\n    }",
            ),
            "15:16",
            "two declarations need a rule named 'Program_items_vec_contents'",
        ),
        (
            last,
            second(
                "    #[adze::extra]\n    #[adze::external]\n    pub struct Gap {\n        #[adze::leaf(text = \" \")]\n        gap: (),\n    }",
            ),
            "17:16",
            "a token of the external scanner cannot have a rule of the same name",
        ),
        (
            "    pub struct Name {",
            "    #[adze::word]\n    pub struct Pair {\n        a: Name,\n        b: Name,\n    }\n    pub struct Name {".to_owned(),
            "11:5",
            "`#[adze::word]` must be on a type or field with one `text` or `pattern`",
        ),
        (
            last,
            second("    #[adze::external]\n    #[adze::word]\n    pub struct Gap;"),
            "16:5",
            "`#[adze::word]` must be on a type or field with one `text` or `pattern`",
        ),
        (
            last,
            second(
                "    #[adze::extra]\n    pub struct Space {\n        #[adze::leaf(text = \" \")]\n        space: (),\n    }\n    #[adze::extra]\n    pub struct Note {\n        text: Option<Name>,\n    }",
            ),
            "21:16",
            "a type marked `#[adze::extra]` must read exactly one token",
        ),
    ] {
        let error = error(old, &new);
        assert!(
            error.contains(&format!("lib.rs:{place}: grammar `demo`, ")),
            "{error}"
        );
        assert!(error.contains(reason), "{error}");
    }
}

/// Without one certain place, the error names none.
#[test]
fn an_ambiguous_word_has_no_place() {
    let error = error(
        "    pub struct Name {",
        "    #[adze::word]
    pub struct Pair {
        a: Name,
        b: Name,
    }
    pub enum Other {
        #[adze::word]
        Both(Name, Name),
    }
    pub struct Name {",
    );
    assert!(error.contains("must bind one terminal"), "{error}");
    assert!(!error.contains("grammar `demo`, "), "{error}");
}
