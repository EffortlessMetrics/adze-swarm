//! Entry point for the local, generated arithmetic playground.
use adze_playground::{PlaygroundBuilder, PlaygroundFeature};
use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "adze-playground",
    version,
    about = "Explore Adze's bundled arithmetic parser locally"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Args)]
struct SessionOptions {
    /// Earlier prototypes advertised this option without loading the file.
    #[arg(short, long, hide = true)]
    grammar: Option<PathBuf>,
    /// Load a JSON test array or an exported session
    #[arg(short, long)]
    tests: Option<PathBuf>,
}

impl SessionOptions {
    fn builder(self) -> PlaygroundBuilder {
        let mut builder = PlaygroundBuilder::new();
        if let Some(grammar) = self.grammar {
            builder = builder.grammar(grammar.to_string_lossy());
        }
        if let Some(tests) = self.tests {
            builder = builder.tests(tests);
        }
        builder
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Subcommand)]
enum Commands {
    /// Parse arithmetic expressions in an interactive terminal
    Cli(SessionOptions),
    /// Open a local server for inspecting expressions and their syntax trees
    Web {
        #[command(flatten)]
        session: SessionOptions,
        /// Loopback port (use 0 to select an available port)
        #[arg(short, long, default_value_t = 8080)]
        port: u16,
    },
    /// Check saved arithmetic tests. Unmet expectations return a nonzero status.
    Test {
        #[arg(short, long, hide = true)]
        grammar: Option<PathBuf>,
        /// A JSON test array or an exported session
        #[arg(short, long)]
        tests: PathBuf,
        #[arg(short, long, value_enum, default_value = "text")]
        format: Format,
    },
    #[command(hide = true)]
    Analyze {
        #[arg(short, long)]
        grammar: Option<PathBuf>,
        #[arg(short, long)]
        format: Option<String>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Commands::Cli(session) => session
            .builder()
            .feature(PlaygroundFeature::CliInterface)
            .build(),
        Commands::Web { session, port } => session
            .builder()
            .feature(PlaygroundFeature::WebInterface(port))
            .build(),
        Commands::Test {
            grammar,
            tests,
            format,
        } => SessionOptions {
            grammar,
            tests: Some(tests),
        }
        .builder()
        .session()?
        .check_tests(matches!(format, Format::Json)),
        Commands::Analyze { .. } => bail!(
            "Grammar analysis is unavailable here. Use `adze check <grammar.rs>` to check your grammar."
        ),
    }
}
