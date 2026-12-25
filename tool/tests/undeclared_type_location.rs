//! A field whose type is not declared in the grammar module must stop
//! generation at that type, in the author's file, before any parser changes.

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate};
use std::{fs, path::Path};

fn options(dir: &Path) -> BuildOptions {
    BuildOptions {
        out_dir: dir.to_str().unwrap().into(),
        emit_artifacts: false,
        compress_tables: true,
    }
}

const VALID: &str = r#"
#[adze::grammar("policy")]
pub mod grammar {
    #[adze::language]
    pub struct Policy {
        #[adze::leaf(text = "retry")]
        _keyword: (),
        pub backoff: Option<Backoff>,
    }
    pub struct Backoff {
        #[adze::leaf(pattern = r"\d+")]
        pub seconds: String,
    }
    pub enum Mode {
        Fixed(Box<Backoff>),
    }
}
"#;

#[test]
fn test_undeclared_field_type_reports_file_line_column_and_owner() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    fs::write(&root, VALID)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    assert_eq!(built.len(), 1);
    let original = fs::read(&built[0].parser_path)?;

    for (from, to, owner) in [
        (
            "pub backoff: Option<Backoff>",
            "pub backoff: Option<MissingBackoff>",
            "`Policy`, field `backoff`",
        ),
        (
            "Fixed(Box<Backoff>)",
            "Fixed(Box<MissingBackoff>)",
            "`Mode::Fixed`",
        ),
    ] {
        let broken = VALID.replace(from, to);
        let (index, line) = broken
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("MissingBackoff"))
            .unwrap();
        let location = format!(
            "{}:{}:{}:",
            root.display(),
            index + 1,
            line.find("MissingBackoff").unwrap() + 1
        );
        fs::write(&root, &broken)?;
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            panic!("undeclared type admitted for {owner}")
        };
        let message = format!("{error:#}");
        for part in [
            location.as_str(),
            "grammar `policy`",
            owner,
            "type `MissingBackoff` is not declared in this grammar module",
        ] {
            assert!(message.contains(part), "missing {part:?} from {message:?}");
        }
        // The old report named generated helper symbols and internal stages.
        for internal in ["grammar.js", "JSON", "_vec_contents"] {
            assert!(!message.contains(internal), "{internal:?} in {message:?}");
        }
        assert_eq!(fs::read(&built[0].parser_path)?, original);
    }

    fs::write(&root, VALID)?;
    build_parser_for_crate(&root, options(&out))?;
    Ok(())
}
