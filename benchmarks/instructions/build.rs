//! Import the published grammars that `src/main.rs` parses with.

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_json};
use anyhow::Context;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").context("OUT_DIR is unset")?);
    let mut modules = String::new();
    for name in ["css", "java", "json", "lua", "python"] {
        let variable = format!("ADZE_GRAMMAR_{}", name.to_uppercase());
        println!("cargo::rerun-if-env-changed={variable}");
        let grammar = std::env::var_os(&variable).with_context(|| {
            format!("{variable} is unset: run scripts/count-parse-instructions.py")
        })?;
        let directory = out.join(name);
        std::fs::create_dir_all(&directory)?;
        let built = build_parser_from_grammar_json(
            &PathBuf::from(grammar),
            BuildOptions {
                out_dir: directory.display().to_string(),
                emit_artifacts: false,
                compress_tables: true,
            },
        )
        .with_context(|| format!("cannot import the {name} grammar"))?;
        modules.push_str(&format!(
            "#[allow(warnings, clippy::all)]\nmod {name} {{ include!({:?}); }}\n",
            built.parser_path
        ));
    }
    std::fs::write(out.join("grammars.rs"), modules)?;
    Ok(())
}
