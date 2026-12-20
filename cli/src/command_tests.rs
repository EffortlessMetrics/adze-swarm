//! Exercise the same Clap definitions that the installed binary uses.

use super::{Cli, Commands, DoctorOutputFormat, OutputFormat};
use clap::{CommandFactory, Parser, ValueEnum, error::ErrorKind};
use std::path::Path;

#[test]
fn parse_check_subcommand() {
    let cli = Cli::try_parse_from(["adze", "check", "grammar.rs"]).unwrap();
    assert!(!cli.verbose);
    match cli.command {
        Commands::Check { grammar } => {
            assert_eq!(grammar.to_str().unwrap(), "grammar.rs");
        }
        _ => panic!("expected Check command"),
    }
}

#[test]
fn parse_stats_subcommand() {
    let cli = Cli::try_parse_from(["adze", "stats", "my_grammar.rs"]).unwrap();
    match cli.command {
        Commands::Stats { grammar } => {
            assert_eq!(grammar.to_str().unwrap(), "my_grammar.rs");
        }
        _ => panic!("expected Stats command"),
    }
}

#[test]
fn parse_version_subcommand() {
    let cli = Cli::try_parse_from(["adze", "version"]).unwrap();
    assert!(matches!(cli.command, Commands::Version));
}

#[test]
fn parse_verbose_flag_global() {
    let cli = Cli::try_parse_from(["adze", "-v", "version"]).unwrap();
    assert!(cli.verbose);
}

#[test]
fn parse_init_with_output() {
    let cli = Cli::try_parse_from(["adze", "init", "my-lang", "-o", "/tmp/out"]).unwrap();
    match cli.command {
        Commands::Init { name, output } => {
            assert_eq!(name, "my-lang");
            assert_eq!(output.unwrap().to_str().unwrap(), "/tmp/out");
        }
        _ => panic!("expected Init command"),
    }
}

#[test]
fn parse_build_defaults() {
    let cli = Cli::try_parse_from(["adze", "build"]).unwrap();
    match cli.command {
        Commands::Build {
            path,
            output,
            watch,
        } => {
            assert_eq!(path.to_str().unwrap(), ".");
            assert!(output.is_none());
            assert!(!watch);
        }
        _ => panic!("expected Build command"),
    }
}

#[test]
fn parse_build_with_watch() {
    let cli = Cli::try_parse_from([
        "adze",
        "build",
        "src/",
        "--watch",
        "--output",
        "my artifacts",
    ])
    .unwrap();
    match cli.command {
        Commands::Build {
            path,
            output,
            watch,
        } => {
            assert_eq!(path.to_str().unwrap(), "src/");
            assert_eq!(output.as_deref(), Some(Path::new("my artifacts")));
            assert!(watch);
        }
        _ => panic!("expected Build command"),
    }
}

#[test]
fn parse_parse_command_full() {
    let cli = Cli::try_parse_from([
        "adze",
        "parse",
        "gram.rs",
        "input.txt",
        "--format",
        "json",
        "--dynamic",
        "--symbol",
        "my_lang",
    ])
    .unwrap();
    match cli.command {
        Commands::Parse {
            grammar,
            input,
            dynamic,
            symbol,
            format,
        } => {
            assert_eq!(grammar.to_str().unwrap(), "gram.rs");
            assert_eq!(input.to_str().unwrap(), "input.txt");
            assert!(matches!(format, OutputFormat::Json));
            assert!(dynamic);
            assert_eq!(symbol, "my_lang");
        }
        _ => panic!("expected Parse command"),
    }
}

#[test]
fn parse_parse_command_accepts_output_alias_and_document_json() {
    let cli = Cli::try_parse_from([
        "adze",
        "parse",
        "gram.rs",
        "input.txt",
        "--output",
        "document-json",
    ])
    .unwrap();
    match cli.command {
        Commands::Parse { format, .. } => {
            assert!(matches!(format, OutputFormat::DocumentJson));
        }
        _ => panic!("expected Parse command"),
    }
}

#[test]
fn parse_test_with_update() {
    let cli = Cli::try_parse_from(["adze", "test", "--update"]).unwrap();
    match cli.command {
        Commands::Test { path, update } => {
            assert_eq!(path.to_str().unwrap(), ".");
            assert!(update);
        }
        _ => panic!("expected Test command"),
    }
}

#[test]
fn parse_doc_subcommand() {
    let cli = Cli::try_parse_from(["adze", "doc", "grammar.rs", "-o", "docs.md"]).unwrap();
    match cli.command {
        Commands::Doc { grammar, output } => {
            assert_eq!(grammar.to_str().unwrap(), "grammar.rs");
            assert_eq!(output.unwrap().to_str().unwrap(), "docs.md");
        }
        _ => panic!("expected Doc command"),
    }
}

#[test]
fn parse_check_missing_arg_fails() {
    assert_eq!(
        Cli::try_parse_from(["adze", "check"]).unwrap_err().kind(),
        ErrorKind::MissingRequiredArgument
    );
}

#[test]
fn parse_stats_missing_arg_fails() {
    assert_eq!(
        Cli::try_parse_from(["adze", "stats"]).unwrap_err().kind(),
        ErrorKind::MissingRequiredArgument
    );
}

#[test]
fn parse_unknown_subcommand_fails() {
    assert_eq!(
        Cli::try_parse_from(["adze", "foobar"]).unwrap_err().kind(),
        ErrorKind::InvalidSubcommand
    );
}

#[test]
fn parse_no_subcommand_fails() {
    assert!(Cli::try_parse_from(["adze"]).is_err());
}

#[test]
fn parse_doctor_defaults_and_json() {
    let cli = Cli::try_parse_from(["adze", "doctor"]).unwrap();
    let Commands::Doctor { path, format } = cli.command else {
        panic!("expected doctor");
    };
    assert_eq!(path, Path::new("."));
    assert!(matches!(format, DoctorOutputFormat::Text));

    let cli = Cli::try_parse_from([
        "adze",
        "doctor",
        "--path",
        "my grammar/Cargo.toml",
        "--format",
        "json",
        "-v",
    ])
    .unwrap();
    assert!(cli.verbose);
    let Commands::Doctor { path, format } = cli.command else {
        panic!("expected doctor");
    };
    assert_eq!(path, Path::new("my grammar/Cargo.toml"));
    assert!(matches!(format, DoctorOutputFormat::Json));
    assert_eq!(
        Cli::try_parse_from(["adze", "doctor", "--format", "tree"])
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidValue
    );
}

#[test]
fn parse_defaults_and_projection_names() {
    let cli = Cli::try_parse_from(["adze", "parse", "grammar.rs", "input.txt"]).unwrap();
    let Commands::Parse {
        format,
        dynamic,
        symbol,
        ..
    } = cli.command
    else {
        panic!("expected parse");
    };
    assert!(matches!(format, OutputFormat::Tree));
    assert!(!dynamic);
    assert_eq!(symbol, "language");

    let formats = [
        "tree",
        "json",
        "sexp",
        "dot",
        "document-json",
        "tree-json",
        "diagnostics-json",
        "ambiguity-json",
    ];
    assert_eq!(OutputFormat::value_variants().len(), formats.len());
    for flag in ["-f", "--format", "--output"] {
        for name in formats {
            let cli = Cli::try_parse_from(["adze", "parse", "grammar.rs", "input.txt", flag, name])
                .unwrap();
            let Commands::Parse { format, .. } = cli.command else {
                panic!("expected parse");
            };
            assert_eq!(format.cli_name(), name);
        }
    }
}

#[test]
fn packaged_command_table_matches_clap() {
    let mut cli = Cli::command();
    cli.build();
    let mut rows = Vec::new();
    for cmd in std::iter::once(&cli).chain(cli.get_subcommands()) {
        let usage = cmd.clone().render_usage().to_string();
        let usage = usage.strip_prefix("Usage: ").unwrap();
        let mut options = Vec::new();
        for arg in cmd.get_arguments().filter(|arg| !arg.is_positional()) {
            // The root row lists common flags once.
            if cmd.get_name() != cli.get_name() && (arg.is_global_set() || arg.get_id() == "help") {
                continue;
            }
            let mut display = match arg.get_short() {
                Some(short) => format!("`-{short}, {arg}`"),
                None => format!("`{arg}`"),
            };
            for alias in arg.get_visible_aliases().unwrap_or_default() {
                display.push_str(&format!(" (alias `--{alias}`)"));
            }
            options.push(display);
        }
        if options.is_empty() {
            options.push("—".to_string());
        }
        rows.push(format!("| `{usage}` | {} |", options.join(", ")));
    }
    let table = include_str!("../README.md")
        .lines()
        .skip_while(|line| *line != "| Invocation | Options |")
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .collect::<Vec<_>>();
    assert_eq!(
        table,
        rows,
        "Review the CLI change and update cli/README.md if intended:\n{}",
        rows.join("\n")
    );
}
