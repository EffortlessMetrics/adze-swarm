//! The CLI has already resolved these inputs. Reopening the root could
//! select a different module and invalidate the set of protected sources.
use adze_tool::pure_rust_builder::{
    BuildOptions, build_parser_for_crate, build_parser_from_expanded_file,
};
use std::{fs, path::Path};

const GRAMMAR: &str = r#"
#[adze::grammar("choice")]
pub mod choice {
    #[adze::language]
    pub struct Choice {
        #[adze::leaf(text = "yes")]
        pub yes: (),
    }
}
"#;

fn options(output: &Path) -> BuildOptions {
    BuildOptions {
        out_dir: output.to_string_lossy().into_owned(),
        compress_tables: true,
        emit_artifacts: false,
    }
}

#[test]
fn expanded_input_uses_only_the_supplied_bodies_and_the_regular_pipeline() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("lib.rs");
    let source = format!("pub mod rules {{ {GRAMMAR} }} const TEXT: &str = \"mod missing;\";");
    fs::write(&root, &source)?;
    let regular = build_parser_for_crate(&root, options(&temp.path().join("regular")))?;
    assert_eq!(regular.len(), 1);
    let file = syn::parse_file(&source)?;
    fs::write(&root, GRAMMAR.replace("choice", "different"))?;
    let result =
        build_parser_from_expanded_file(&root, &file, options(&temp.path().join("expanded")))?;
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].grammar_name, "choice");
    assert_eq!(result[0].parser_code, regular[0].parser_code);
    assert_eq!(result[0].node_types_json, regular[0].node_types_json);
    // The on-disk module includes the generated header and formatted Rust.
    assert_eq!(
        fs::read(&result[0].parser_path)?,
        fs::read(&regular[0].parser_path)?
    );
    Ok(())
}

#[test]
fn an_unresolved_child_cannot_silently_drop_a_grammar_or_overwrite_a_parser() -> anyhow::Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("lib.rs");
    let old = temp.path().join("grammar_choice/parser_choice.rs");
    fs::create_dir_all(temp.path().join("grammar_choice"))?;
    for declaration in [
        "mod missing;",
        "mod parent { mod missing; }",
        "fn profile() { #[path=\"helper.rs\"] mod missing; }",
        "const A: () = { #[path=\"helper.rs\"] mod missing; };",
        "mod parent { fn helper() { #[path=\"helper.rs\"] mod missing; } }",
    ] {
        let file = syn::parse_file(&format!("{GRAMMAR}\n{declaration}"))?;
        fs::write(&old, "previous parser")?;
        let error = build_parser_from_expanded_file(&root, &file, options(temp.path()))
            .expect_err("every external module needs a body");
        assert!(error.to_string().contains("missing"), "{error:#}");
        assert_eq!(fs::read_to_string(&old)?, "previous parser");
        assert_eq!(fs::read_dir(temp.path().join("grammar_choice"))?.count(), 1);
    }
    Ok(())
}

#[test]
fn an_invalid_later_grammar_still_fails_before_any_output() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let second = GRAMMAR
        .replace("choice", "other")
        .replace("text = \"yes\"", "pattern = \"[0-9a-f]+(-[0-9a-f]+)*\"");
    let file = syn::parse_file(&format!("{GRAMMAR}\n{second}"))?;
    let output = temp.path().join("generated");
    let error =
        build_parser_from_expanded_file(&temp.path().join("lib.rs"), &file, options(&output))
            .expect_err("unsupported compound pattern");
    assert!(format!("{error:#}").contains("[0-9a-f]"), "{error:#}");
    assert!(!output.exists());
    Ok(())
}
