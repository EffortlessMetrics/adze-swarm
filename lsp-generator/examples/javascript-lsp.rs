//! Inspect the LSP templates for the advisory JavaScript grammar.
//! See the crate README for the command that emits grammar.ir.json.
use adze_lsp_generator::LspBuilder;
use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
struct Args {
    /// The JavaScript fixture's grammar.ir.json.
    grammar: PathBuf,
    /// Output directory for the prototype files.
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    LspBuilder::new("javascript")
        .version("1.0.0")
        .grammar_path(args.grammar)
        .output_dir(args.output)
        .feature("all")
        .build()
}
