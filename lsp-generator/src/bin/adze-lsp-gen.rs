// Prototype CLI tool for experimenting with LSP server generation from Adze grammars.

use adze_lsp_generator::{LspBuilder, LspConfig};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "adze-lsp-gen")]
#[command(
    about = "Write prototype LSP files for inspection from an Adze grammar",
    long_about = None
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Write prototype files without compiling or running a language server
    Generate {
        /// Name of the language server
        #[arg(short, long)]
        name: String,

        /// Path to grammar.ir.json (serialized adze_ir::Grammar)
        #[arg(short, long)]
        grammar: PathBuf,

        /// Directory where generated files will be created or overwritten
        #[arg(short, long, default_value = "./lsp-output")]
        output: PathBuf,

        /// Version of the server
        #[arg(short, long, default_value = "0.1.0")]
        version: String,

        /// Include the completion template
        #[arg(long)]
        completion: bool,

        /// Include the hover template
        #[arg(long)]
        hover: bool,

        /// Include the diagnostics template
        #[arg(long)]
        diagnostics: bool,

        /// Include all three feature templates
        #[arg(long)]
        all_features: bool,
    },

    /// Reserved configuration mode. Use generate to supply a grammar
    FromConfig {
        /// Path to config file
        #[arg(short, long)]
        config: PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Generate {
            name,
            grammar,
            output,
            version,
            completion,
            hover,
            diagnostics,
            all_features,
        } => {
            let mut builder = LspBuilder::new(name)
                .version(version)
                .grammar_path(grammar)
                .output_dir(output);

            if all_features {
                builder = builder.feature("all");
            } else {
                if completion {
                    builder = builder.feature("completion");
                }
                if hover {
                    builder = builder.feature("hover");
                }
                if diagnostics {
                    builder = builder.feature("diagnostics");
                }
            }

            builder.build()?;
        }

        Commands::FromConfig { config } => {
            let contents = std::fs::read_to_string(&config)
                .with_context(|| format!("failed to read {}", config.display()))?;
            let _: LspConfig = serde_json::from_str(&contents)
                .with_context(|| format!("failed to parse {}", config.display()))?;
            bail!(
                "from-config cannot generate files because LspConfig has no grammar path. \
                 Use `adze-lsp-gen generate --name <NAME> --grammar <grammar.ir.json>`."
            );
        }
    }

    Ok(())
}
