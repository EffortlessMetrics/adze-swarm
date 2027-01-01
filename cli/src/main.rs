//! Command-line tools for creating, building and inspecting Adze grammars.
//!
//! Run `adze --help` for the installed commands and `adze <command> --help`
//! for the options and defaults of a specific command.

use adze_tool::pure_rust_builder::{BuildOptions, BuildResult};
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use colored::Colorize;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

mod doctor;
mod doctor_report;
mod grammar_analysis;
mod grammar_docs;
mod grammar_output;
mod grammar_source;
mod nesting;
mod parse_diagnostics;
mod runner_build_dir;
mod runner_build_inputs;
mod runner_cache;
mod runner_cache_io;
mod runner_cache_store;
mod runner_custody;
mod runner_invocation;
mod runner_output;
#[cfg(windows)]
mod runner_private_root_windows;
#[cfg(target_os = "linux")]
mod runner_process;
mod runner_protocol;
mod static_grammar;
// Warden custody is Linux-only; on other platforms its entry points are
// stubs, so the shared protocol/codec surface is dead there by design.
#[allow(dead_code)]
mod runner_warden;
#[cfg(windows)]
mod runner_windows;
#[cfg(windows)]
mod runner_windows_handles;
#[cfg(windows)]
mod runner_windows_request;

use grammar_analysis::analyze_grammar_file;

/// Adze CLI
#[derive(Parser, Debug)]
#[command(name = "adze")]
#[command(about = "Adze CLI - Tools for grammar development")]
#[command(author, version, long_about = None)]
pub(crate) struct Cli {
    /// Write Adze debug logs to stderr unless RUST_LOG sets a filter
    #[arg(short, long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Commands {
    /// Initialize a new Adze grammar project
    Init {
        /// Name of the grammar (single directory name; existing non-empty directories are refused)
        name: String,
        /// Parent directory for the new project (defaults to the current directory)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Build grammar parsers
    Build {
        /// Path to the grammar file or project directory (a directory uses
        /// src/lib.rs, src/main.rs, or src/grammar.rs as its entrypoint)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Output directory for generated parser artifacts (defaults to
        /// target/adze-build inside the project)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Watch for changes and rebuild automatically
        #[arg(short, long)]
        watch: bool,
    },

    /// Parse an input file with a Rust grammar
    Parse {
        /// Rust file declaring one top-level grammar, e.g. src/grammar.rs in a starter
        grammar: PathBuf,
        /// Input file to parse
        input: PathBuf,
        /// Choose the representation written to stdout
        #[arg(short, long, visible_alias = "output", default_value = "tree")]
        format: OutputFormat,
        /// Dynamic parsing is unavailable. Requests fail before loading a library.
        #[arg(long)]
        dynamic: bool,
        /// Reserved for dynamic loading. Ignored during static parsing.
        #[arg(long, default_value = "language")]
        symbol: String,
    },

    /// Run cargo test in a grammar project
    Test {
        /// Path to the grammar project directory or its Cargo.toml (defaults to the current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Update test snapshots (sets INSTA_UPDATE=always for the cargo test run)
        #[arg(short, long)]
        update: bool,
    },

    /// Render Markdown for validated Adze grammar modules
    Doc {
        /// Rust grammar file or crate entry point (for example, src/lib.rs)
        grammar: PathBuf,
        /// Markdown file (creates parent directories, defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Check Rust grammar syntax and construct the parser without running Cargo
    Check {
        /// Rust grammar file or crate entry point, e.g. src/lib.rs
        grammar: PathBuf,
    },

    /// Show state, symbol and conflict counts for each grammar
    Stats {
        /// Rust grammar file or crate entry point, e.g. src/lib.rs
        grammar: PathBuf,
    },

    /// Show version information
    Version,

    /// Run read-only setup diagnostics for a project (never builds, installs, or writes files)
    Doctor {
        /// Path to the project directory or its Cargo.toml (defaults to the current directory)
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Output format
        #[arg(long, value_enum, default_value = "text")]
        format: DoctorOutputFormat,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub(crate) enum DoctorOutputFormat {
    /// Human-readable checks and next steps
    Text,
    /// Machine-readable setup report (adze.doctor.v1)
    Json,
}

#[derive(clap::ValueEnum, Clone, Debug)]
pub(crate) enum OutputFormat {
    /// Selected syntax tree for human inspection
    Tree,
    /// Full document, equivalent to document-json
    Json,
    /// Selected tree as an S-expression
    Sexp,
    /// Selected tree as a Graphviz graph
    Dot,
    /// Full document including outcome, tree and diagnostics (adze.document.v1)
    #[value(name = "document-json")]
    DocumentJson,
    /// Selected tree (adze.tree.v1)
    #[value(name = "tree-json")]
    TreeJson,
    /// Parse diagnostics (adze.diagnostics.v1)
    #[value(name = "diagnostics-json")]
    DiagnosticsJson,
    /// Retained ambiguity summaries (adze.ambiguity.v1)
    #[value(name = "ambiguity-json")]
    AmbiguityJson,
}

impl OutputFormat {
    fn cli_name(&self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::Json => "json",
            Self::Sexp => "sexp",
            Self::Dot => "dot",
            Self::DocumentJson => "document-json",
            Self::TreeJson => "tree-json",
            Self::DiagnosticsJson => "diagnostics-json",
            Self::AmbiguityJson => "ambiguity-json",
        }
    }

    fn is_document_projection(&self) -> bool {
        matches!(
            self,
            Self::DocumentJson | Self::TreeJson | Self::DiagnosticsJson | Self::AmbiguityJson
        )
    }
}

fn main() -> Result<()> {
    #[cfg(target_os = "linux")]
    if let Some(result) = runner_warden::bootstrap_if_requested() {
        match result {
            Ok(code) => std::process::exit(code),
            Err(error) => {
                eprintln!("error: descendant warden failed: {error}");
                std::process::exit(runner_warden::WARDEN_SETUP_EXIT);
            }
        }
    }
    #[cfg(windows)]
    if let Some(result) = runner_windows::bootstrap_if_requested() {
        match result {
            Ok(code) => std::process::exit(code as i32),
            Err(error) => {
                eprintln!("error: static runner bootstrap failed: {error}");
                std::process::exit(1);
            }
        }
    }
    let result = nesting::with_parser_stack(run_cli);
    #[cfg(target_os = "linux")]
    if let Err(error) = &result
        && let Some(signal) = error
            .downcast_ref::<runner_process::CaptureError>()
            .and_then(runner_process::CaptureError::cancellation)
            .or_else(|| {
                error
                    .downcast_ref::<runner_process::Cancellation>()
                    .copied()
            })
    {
        // run_cli has unwound its runner/tempdir owners; the capture
        // boundary restored dispositions after bounded child cleanup.
        eprintln!("{error:#}");
        runner_process::exit_after_cancellation(signal);
    }
    #[cfg(windows)]
    if let Err(error) = &result
        && let Some(event) = error
            .downcast_ref::<runner_windows::CaptureError>()
            .and_then(runner_windows::CaptureError::cancellation)
            .or_else(|| {
                error
                    .downcast_ref::<runner_windows::Cancellation>()
                    .copied()
            })
    {
        // run_cli has released the temporary runner after bounded job cleanup.
        // Exit this process only; do not broadcast a console event to the shell.
        eprintln!("{error:#}");
        std::process::exit(event.exit_code());
    }
    result
}

fn run_cli() -> Result<()> {
    let cli = Cli::parse();
    // A higher log ceiling alone cannot enable messages filtered by env_logger.
    let default_filter = if cli.verbose {
        "error,adze=debug"
    } else {
        "error"
    };
    env_logger::init_from_env(env_logger::Env::default().default_filter_or(default_filter));
    log::debug!(
        "adze {} on {}-{}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH,
        std::env::consts::OS,
    );

    match cli.command {
        Commands::Init { name, output } => init_grammar(&name, output)?,
        Commands::Build {
            path,
            watch,
            output,
        } => {
            if watch {
                watch_and_build(&path, output)?;
            } else {
                build_grammar(&path, output.as_deref(), None)?;
            }
        }
        Commands::Parse {
            grammar,
            input,
            format,
            dynamic,
            symbol,
        } => parse_file(&grammar, &input, format, dynamic, &symbol)?,
        Commands::Test { path, update } => test_grammar(&path, update)?,
        Commands::Doc { grammar, output } => grammar_docs::generate(&grammar, output)?,
        Commands::Check { grammar } => check_grammar(&grammar)?,
        Commands::Stats { grammar } => show_stats(&grammar)?,
        Commands::Version => print_version(),
        Commands::Doctor { path, format } => {
            let format = match format {
                DoctorOutputFormat::Text => doctor::DoctorFormat::Text,
                DoctorOutputFormat::Json => doctor::DoctorFormat::Json,
            };
            std::process::exit(i32::from(doctor::run_doctor(&path, format)?));
        }
    }

    Ok(())
}

/// Rust keywords that cannot name a generated crate or grammar module.
const RESERVED_INIT_NAMES: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
    "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
];

/// Validate a requested project name before any filesystem effect.
///
/// The name becomes a Cargo package name, a crate name (hyphens become
/// underscores), and generated string content, so it must be a single
/// path component that is valid in all three roles.
fn validate_init_name(name: &str) -> Result<()> {
    if name.is_empty() {
        anyhow::bail!("project name must not be empty");
    }
    if name == "." || name == ".." || name.contains(['/', '\\']) {
        anyhow::bail!("project name {name:?} must be a single directory name, not a path");
    }
    let mut chars = name.chars();
    let first = chars.next().expect("non-empty name checked above");
    if !first.is_ascii_alphabetic() {
        anyhow::bail!(
            "project name {name:?} must start with a letter so it is a valid Cargo package name"
        );
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
        anyhow::bail!(
            "project name {name:?} may only contain letters, digits, hyphens, and underscores"
        );
    }
    let crate_name = name.replace('-', "_");
    if RESERVED_INIT_NAMES.contains(&crate_name.as_str()) {
        anyhow::bail!(
            "project name {name:?} is a reserved Rust keyword and cannot name a generated crate"
        );
    }
    Ok(())
}

/// Preflight state of the init destination, recorded before generation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InitPreflight {
    /// Nothing existed at the destination; the commit must not replace
    /// anything that appears afterwards.
    Absent,
    /// An empty directory existed; only that still-empty directory may be
    /// exchanged for the generated project.
    EmptyDir,
}

/// Candidate staging path for an init generation attempt.
///
/// A matching directory name is not ownership: callers must claim the path
/// exclusively and never delete a colliding preexisting path.
fn staging_candidate(output_root: &Path, name: &str, pid: u32, attempt: u32) -> PathBuf {
    if attempt == 0 {
        output_root.join(format!(".adze-init-{name}-{pid}"))
    } else {
        output_root.join(format!(".adze-init-{name}-{pid}-{attempt}"))
    }
}

/// Exclusively claim a fresh staging directory under the output root.
///
/// Uses `create_dir` (which fails when the path already exists) and advances
/// to the next candidate on collision. A colliding path keeps its contents;
/// it is never removed, on the theory that it may belong to a concurrent
/// init or to unrelated user files.
fn claim_staging_dir(output_root: &Path, name: &str, pid: u32) -> Result<PathBuf> {
    for attempt in 0..100 {
        let candidate = staging_candidate(output_root, name, pid, attempt);
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                anyhow::bail!(
                    "could not create init staging directory {}: {error}",
                    candidate.display()
                );
            }
        }
    }
    anyhow::bail!("could not claim a fresh init staging directory after 100 attempts");
}

/// Move a fully generated staging tree into its final destination.
///
/// Commit rule: the destination must still be in its recorded preflight
/// state, otherwise the generation is refused and the destination is left
/// untouched. Only the owned staging tree is ever removed, and only on
/// failure paths; the destination is never deleted or overwritten here.
fn commit_staged_project(
    staging_dir: &Path,
    project_dir: &Path,
    preflight: InitPreflight,
) -> Result<()> {
    let refuse = |reason: String| -> anyhow::Error {
        let _ = fs::remove_dir_all(staging_dir);
        anyhow::anyhow!(
            "refusing to initialize into {}: {reason}; the existing files were left untouched",
            project_dir.display()
        )
    };

    match preflight {
        InitPreflight::Absent => {
            if project_dir.symlink_metadata().is_ok() {
                return Err(refuse(
                    "a conflicting path appeared while generating the new project".to_string(),
                ));
            }
        }
        InitPreflight::EmptyDir => {
            // remove_dir only succeeds for an empty directory, so a
            // destination that filled in during generation turns this into
            // a refusal instead of a replacement.
            if let Err(error) = fs::remove_dir(project_dir) {
                return Err(refuse(format!(
                    "the destination changed while generating the new project ({error})"
                )));
            }
        }
    }

    if let Err(error) = fs::rename(staging_dir, project_dir) {
        return Err(refuse(format!(
            "could not move the new project into place ({error})"
        )));
    }
    Ok(())
}

/// Keep the project path and the command to enter it in sync.
fn init_location(dir: &Path, name: &str, project: &Path) -> (String, String) {
    let path = scaffold_display_path(project);
    // Never offer a command that changes the spelling or spans terminal
    // lines. PowerShell also treats curly single quotes as delimiters.
    if project.to_str().is_none()
        || path.chars().any(char::is_control)
        || (cfg!(windows) && path.contains(['‘', '’', '‚', '‛']))
    {
        return (
            format!("{project:?}"),
            format!("Open the {name} directory under the selected output directory."),
        );
    }
    let command = if dir == Path::new(".") {
        // A bare name can select an unrelated project through CDPATH.
        format!("cd ./{name}")
    } else if cfg!(windows) {
        format!("Set-Location -LiteralPath '{}'", path.replace('\'', "''"))
    } else {
        format!("cd '{}'", path.replace('\'', r"'\''"))
    };
    (path, command)
}

fn init_grammar(name: &str, output: Option<PathBuf>) -> Result<()> {
    // Validate everything before any filesystem effect so a refusal can
    // never truncate or partially rewrite an existing project.
    validate_init_name(name)?;

    let dir = output.unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&dir)?;
    let output_root = dir.canonicalize()?;
    let project_dir = output_root.join(name);

    let preflight = match project_dir.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => InitPreflight::Absent,
        Err(error) => {
            anyhow::bail!(
                "could not inspect init destination {}: {error}",
                project_dir.display()
            );
        }
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                anyhow::bail!(
                    "refusing to initialize into {}: path already exists and is not an empty directory",
                    project_dir.display()
                );
            }
            if fs::read_dir(&project_dir)?.next().is_some() {
                anyhow::bail!(
                    "refusing to initialize into {}: directory is not empty; move or remove the existing files first",
                    project_dir.display()
                );
            }
            InitPreflight::EmptyDir
        }
    };

    println!(
        "{} Creating new grammar project: {}",
        "✨".green(),
        name.bright_blue()
    );

    // Generate into an exclusively claimed staging sibling and commit it
    // into place only on full success, so a mid-generation failure leaves
    // no mixed project behind and never touches a colliding path.
    let staging_dir = claim_staging_dir(&output_root, name, std::process::id())?;
    if let Err(error) = generate_project_files(name, &staging_dir) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(error);
    }
    commit_staged_project(&staging_dir, &project_dir, preflight)?;

    let (location, command) = init_location(&dir, name, &project_dir);
    println!(
        "{} Project created at {}",
        "✅".green(),
        location.bright_blue()
    );
    println!("\n{}", "Next steps:".bright_yellow());
    println!("  {command}");
    println!("  cargo test");
    println!("  cargo run --example parse -- \"1 + 2 * 3\"");

    Ok(())
}

/// Write the full starter project into `project_dir` (created fresh).
fn generate_project_files(name: &str, project_dir: &Path) -> Result<()> {
    fs::create_dir_all(project_dir)?;
    fs::create_dir_all(project_dir.join("src"))?;
    fs::create_dir_all(project_dir.join("tests"))?;
    fs::create_dir_all(project_dir.join("examples"))?;

    // The generator lowercases parser filenames. Use the same spelling
    // in the grammar attribute even on case-insensitive filesystems.
    let default_lib = name.replace('-', "_");
    let grammar_name = default_lib.to_ascii_lowercase();
    // Avoid shadowing Rust's implicit crates, the runtime dependency or
    // the grammar module imported by the example and integration tests.
    let crate_name = if matches!(
        grammar_name.as_str(),
        "std" | "core" | "test" | "adze" | "grammar"
    ) || RESERVED_INIT_NAMES.contains(&grammar_name.as_str())
    {
        format!("{grammar_name}_parser")
    } else {
        grammar_name.clone()
    };
    let lib_section = if crate_name == default_lib {
        String::new()
    } else {
        format!("[lib]\nname = \"{crate_name}\"\n\n")
    };

    // Create Cargo.toml
    let dependency_block = scaffold_dependency_block()?;
    let cargo_toml = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

{lib_section}{dependency_block}

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]

[workspace]
"#
    );

    fs::write(project_dir.join("Cargo.toml"), cargo_toml)?;

    // Create build.rs
    let build_rs = r#"use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=src/grammar.rs");
    adze_tool::try_build_parsers(&PathBuf::from("src/lib.rs"))?;
    Ok(())
}
"#;

    fs::write(project_dir.join("build.rs"), build_rs)?;

    // Create example grammar
    let grammar_rs = format!(
        r#"//! {} grammar definition

#[adze::grammar("{}")]
pub mod grammar {{
    /// Arithmetic expression grammar.
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {{
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())] i32),

        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),

        #[adze::prec_left(2)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
    }}

    /// Whitespace ignored between tokens.
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {{
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }}
}}
"#,
        name, grammar_name
    );

    fs::write(project_dir.join("src/grammar.rs"), grammar_rs)?;

    // Create lib.rs
    let lib_rs = r#"#[path = "grammar.rs"]
mod grammar_file;

pub use grammar_file::grammar;
"#;

    fs::write(project_dir.join("src/lib.rs"), lib_rs)?;

    // Create example test
    let test_rs = format!(
        r#"use {}::grammar::{{self, Expr}};

#[test]
fn test_generated_parser_respects_precedence() {{
    let expr = grammar::parse("1 + 2 * 3").expect("expression should parse");

    assert_eq!(
        expr,
        Expr::Add(
            Box::new(Expr::Number(1)),
            (),
            Box::new(Expr::Mul(
                Box::new(Expr::Number(2)),
                (),
                Box::new(Expr::Number(3)),
            )),
        )
    );
}}

#[test]
fn test_bad_input_reports_diagnostics() {{
    let source = "1 + @";
    let errors = grammar::parse(source).expect_err("bad input should fail");
    let first = errors
        .first()
        .expect("bad input should produce at least one parse error");

    assert_eq!(first.byte_span(), 4..5);
    assert!(
        first.expected.iter().any(|name| name == "number"),
        "diagnostic should name the expected number token, got {{:?}}",
        first.expected
    );

    let rendered = first.display_with_source(source).to_string();
    assert!(rendered.contains("bytes 4..5"));
    assert!(rendered.contains("expected one of:"));
}}

#[test]
fn test_parse_document_exposes_recovered_document() {{
    let document = grammar::parse_document("1 +")
        .expect("parse_document should include diagnostics for incomplete input");

    assert!(document.tree().has_errors());
    assert!(!document.diagnostics().is_empty());
}}
"#,
        crate_name
    );

    fs::write(project_dir.join("tests/parse.rs"), test_rs)?;

    let example_rs = format!(
        r#"use {}::grammar;

fn main() {{
    let source = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1 + 2 * 3".to_string());

    match grammar::parse(&source) {{
        Ok(expr) => println!("{{expr:?}}"),
        Err(errors) => {{
            for error in &errors {{
                eprintln!("{{}}", error.display_with_source(&source));
            }}
            std::process::exit(1);
        }}
    }}
}}
"#,
        crate_name
    );

    fs::write(project_dir.join("examples/parse.rs"), example_rs)?;

    // Create README
    let readme = format!(
        r#"# {}

An Adze arithmetic grammar for the `{}` package. Use `{crate_name}` as the
Rust library name in your imports.

```text
Rust grammar types -> generated parser -> grammar::parse(...) -> typed Expr
```

## First Run

```bash
cargo test
cargo run --example parse -- "1 + 2 * 3"
```

The multiplication groups first. You should see the following value.

```text
Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

## Which API Should I Use?

Use the typed parser when your application wants Rust values. Try the
following snippets inside `fn main()` in an example.

```rust
let expr = {}::grammar::parse("1 + 2 * 3").expect("valid expression");
println!("{{expr:?}}");
```

Use the document parser for diagnostics and syntax ranges. A document can
contain errors even when `parse_document` returns `Ok`.

```rust
let document = {}::grammar::parse_document("1 +").expect("document with diagnostics");
for diagnostic in document.diagnostics() {{
    eprintln!("{{diagnostic}}");
}}
```

The generated example prints the typed parse result and renders parse errors
with source excerpts. The second command exits with code 1 and points at
`@` (bytes 4..5).

```bash
cargo run --example parse -- "1 + 2 * 3"
cargo run --example parse -- "1 + @"
```

## Add subtraction

Try `cargo run --example parse -- "9 - 3 - 1"`. The parser points at the first
`-` because the grammar only accepts addition and multiplication.

In `src/grammar.rs`, insert this variant between `Add` and `Mul` in `Expr`.

```rust
        #[adze::prec_left(1)]
        Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),
```

Like addition, subtraction has precedence 1 and groups from the left.
The unit value `()` matches the operator without storing its text.
Append this test to `tests/parse.rs` to check that `9 - 3` groups first.

```rust
#[test]
fn subtraction_groups_from_the_left() {{
    use Expr::{{Number, Sub}};
    let left = Sub(Box::new(Number(9)), (), Box::new(Number(3)));
    let expr = grammar::parse("9 - 3 - 1").expect("subtraction");
    assert_eq!(expr, Sub(Box::new(left), (), Box::new(Number(1))));
}}
```

Cargo rebuilds the parser when you edit the grammar. Run both commands
from the project directory.

```bash
cargo test
cargo run --example parse -- "9 - 3 - 1"
```

All four tests should pass. The example should print the nested expression.

```text
Sub(Sub(Number(9), (), Number(3)), (), Number(1))
```

## Project Layout

```text
build.rs          build-time parser generation
src/grammar.rs   annotated Rust grammar types
src/lib.rs       public generated parser module export
tests/parse.rs   typed parser and document diagnostics checks
examples/parse.rs runnable parse example
```

## License

MIT
"#,
        name, name, crate_name, crate_name
    );

    fs::write(project_dir.join("README.md"), readme)?;

    Ok(())
}

/// Resolve a build target to its grammar entrypoint file(s) and the
/// project directory that owns the default output location.
///
/// A directory uses its supported crate entrypoint (`src/lib.rs`, then
/// `src/main.rs`, then `src/grammar.rs`) so a multi-module project is built
/// once from its root, including grammars in external module files. Only a
/// directory without such an entrypoint falls back to files whose *file
/// name* contains `grammar`; matching the full path would sweep in
/// unrelated files whenever an ancestor directory contains that word.
fn resolve_build_roots(path: &Path) -> Result<(Vec<PathBuf>, PathBuf)> {
    let target = absolute_path(path)?;
    if target.is_file() {
        grammar_source::refuse_tree_sitter_grammar(&target)?;
        if target.extension().is_none_or(|ext| ext != "rs") {
            anyhow::bail!(
                "Build target must be a Rust grammar file or project directory: {}",
                target.display()
            );
        }
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        let base = if parent.file_name().is_some_and(|name| name == "src") {
            parent.parent().unwrap_or(parent).to_path_buf()
        } else {
            parent.to_path_buf()
        };
        return Ok((vec![target], base));
    }
    if !target.is_dir() {
        anyhow::bail!("Build target does not exist: {}", target.display());
    }
    for entrypoint in ["src/lib.rs", "src/main.rs", "src/grammar.rs"] {
        let candidate = target.join(entrypoint);
        if candidate.is_file() {
            return Ok((vec![candidate], target));
        }
    }
    let mut candidates: Vec<PathBuf> = WalkDir::new(&target)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.into_path())
        .filter(|candidate| {
            candidate.is_file()
                && candidate.extension().is_some_and(|ext| ext == "rs")
                && candidate
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().to_lowercase().contains("grammar"))
                && !candidate
                    .components()
                    .any(|part| part.as_os_str() == "target")
        })
        .collect();
    candidates.sort();
    if candidates.is_empty() {
        anyhow::bail!(
            "No grammar files found in {} (expected src/lib.rs, src/main.rs, or a *grammar*.rs file, e.g. src/grammar.rs; or pass the file directly)",
            target.display()
        );
    }
    Ok((candidates, target))
}

/// Build one grammar entrypoint into `output_dir` through the fallible
/// pure-Rust builder. This is the ordinary-CLI boundary: it never consults
/// Cargo build-script variables such as `OUT_DIR`, and internal generation
/// panics are converted to contextual errors.
fn build_one_grammar(
    source: &grammar_source::Source,
    output_dir: &Path,
) -> Result<Vec<BuildResult>> {
    let options = BuildOptions {
        out_dir: output_dir.to_string_lossy().into_owned(),
        emit_artifacts: false,
        compress_tables: true,
    };
    let root_file = &source.path;
    let built =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || source.build(options)))
            .map_err(|_| {
                anyhow::anyhow!("Grammar generation panicked for {}", root_file.display())
            })?;
    built.with_context(|| format!("Failed to build grammar from {}", root_file.display()))
}

fn build_grammar(
    path: &Path,
    output: Option<&Path>,
    mut watch: Option<&mut WatchBuild>,
) -> Result<()> {
    let (roots, project_dir) = resolve_build_roots(path)?;
    let output_dir = match output {
        Some(output) => absolute_path(output)?,
        None => project_dir.join("target").join("adze-build"),
    };
    if output_dir.exists() && !output_dir.is_dir() {
        anyhow::bail!(
            "Build output path is not a directory: {}",
            output_dir.display()
        );
    }

    // Validate every discovered entry point before the first parser write.
    let sources = roots
        .iter()
        .map(|path| grammar_source::Source::read(path))
        .collect::<Result<Vec<_>>>()?;

    println!("{} Building grammar...", "🔨".blue());
    println!("  {} {}", "Output".bright_black(), output_dir.display());
    // Later roots can fail during grammar lowering even after syntax checks.
    // Finish generation in a private directory before replacing any parser.
    let staging = match watch.as_deref_mut() {
        Some(state) => {
            state.parsers.clear();
            tempfile::tempdir_in(state.staging.path())?
        }
        None => tempfile::tempdir()?,
    };
    let mut parsers = Vec::new();
    let mut staged = std::collections::HashSet::new();
    let mut destinations = std::collections::HashSet::new();
    for source in &sources {
        println!("  {} {}", "Building".bright_black(), source.path.display());
        for result in build_one_grammar(source, staging.path())? {
            let parser = PathBuf::from(result.parser_path);
            let relative = parser.strip_prefix(staging.path())?;
            anyhow::ensure!(
                relative
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
                "Unexpected generated parser path: {}",
                relative.display()
            );
            let destination = output_dir.join(relative);
            anyhow::ensure!(
                staged.insert(same_file::Handle::from_path(&parser)?)
                    && destinations.insert(grammar_output::destination_key(&destination)?),
                "Multiple grammars would write {}. Use a unique name for each grammar and check for directory links.",
                destination.display()
            );
            parsers.push((result.grammar_name, parser, destination));
        }
    }
    drop(staged);
    if parsers.is_empty() {
        let imported = ["grammar.js", "grammar.json", "src/grammar.json"];
        let hint = if imported.iter().any(|name| project_dir.join(name).is_file()) {
            format!(
                ". It has a Tree-sitter grammar, which `cargo build` builds through `build.rs`. See {}",
                grammar_source::IMPORT_GUIDE
            )
        } else {
            String::new()
        };
        anyhow::bail!(
            "No adze grammar definitions found in {}{hint}",
            path.display()
        );
    }
    for (name, parser, destination) in parsers {
        grammar_output::write(&destination, &sources, fs::File::open(parser)?)
            .with_context(|| format!("Could not write parser to {}", destination.display()))?;
        if let Some(state) = watch.as_deref_mut() {
            // Resolve each installed path, including directory links. A later
            // parser may fail to write while these events are already queued.
            let key = grammar_output::destination_key(&destination)?;
            state.parsers.insert(key, name.clone());
        }
        println!(
            "  {} {} -> {}",
            "Built".bright_black(),
            name,
            destination.display()
        );
    }
    println!("{} Grammar built successfully!", "✅".green());
    Ok(())
}

struct WatchBuild {
    staging: tempfile::TempDir,
    parsers: std::collections::HashMap<PathBuf, String>,
}

impl WatchBuild {
    fn emitted_parser(&self, path: &Path) -> bool {
        use std::io::Read;

        // An editor can replace a parser with a real source. Neither a
        // parser-like name nor a shared --output src directory is enough.
        let Ok(key) = grammar_output::destination_key(path) else {
            return false;
        };
        let Some(grammar) = self.parsers.get(&key) else {
            return false;
        };
        if !path.is_file() {
            return false;
        }
        let header = format!(
            "// Auto-generated parser for {grammar}\n// Generated by adze pure-Rust builder"
        );
        let mut prefix = vec![0; header.len()];
        match fs::File::open(path) {
            Ok(mut file) => file.read_exact(&mut prefix).is_ok() && prefix == header.as_bytes(),
            // The writer preserves write-only permissions on an existing output.
            Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
        }
    }
}

fn in_staging(path: &Path, private_dir: &Path) -> bool {
    // A notification can spell the watched tree through a directory link.
    // Compare the persistent ancestor: the per-build child may be gone.
    path.starts_with(private_dir)
        || path.ancestors().any(|dir| {
            dir.file_name() == private_dir.file_name()
                && same_file::is_same_file(dir, private_dir).unwrap_or(false)
        })
}

fn watch_and_build(path: &Path, output: Option<PathBuf>) -> Result<()> {
    use notify::event::{AccessKind, AccessMode};
    use notify::{Event, EventKind, RecursiveMode, Watcher};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    println!("{} Watching for changes...", "👀".blue());

    // Watch the source tree, not the file's inode. An editor may replace
    // that inode on save, and a crate root can load sibling modules.
    let target = path.canonicalize()?;
    let directory = if target.is_file() {
        target.parent().context("Grammar file has no parent")?
    } else {
        &target
    };
    // TMPDIR can be inside the watched tree. Exclude just this session's
    // private directory, including events delivered after a build cleans up.
    let mut state = WatchBuild {
        staging: tempfile::tempdir()?,
        parsers: std::collections::HashMap::new(),
    };
    let private_dir = state.staging.path().canonicalize()?;
    let (tx, rx) = channel();
    let mut watcher = notify::recommended_watcher(move |mut result: notify::Result<Event>| {
        if let Ok(event) = &mut result
            && !event.need_rescan()
        {
            // Inotify reports our own reads of the grammar. Never enqueue them.
            let change = !event.kind.is_access()
                || matches!(
                    event.kind,
                    EventKind::Access(AccessKind::Close(AccessMode::Write))
                );
            event.paths.retain(|p| {
                p.extension().is_some_and(|ext| ext == "rs") && !in_staging(p, &private_dir)
            });
            if !change || event.paths.is_empty() {
                return;
            }
        }
        let _ = tx.send(result);
    })?;
    watcher.watch(directory, RecursiveMode::Recursive)?;

    build_grammar(path, output.as_deref(), Some(&mut state))?;
    loop {
        let event = rx.recv().context("Grammar watcher disconnected")??;
        if !event.need_rescan() && event.paths.iter().all(|p| state.emitted_parser(p)) {
            continue;
        }

        // Coalesce a save's notifications *before* reading the inputs. Edits
        // during the build must remain queued for the next build.
        let deadline = Instant::now() + Duration::from_millis(50);
        while let Some(wait) = deadline.checked_duration_since(Instant::now())
            && let Ok(pending) = rx.recv_timeout(wait)
        {
            pending?;
        }
        println!("{} Change detected, rebuilding...", "🔄".yellow());
        if let Err(error) = build_grammar(path, output.as_deref(), Some(&mut state)) {
            eprintln!("{} Build failed: {error:#}", "❌".red());
        }
    }
}

/// The whole user-facing contract of `adze parse --dynamic`. The guide in
/// book/src/guide/dynamic-loading.md quotes this text and a test compares them.
const DYNAMIC_PARSE_UNAVAILABLE: &str = "Dynamic parse mode is unavailable: `adze parse --dynamic` is not implemented and no grammar library was loaded. Parse statically with `adze parse <grammar.rs> <input>` instead.";

fn parse_file(
    grammar: &Path,
    input: &Path,
    format: OutputFormat,
    dynamic: bool,
    _symbol: &str,
) -> Result<()> {
    if dynamic {
        // Refuse before touching either path. No profile contains a loader.
        anyhow::bail!("{}", DYNAMIC_PARSE_UNAVAILABLE.red());
    }

    log::debug!(
        "requesting {} output from the static parser",
        format.cli_name()
    );
    if matches!(format, OutputFormat::Tree) {
        return parse_file_static_tree(grammar, input);
    }

    if matches!(format, OutputFormat::Sexp) {
        return parse_file_static_sexp(grammar, input);
    }

    if matches!(format, OutputFormat::Json) {
        return parse_file_static_json(grammar, input);
    }

    if matches!(format, OutputFormat::Dot) {
        return parse_file_static_dot(grammar, input);
    }

    if format.is_document_projection() {
        return parse_file_static_document_projection(grammar, input, format);
    }

    println!("{} Parsing file: {}", "📄".blue(), input.display());

    let input_content = fs::read_to_string(input)?;
    println!(
        "  Grammar: {}\n  Input: {} ({} bytes)\n  Output: {}",
        grammar.display(),
        input.display(),
        input_content.len(),
        format.cli_name()
    );
    println!(
        "{} Static parse output format `{}` is not yet available in adze-cli.",
        "⚠️ ".yellow(),
        format.cli_name()
    );
    println!(
        "   To parse files from Rust code, use `adze build` + `cargo test` in your grammar project."
    );
    println!("   To validate a grammar without parsing, use `adze check <grammar.rs>`.");
    println!("   Dynamic grammar loading (--dynamic) is unavailable in this version.");

    anyhow::bail!(
        "static parse output format `{}` is currently unimplemented — use `tree` or a document projection mode instead",
        format.cli_name()
    )
}

fn parse_file_static_tree(grammar: &Path, input: &Path) -> Result<()> {
    let output = run_static_parse_runner(grammar, input, "document-json")?;
    let document = output.json()?;
    let root = &document["tree"]["root"];

    let mut rendered = String::new();
    render_selected_tree(root, 0, None, &mut rendered);
    parse_diagnostics::write_tree_diagnostics(&document, std::io::stderr().lock())?;
    print!("{rendered}");
    Ok(())
}

fn parse_file_static_sexp(grammar: &Path, input: &Path) -> Result<()> {
    let output = run_static_parse_runner(grammar, input, "document-json")?;
    let document = output.json()?;
    let root = &document["tree"]["root"];

    let mut rendered = String::new();
    render_selected_sexp(root, None, &mut rendered);
    rendered.push('\n');
    print!("{rendered}");
    Ok(())
}

fn parse_file_static_json(grammar: &Path, input: &Path) -> Result<()> {
    let output = run_static_parse_runner(grammar, input, "document-json")?;
    print!("{}", output.text());
    Ok(())
}

fn parse_file_static_dot(grammar: &Path, input: &Path) -> Result<()> {
    let output = run_static_parse_runner(grammar, input, "document-json")?;
    let document = output.json()?;
    let root = &document["tree"]["root"];

    let mut rendered = String::new();
    render_selected_dot(root, &mut rendered);
    print!("{rendered}");
    Ok(())
}

fn parse_file_static_document_projection(
    grammar: &Path,
    input: &Path,
    format: OutputFormat,
) -> Result<()> {
    let output = run_static_parse_runner(grammar, input, format.cli_name())?;
    print!("{}", output.text());
    Ok(())
}

fn run_static_parse_runner(
    grammar: &Path,
    input: &Path,
    output_format: &str,
) -> Result<runner_output::RunnerOutput> {
    let grammar = absolute_path(grammar)?;
    let input = absolute_path(input)?;
    if !input.is_file() {
        anyhow::bail!("Input file does not exist: {}", input.display());
    }

    let selected = static_grammar::StaticGrammar::read(&grammar)?;
    grammar_source::Source::check_nesting(&grammar)?;
    #[cfg(target_os = "linux")]
    {
        let mode = std::env::var_os(runner_warden::CUSTODY_ENV);
        let mode = mode
            .as_deref()
            .map(|value| value.to_str().context("invalid ADZE_RUNNER_CUSTODY"))
            .transpose()?;
        if runner_warden::custody_path(mode)
            .with_context(|| format!("static runner custody for {}", grammar.display()))?
        {
            log::debug!("static runner warden explicitly requested");
        }
    }
    let process = runner_invocation::ProcessRunner {
        #[cfg(any(target_os = "linux", windows))]
        bootstrap: std::env::current_exe().context(runner_invocation::ProcessFailure)?,
    };
    let spec = cached_runner_spec(&grammar, &selected)?;

    // Production lookup and build both refuse before cache storage access.
    // This branch remains dormant until #1067 proves a complete build identity.
    if let Some(lease) = runner_cache::lookup(&spec) {
        return run_leased_runner(&process, lease, &input, output_format, &grammar);
    }

    let started = std::time::Instant::now();
    let lease = match runner_cache::build_cached(&spec, &process) {
        Ok(runner_cache::CachedBuild::Ready(lease)) => lease,
        Ok(runner_cache::CachedBuild::Unavailable) => {
            return run_static_parse_runner_uncached(
                &process,
                &grammar,
                &selected,
                &input,
                output_format,
            );
        }
        // No runner started. The ordinary build decides whether the grammar is
        // at fault, and its errors name the user's files, not a private copy.
        Err(error)
            if (error.is::<runner_cache::CargoFailed>()
                || error.is::<runner_cache::RunnerUnusable>())
                && !error.is::<runner_cache_store::StoreError>() =>
        {
            log::debug!("runner cache build failed: {error:#}");
            return run_static_parse_runner_uncached(
                &process,
                &grammar,
                &selected,
                &input,
                output_format,
            );
        }
        Err(error) => return Err(error),
    };
    log::debug!("parse runner build finished in {:?}", started.elapsed());
    run_leased_runner(&process, lease, &input, output_format, &grammar)
}

/// Render the runner for a build from a private copy of the grammar. Every path
/// is relative to that project, so the text does not depend on where it is.
fn cached_runner_spec<'a>(
    grammar: &'a Path,
    selected: &'a static_grammar::StaticGrammar,
) -> Result<runner_cache::RunnerSpec<'a>> {
    // A cached build has its own target directory, so the package needs no
    // unique name, and grammars can share one recorded lockfile.
    const PACKAGE: &str = "adze-cli-parse-runner";
    // The scan refuses a grammar that cannot be resolved; it still parses.
    let original = grammar
        .canonicalize()
        .unwrap_or_else(|_| grammar.to_owned());
    let name = original.file_name().context("grammar file has no name")?;
    let copy = Path::new(runner_build_inputs::GRAMMAR_DIR).join(name);
    let library = selected.library.then_some(PACKAGE);
    Ok(runner_cache::RunnerSpec {
        grammar,
        module: &selected.module,
        package: PACKAGE,
        cargo_toml: parse_runner_cargo_toml(PACKAGE, grammar, library.map(|_| copy.as_path()))?,
        build_rs: parse_runner_build_rs(&copy),
        // `#[path]` is relative to the directory of `src/main.rs`.
        main_rs: parse_runner_main_rs(&Path::new("..").join(&copy), &selected.module, library),
    })
}

fn run_leased_runner(
    process: &runner_invocation::ProcessRunner,
    lease: runner_cache_store::UnstartedLease,
    input: &Path,
    output_format: &str,
    grammar: &Path,
) -> Result<runner_output::RunnerOutput> {
    let active = lease.start()?;
    let captured = (|| {
        let executable = active.executable()?;
        run_runner_executable(
            process,
            &executable,
            active.binding(),
            input,
            output_format,
            grammar,
        )
    })();
    // Without a receipt the entry stays reserved, and no fresh parse hides it.
    let (outcome, receipt) = match captured {
        Ok((output, receipt)) => (admit_runner_output(grammar, output_format, output), receipt),
        Err(error) => (Err(error), None),
    };
    runner_cache::finalize_execution(active, outcome, receipt)
}

/// Execute an already-built runner for one cache owner, with the same explicit
/// argv/environment as fresh Cargo execution. Reuse stays disabled.
fn run_runner_executable(
    process: &runner_invocation::ProcessRunner,
    executable: &Path,
    owner: [u8; 32],
    input: &Path,
    output_format: &str,
    grammar: &Path,
) -> Result<(
    runner_custody::CapturedOutput,
    Option<runner_invocation::OwnedCleanupReceipt>,
)> {
    let invocation = runner_invocation::RunnerInvocation {
        program: executable.as_os_str().to_owned(),
        args: vec![
            input.as_os_str().to_owned(),
            output_format.into(),
            runner_protocol::request_token().into(),
        ],
        environment: vec![("ADZE_USE_PURE_RUST".into(), "1".into())],
        isolated_in: None,
    };
    process
        .capture_owned(&invocation, owner)
        .with_context(|| format!("static runner process for {}", grammar.display()))
}

/// Build and execute a temporary runner with the inherited Cargo cwd/config.
fn run_static_parse_runner_uncached(
    process: &runner_invocation::ProcessRunner,
    grammar: &Path,
    selected: &static_grammar::StaticGrammar,
    input: &Path,
    output_format: &str,
) -> Result<runner_output::RunnerOutput> {
    let runner = tempfile::tempdir()?;
    let src_dir = runner.path().join("src");
    fs::create_dir_all(&src_dir)?;
    // Keep compiled dependencies for the next parse. The runner itself is
    // rebuilt from the current grammar on every run.
    let build_dir = runner_build_dir::RunnerBuildDir::is_unclaimed_by_user()
        .then(runner_cache::cache_root)
        .flatten()
        .and_then(|root| runner_build_dir::RunnerBuildDir::claim(&root, "adze-cli-parse-runner"));
    let package = build_dir
        .as_ref()
        .map_or(selected.package.as_str(), |build_dir| build_dir.package());
    let library = selected.library.then_some(grammar);
    fs::write(
        runner.path().join("Cargo.toml"),
        parse_runner_cargo_toml(package, grammar, library)?,
    )?;
    fs::write(
        runner.path().join("build.rs"),
        parse_runner_build_rs(grammar),
    )?;
    fs::write(
        src_dir.join("main.rs"),
        parse_runner_main_rs(grammar, &selected.module, library.map(|_| package)),
    )?;

    use std::io::Write as _;
    let _ = writeln!(
        std::io::stderr().lock(),
        "compiling temporary parse runner (first run may take a while)..."
    );
    let mut environment = vec![
        ("ADZE_USE_PURE_RUST".into(), "1".into()),
        // These Cargo diagnostics are parsed, never streamed to a terminal.
        ("CARGO_TERM_COLOR".into(), "never".into()),
    ];
    environment.extend(runner_build_dir::rust_version_policy());
    if let Some(build_dir) = &build_dir {
        environment.extend(build_dir.environment());
    }
    let invocation = runner_invocation::RunnerInvocation {
        program: "cargo".into(),
        args: vec![
            "run".into(),
            "--quiet".into(),
            "--manifest-path".into(),
            runner.path().join("Cargo.toml").into_os_string(),
            "--".into(),
            input.as_os_str().to_owned(),
            output_format.into(),
            runner_protocol::request_token().into(),
        ],
        environment,
        isolated_in: None,
    };
    let started = std::time::Instant::now();
    let output = process
        .capture(&invocation)
        .with_context(|| format!("static runner process for {}", grammar.display()))?;
    log::debug!(
        "temporary runner Cargo invocation took {:?}",
        started.elapsed()
    );
    admit_runner_output(grammar, output_format, output)
}

/// A failed child retains status/root-cause precedence. A zero-exit result must
/// first carry the parent's positive descendant-custody receipt, then pass
/// private framing, and only then reach the unchanged public interpreter.
fn admit_runner_output(
    grammar: &Path,
    output_format: &str,
    captured: runner_custody::CapturedOutput,
) -> Result<runner_output::RunnerOutput> {
    if let Some(custody) = captured.custody() {
        log::debug!("static runner descendant custody: {custody:?}");
    }
    let mut output = captured
        .into_runner_output()
        .with_context(|| format!("static runner custody rejected for {}", grammar.display()))?;
    if output.status.success() {
        runner_protocol::unframe(&mut output.stdout, output_format).with_context(|| {
            format!("static runner protocol rejected for {}", grammar.display())
        })?;
    }
    interpret_runner_output(grammar, output_format, output)
}

/// Admit completed process bytes before rendering or printing public output.
/// A process failure keeps its actual status/root cause and is never replaced
/// by a success-channel JSON error. Process custody is handled before this
/// unchanged completed-output interpreter.
fn interpret_runner_output(
    grammar: &Path,
    output_format: &str,
    output: std::process::Output,
) -> Result<runner_output::RunnerOutput> {
    if !output.status.success() {
        return Err(static_parse_runner_error(
            grammar,
            output.status,
            &output.stdout,
            &output.stderr,
        ));
    }
    runner_output::RunnerOutput::parse(&output.stdout, output_format)
        .with_context(|| format!("static runner output rejected for {}", grammar.display()))
}

/// Build the top-level error for a failed temporary parse runner.
///
/// The runner's full output interleaves dependency warnings and Cargo
/// bookkeeping with the actual failure, so only the decisive error line
/// (plus its source location, when present) is surfaced. The exit status
/// is retained as context, never as the sole explanation.
fn static_parse_runner_error(
    grammar: &Path,
    status: std::process::ExitStatus,
    stdout: &[u8],
    stderr: &[u8],
) -> anyhow::Error {
    let stderr = String::from_utf8_lossy(stderr);
    let stdout = String::from_utf8_lossy(stdout);
    let root_cause = runner_root_cause(&stderr)
        .or_else(|| runner_root_cause(&stdout))
        .unwrap_or_else(|| "the runner produced no error output".to_string());
    // The file compiles in the author's crate, so say what differs here.
    let missing_name = ["error[E0432]", "error[E0433]", "error[E0463]"]
        .iter()
        .any(|code| root_cause.starts_with(code));
    let root_cause = if missing_name {
        format!(
            "{root_cause}. `adze parse` compiles this file as its own crate that depends only on `adze`. If the file uses other modules of your crate, declare the grammar as a `pub mod` in src/lib.rs and pass that file"
        )
    } else {
        root_cause
    };
    anyhow::anyhow!(
        "static parse failed for {}: {} (runner exited with {})",
        grammar.display(),
        root_cause,
        status
    )
}

/// Extract the decisive failure line from parse-runner output.
///
/// Recognizes Cargo/rustc `error` lines, the runner binary's own `Error:`
/// line, and panics. Warning and note lines are skipped, so unrelated
/// runtime warnings never masquerade as (or bury) the root cause.
fn runner_root_cause(output: &str) -> Option<String> {
    let mut lines = output.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.starts_with("thread '") && trimmed.contains("panicked at") {
            let detail = lines.map(str::trim).find(|next| !next.is_empty());
            return Some(match detail {
                Some(detail) => format!("{trimmed} {detail}"),
                None => trimmed.to_string(),
            });
        }
        let is_error = trimmed.starts_with("Error:")
            || trimmed.starts_with("error:")
            || (trimmed.starts_with("error[") && trimmed.contains("]:"));
        if !is_error {
            continue;
        }
        if trimmed
            .starts_with("error: failed to run custom build command for `adze-cli-parse-runner-")
            && let Some(cause) = grammar_build_cause(lines.clone())
        {
            return Some(format!(
                "grammar generation failed: {cause}. Run `adze check` on the same grammar for details"
            ));
        }
        if offline_dependency_error(trimmed, lines.clone()) {
            return Some(format!(
                "{trimmed}. Cargo is offline. Check the cache or vendor directory for the temporary parser's dependencies"
            ));
        }
        // The first line only gives the linker's exit code.
        if trimmed.starts_with("error: linking with ")
            && let Some(cause) = lines
                .clone()
                .take_while(|line| !line.starts_with("error"))
                .find_map(|line| line.split_once("fatal error LNK"))
                .map(|(_, code)| code.trim())
        {
            return Some(format!("{trimmed}: fatal error LNK{cause}"));
        }
        // Only the immediately following line can be this diagnostic's
        // location. Looking further can borrow a later diagnostic's span.
        let location = lines
            .next()
            .map(str::trim)
            .filter(|next| next.starts_with("-->"));
        return Some(match location {
            Some(location) => format!("{trimmed} ({location})"),
            None => trimmed.to_string(),
        });
    }
    None
}

// Cargo reports a missing index entry and a missing crate archive
// differently. Keep the original error unless this diagnostic confirms why.
fn offline_dependency_error<'a>(error: &str, lines: impl Iterator<Item = &'a str>) -> bool {
    if error.starts_with("error: failed to download ") {
        let mut cause = lines.map(str::trim).skip_while(|line| line.is_empty());
        return cause.next() == Some("Caused by:")
            && cause.next()
                == Some("attempting to make an HTTP request, but --offline was specified");
    }
    (error.starts_with("error: no matching package named ")
        || error.starts_with("error: failed to select a version for the requirement "))
        && lines
            .take_while(|line| !line.is_empty() && !line.starts_with("error"))
            .any(|line| line.starts_with("As a reminder, you're using offline mode (--offline)"))
}

/// Cargo indents the failing build script's output. Read only our generator's
/// stderr in this diagnostic, ending before any subsequent top-level error.
fn grammar_build_cause<'a>(lines: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    // With RUST_BACKTRACE set, Cargo puts an unindented note between its error
    // and the build script's output.
    let mut block = lines.take_while(|line| {
        line.is_empty()
            || line.starts_with(' ')
            || line.starts_with("note: ")
            || *line == "Caused by:"
    });
    block.by_ref().find(|line| line.trim() == "--- stderr")?;
    let summary = block.by_ref().find_map(|line| {
        line.trim()
            .strip_prefix("Failed to build pure-Rust parser: ")
    })?;
    let mut cause = summary;
    let mut regex = false;
    // A pattern can contain literal line breaks. Its marker, source excerpt
    // and final reason need not share a line with the cause.
    for line in block.take_while(|line| line.starts_with("  ") && !line.starts_with("  thread '")) {
        if let Some(next) = line.strip_prefix("    Caused by: ") {
            cause = next;
            regex = false;
        }
        if line.ends_with("regex parse error:") {
            regex = true;
        } else if regex
            && let Some(reason) = line.strip_prefix("  error: ")
            && reason.contains(" (pattern: ")
        {
            cause = reason;
            regex = false;
        }
    }
    Some(cause)
}

fn render_selected_tree(
    node: &serde_json::Value,
    depth: usize,
    field_name: Option<&str>,
    out: &mut String,
) {
    let indent = "  ".repeat(depth);
    let kind = node["kind"].as_str().unwrap_or("<unknown>");
    let start = node["range"]["start_byte"].as_u64().unwrap_or(0);
    let end = node["range"]["end_byte"].as_u64().unwrap_or(start);

    out.push_str(&indent);
    if let Some(field_name) = field_name {
        out.push_str(field_name);
        out.push_str(": ");
    }
    out.push_str(kind);
    out.push_str(" [");
    out.push_str(&start.to_string());
    out.push_str("..");
    out.push_str(&end.to_string());
    out.push(']');

    if node["flags"]["has_error"].as_bool().unwrap_or(false) {
        out.push_str(" has_error");
    }
    if node["flags"]["missing"].as_bool().unwrap_or(false) {
        out.push_str(" missing");
    }
    if node["flags"]["error"].as_bool().unwrap_or(false) {
        out.push_str(" error");
    }
    if let Some(text) = node["text"].as_str() {
        out.push(' ');
        out.push_str(&format!("{text:?}"));
    }
    out.push('\n');

    if let Some(children) = node["children"].as_array() {
        for edge in children {
            let field_name = edge["field_name"].as_str();
            render_selected_tree(&edge["node"], depth + 1, field_name, out);
        }
    }
}

fn render_selected_sexp(node: &serde_json::Value, field_name: Option<&str>, out: &mut String) {
    if let Some(field_name) = field_name {
        write_sexp_atom(field_name, out);
        out.push_str(": ");
    }

    let kind = node["kind"].as_str().unwrap_or("<unknown>");
    let children = node["children"].as_array();

    if children.is_none_or(|children| children.is_empty()) {
        write_sexp_atom(kind, out);
        return;
    }

    out.push('(');
    write_sexp_atom(kind, out);
    if let Some(children) = children {
        for edge in children {
            out.push(' ');
            render_selected_sexp(&edge["node"], edge["field_name"].as_str(), out);
        }
    }
    out.push(')');
}

fn render_selected_dot(root: &serde_json::Value, out: &mut String) {
    out.push_str("digraph adze_tree {\n");
    out.push_str("  node [shape=box];\n");
    let mut next_id = 0;
    render_selected_dot_node(root, out, &mut next_id);
    out.push_str("}\n");
}

fn render_selected_dot_node(
    node: &serde_json::Value,
    out: &mut String,
    next_id: &mut usize,
) -> usize {
    let node_id = *next_id;
    *next_id += 1;

    out.push_str("  n");
    out.push_str(&node_id.to_string());
    out.push_str(" [label=\"");
    write_dot_label(node, out);
    out.push_str("\"];\n");

    if let Some(children) = node["children"].as_array() {
        for edge in children {
            let child_id = render_selected_dot_node(&edge["node"], out, next_id);
            out.push_str("  n");
            out.push_str(&node_id.to_string());
            out.push_str(" -> n");
            out.push_str(&child_id.to_string());
            if let Some(field_name) = edge["field_name"].as_str() {
                out.push_str(" [label=\"");
                write_dot_escaped(field_name, out);
                out.push_str("\"]");
            }
            out.push_str(";\n");
        }
    }

    node_id
}

fn write_dot_label(node: &serde_json::Value, out: &mut String) {
    let kind = node["kind"].as_str().unwrap_or("<unknown>");
    let start = node["range"]["start_byte"].as_u64().unwrap_or(0);
    let end = node["range"]["end_byte"].as_u64().unwrap_or(start);

    write_dot_escaped(kind, out);
    out.push_str("\\n[");
    out.push_str(&start.to_string());
    out.push_str("..");
    out.push_str(&end.to_string());
    out.push(']');

    if node["flags"]["has_error"].as_bool().unwrap_or(false) {
        out.push_str("\\nhas_error");
    }
    if node["flags"]["missing"].as_bool().unwrap_or(false) {
        out.push_str("\\nmissing");
    }
    if node["flags"]["error"].as_bool().unwrap_or(false) {
        out.push_str("\\nerror");
    }
    if let Some(text) = node["text"].as_str() {
        out.push_str("\\n");
        write_dot_escaped(text, out);
    }
}

fn write_dot_escaped(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
}

fn write_sexp_atom(atom: &str, out: &mut String) {
    if is_plain_sexp_atom(atom) {
        out.push_str(atom);
        return;
    }

    out.push('"');
    for ch in atom.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
}

fn is_plain_sexp_atom(atom: &str) -> bool {
    !atom.is_empty()
        && atom.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '_' | '-'
                        | '+'
                        | '*'
                        | '/'
                        | '\\'
                        | '.'
                        | '?'
                        | '!'
                        | '@'
                        | '#'
                        | '$'
                        | '%'
                        | '^'
                        | '&'
                        | '='
                        | '<'
                        | '>'
                        | ':'
                )
        })
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_owned())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

/// Features of `adze-tool` that a runner for this grammar needs. Only a C
/// scanner beside the grammar needs a C compiler.
fn parse_runner_tool_feature(grammar: &Path) -> &'static str {
    let directory = grammar.parent().unwrap_or(Path::new(""));
    let has_scanner = [directory.to_path_buf(), directory.join("scanner")]
        .iter()
        .any(|directory| {
            ["scanner.c", "scanner.cc", "scanner.cpp"]
                .iter()
                .any(|name| directory.join(name).is_file())
        });
    if has_scanner {
        "build_parsers"
    } else {
        "pure_rust_parsers"
    }
}

fn parse_runner_cargo_toml(
    package: &str,
    grammar: &Path,
    library: Option<&Path>,
) -> Result<String> {
    // As the root of its own library, the grammar file and its modules can use
    // `crate::` paths as they do in the author's crate.
    let library = library.map_or_else(String::new, |grammar| {
        format!(
            "\n[lib]\nname = \"{}\"\npath = {}\n",
            parse_runner_library(package),
            scaffold_path_literal(grammar)
        )
    });
    let version = env!("CARGO_PKG_VERSION");
    let adze_dependency = if let Some((runtime_path, _)) = local_workspace_dependency_paths() {
        format!(
            "{{ path = {}, features = [\"serialization\", \"glr\"] }}",
            scaffold_path_literal(&runtime_path)
        )
    } else {
        format!("{{ version = \"{version}\", features = [\"serialization\", \"glr\"] }}")
    };
    let tool_dependency = if let Some((_, tool_path)) = local_workspace_dependency_paths() {
        format!("path = {}", scaffold_path_literal(&tool_path))
    } else {
        format!("version = \"{version}\"")
    };

    let tool_feature = parse_runner_tool_feature(grammar);

    // The runner always requires a Rust parser, so leave out the C backend,
    // unless the grammar has a C scanner, and the `adze-gen` command. Resolver 1 gives the build script and the runner
    // one set of features, so Cargo compiles the packages they share once.
    Ok(format!(
        r#"[package]
name = "{package}"
version = "0.0.0"
edition = "2024"
resolver = "1"
publish = false

[dependencies]
adze = {adze_dependency}
serde_json = {{ version = "1", features = ["raw_value"] }}

[build-dependencies]
adze-tool = {{ {tool_dependency}, default-features = false, features = ["{tool_feature}"] }}
{library}"#
    ))
}

fn parse_runner_build_rs(grammar: &Path) -> String {
    let grammar = rust_string_literal(&grammar.display().to_string());
    format!(
        r#"fn main() -> Result<(), Box<dyn std::error::Error>> {{
    let grammar = std::path::PathBuf::from({grammar});
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo:rerun-if-changed={{}}", grammar.display());
    adze_tool::try_build_parsers(&grammar)?;
    Ok(())
}}
"#
    )
}

/// Crate name of the runner's library. It starts with the package's crate
/// name, so the shared build directory removes both after the parse.
fn parse_runner_library(package: &str) -> String {
    format!("{}_input", package.replace('-', "_"))
}

fn parse_runner_main_rs(grammar: &Path, module: &str, library: Option<&str>) -> String {
    let grammar_input = match library {
        Some(package) => format!("use {} as grammar_input;", parse_runner_library(package)),
        None => {
            let grammar = rust_string_literal(&grammar.display().to_string());
            format!("#[path = {grammar}]\nmod grammar_input;")
        }
    };
    let protocol_name = rust_string_literal(runner_protocol::PROTOCOL_NAME);
    let protocol_version = runner_protocol::PROTOCOL_VERSION;
    let request_token = rust_string_literal(&runner_protocol::request_token());
    let payload_source = include_str!("runner_payload.rs");
    #[cfg(target_os = "linux")]
    let stdout_limit = runner_process::CARGO_RUN_POLICY.stdout_bytes;
    #[cfg(windows)]
    let stdout_limit = runner_windows::CARGO_RUN_POLICY.stdout_bytes;
    #[cfg(not(any(target_os = "linux", windows)))]
    let stdout_limit = usize::MAX;
    format!(
        r#"{grammar_input}

mod runner_payload {{
{payload_source}
}}

use std::io::Write as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {{
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or("missing input path")?;
    let output_arg = args.next().ok_or("missing output format")?;
    let protocol = args.next().ok_or("missing private runner protocol request")?;
    if protocol.as_os_str() != std::ffi::OsStr::new({request_token}) || args.next().is_some() {{
        return Err("unsupported private runner protocol request".into());
    }}
    let operation = output_arg.to_str().ok_or("output format must be UTF-8")?;
    let source = std::fs::read_to_string(input)?;

    let document = grammar_input::{module}::parse_document(&source)
        .map_err(|errors| format!("parse_document failed: {{errors:?}}"))?;
    let frame = runner_payload::frame(
        &document.to_json_string(), operation, {protocol_name}, {protocol_version}, {stdout_limit},
    )?;
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    stdout.write_all(&frame)?;
    stdout.flush()?;
    Ok(())
}}
"#
    )
}

fn rust_string_literal(value: &str) -> String {
    format!("{value:?}")
}

/// Render a canonicalized path for the terminal and the generated manifest.
///
/// Windows `canonicalize()` returns verbatim paths (`\\?\C:\...` or
/// `\\?\UNC\server\share\...`). Those prefixes must not leak into a
/// beginner's first project file, so strip them to the plain form Cargo
/// and humans expect.
fn scaffold_display_path(path: &Path) -> String {
    let rendered = path.display().to_string();
    let plain_candidate = if let Some(unc) = rendered.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(drive) = rendered.strip_prefix(r"\\?\") {
        drive.to_string()
    } else {
        rendered.clone()
    };
    // Verbatim paths preserve names plain Win32 parsing normalizes (for
    // example trailing dots or spaces). Strip only when the plain spelling
    // still resolves to the same directory.
    let resolves_same = std::path::Path::new(&plain_candidate)
        .canonicalize()
        .ok()
        .as_deref()
        == Some(path);
    if plain_candidate == rendered || resolves_same {
        plain_candidate
    } else {
        rendered
    }
}

fn scaffold_path_literal(path: &Path) -> String {
    toml_basic_string_literal(&scaffold_display_path(path))
}

fn scaffold_dependency_block() -> Result<String> {
    if let Some((runtime_path, tool_path)) = local_workspace_dependency_paths() {
        let runtime_path = scaffold_path_literal(&runtime_path);
        let tool_path = scaffold_path_literal(&tool_path);
        Ok(format!(
            r#"[dependencies]
adze = {{ path = {} }}

[build-dependencies]
adze-tool = {{ path = {} }}"#,
            runtime_path, tool_path
        ))
    } else {
        let version = env!("CARGO_PKG_VERSION");
        Ok(format!(
            r#"[dependencies]
adze = {{ version = "{}" }}

[build-dependencies]
adze-tool = {{ version = "{}" }}"#,
            version, version
        ))
    }
}

fn local_workspace_dependency_paths() -> Option<(PathBuf, PathBuf)> {
    let cli_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let runtime_path = cli_dir.join("../runtime").canonicalize().ok()?;
    let tool_path = cli_dir.join("../tool").canonicalize().ok()?;

    if runtime_path.join("Cargo.toml").is_file() && tool_path.join("Cargo.toml").is_file() {
        Some((runtime_path, tool_path))
    } else {
        None
    }
}

fn toml_basic_string_literal(value: &str) -> String {
    use std::fmt::Write as _;

    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');

    for ch in value.chars() {
        match ch {
            '\u{08}' => escaped.push_str("\\b"),
            '\t' => escaped.push_str("\\t"),
            '\n' => escaped.push_str("\\n"),
            '\u{0C}' => escaped.push_str("\\f"),
            '\r' => escaped.push_str("\\r"),
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\u{00}'..='\u{1F}' | '\u{7F}' => {
                write!(escaped, "\\u{:04X}", ch as u32).expect("write to string");
            }
            _ => escaped.push(ch),
        }
    }

    escaped.push('"');
    escaped
}

/// Resolve the `Cargo.toml` for the project `adze test` was asked to test.
///
/// Accepts a project directory (the documented form) or a direct path to a
/// `Cargo.toml`. Anything else fails before Cargo is spawned.
fn resolve_project_manifest(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        anyhow::bail!("test path {} does not exist", path.display());
    }

    if path.is_file() {
        if path.file_name().is_some_and(|name| name == "Cargo.toml") {
            return Ok(path.to_path_buf());
        }
        anyhow::bail!(
            "test path {} is not a project directory or Cargo.toml",
            path.display()
        );
    }

    let manifest_path = path.join("Cargo.toml");
    if !manifest_path.is_file() {
        anyhow::bail!("test path {} does not contain a Cargo.toml", path.display());
    }
    Ok(manifest_path)
}

fn test_grammar(path: &Path, update: bool) -> Result<()> {
    println!("{} Testing grammar...", "🧪".blue());

    if update {
        println!("  {} Updating snapshots", "📸".yellow());
    }

    // Resolve the caller-supplied path against the caller's working directory
    // BEFORE the child adopts the target directory, so relative inputs keep
    // referring to the selected project.
    let requested = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    // Resolve and validate the requested project before spawning Cargo so a
    // passing caller directory can never mask the target project's result.
    let manifest_path = resolve_project_manifest(&requested)?;
    let project_dir = manifest_path.parent().map(Path::to_path_buf);
    let Some(project_dir) = project_dir else {
        anyhow::bail!(
            "test path {} does not resolve to a project directory",
            path.display()
        );
    };

    // Run cargo test for the requested project only, with the child working
    // directory set to that project so its own .cargo/config.toml,
    // toolchain, and workspace context apply instead of the caller's. The
    // manifest argument is absolute, so it stays correct from that cwd.
    let mut cmd = std::process::Command::new("cargo");
    cmd.arg("test");
    cmd.arg("--manifest-path");
    cmd.arg(&manifest_path);
    cmd.current_dir(&project_dir);
    if update {
        // Scope the snapshot update to this child invocation only.
        cmd.env("INSTA_UPDATE", "always");
    } else {
        // Never let an INSTA_UPDATE value inherited from the parent
        // environment turn a normal check into a snapshot update.
        cmd.env_remove("INSTA_UPDATE");
    }

    let status = cmd.status()?;

    if status.success() {
        println!("{} All tests passed!", "✅".green());
    } else {
        anyhow::bail!("Tests failed");
    }

    Ok(())
}

fn check_grammar(grammar: &Path) -> Result<()> {
    println!("{} Checking grammar syntax...", "🔍".blue());

    let results = analyze_grammar_file(grammar, false)?;
    println!(
        "{} Grammar syntax is valid ({})!",
        "✅".green(),
        if results.len() == 1 {
            "1 grammar definition".to_string()
        } else {
            format!("{} grammar definitions", results.len())
        }
    );
    for result in &results {
        for shadowed in &result.build_stats.shadowed_literals {
            eprintln!("warning: grammar '{}': {shadowed}", result.grammar_name);
        }
    }

    Ok(())
}

fn show_stats(grammar: &Path) -> Result<()> {
    let results = analyze_grammar_file(grammar, false)?;
    println!("{} Grammar statistics:", "📊".blue());

    for result in results {
        print_stats_summary(&result);
    }

    Ok(())
}

fn print_stats_summary(result: &BuildResult) {
    println!(
        "  {} {}",
        "Grammar:".bright_black(),
        result.grammar_name.bright_green()
    );
    println!(
        "    {} {}",
        "States:".bright_black(),
        result.build_stats.state_count
    );
    println!(
        "    {} {}",
        "Symbols:".bright_black(),
        result.build_stats.symbol_count
    );
    let grouped = if result.build_stats.conflicts.is_empty() {
        ""
    } else {
        " (each line below can cover several)"
    };
    println!(
        "    {} {}{grouped}",
        "Conflicts:".bright_black(),
        result.build_stats.conflict_cells
    );
    for conflict in &result.build_stats.conflicts {
        println!("      {conflict}");
    }
}

fn print_version() {
    println!("adze {}", env!("CARGO_PKG_VERSION"));
}

#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod generated_runner_argv_tests;
#[cfg(test)]
mod runner_manifest_tests;

#[cfg(test)]
mod tests {
    use super::toml_basic_string_literal;

    #[test]
    fn temporary_runner_propagates_generation_errors_to_cargo() {
        let script = super::parse_runner_build_rs(std::path::Path::new("grammar é.rs"));
        assert!(script.contains("adze_tool::try_build_parsers(&grammar)?;"));
        assert!(!script.contains("adze_tool::build_parsers("));
    }

    #[test]
    fn claim_staging_dir_never_deletes_colliding_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pid = 424242;
        // Collide the first two candidates: one directory holding a user
        // sentinel, one plain file.
        let first = super::staging_candidate(temp.path(), "calc", pid, 0);
        std::fs::create_dir_all(&first).expect("pre-create colliding staging dir");
        std::fs::write(first.join("user-sentinel.txt"), "do not delete")
            .expect("write staging sentinel");
        let second = super::staging_candidate(temp.path(), "calc", pid, 1);
        std::fs::write(&second, "blocker file").expect("write staging blocker");

        let claimed =
            super::claim_staging_dir(temp.path(), "calc", pid).expect("claim staging dir");

        assert_eq!(
            claimed,
            super::staging_candidate(temp.path(), "calc", pid, 2)
        );
        assert_eq!(
            std::fs::read_to_string(first.join("user-sentinel.txt")).expect("read sentinel"),
            "do not delete",
            "claiming staging must preserve a colliding directory's contents"
        );
        assert_eq!(
            std::fs::read_to_string(&second).expect("read blocker"),
            "blocker file",
            "claiming staging must preserve a colliding file"
        );
    }

    #[test]
    fn commit_moves_staging_into_absent_or_empty_destination() {
        let temp = tempfile::tempdir().expect("tempdir");
        for (index, preflight) in [super::InitPreflight::Absent, super::InitPreflight::EmptyDir]
            .into_iter()
            .enumerate()
        {
            let project = temp.path().join(format!("proj-{index}"));
            let staging = temp.path().join(format!("staging-{index}"));
            if preflight == super::InitPreflight::EmptyDir {
                std::fs::create_dir_all(&project).expect("pre-create empty destination");
            }
            std::fs::create_dir_all(&staging).expect("create staging");
            std::fs::write(staging.join("new.txt"), "generated").expect("write staged file");

            super::commit_staged_project(&staging, &project, preflight)
                .expect("commit should succeed");

            assert_eq!(
                std::fs::read_to_string(project.join("new.txt")).expect("read committed file"),
                "generated"
            );
            assert!(
                !staging.exists(),
                "commit must move staging away, not copy it"
            );
        }
    }

    #[test]
    fn commit_refuses_when_absent_target_appears_and_cleans_only_staging() {
        let temp = tempfile::tempdir().expect("tempdir");
        let project = temp.path().join("calc");
        let staging = temp.path().join("staging");
        std::fs::create_dir_all(&staging).expect("create staging");
        std::fs::write(staging.join("new.txt"), "generated").expect("write staged file");
        // A conflicting path appears after the Absent preflight.
        std::fs::create_dir_all(&project).expect("rival creates destination");
        std::fs::write(project.join("rival.txt"), "rival content").expect("write rival file");

        let error = super::commit_staged_project(&staging, &project, super::InitPreflight::Absent)
            .expect_err("commit must refuse a destination that appeared mid-generation");

        assert!(
            error.to_string().contains("left untouched"),
            "refusal must say the destination was preserved: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("rival.txt")).expect("read rival file"),
            "rival content",
            "refused commit must not touch the appeared destination"
        );
        assert!(
            !staging.exists(),
            "refused commit must still clean the owned staging tree"
        );
    }

    #[test]
    fn commit_refuses_when_empty_target_fills_and_cleans_only_staging() {
        let temp = tempfile::tempdir().expect("tempdir");
        let project = temp.path().join("calc");
        let staging = temp.path().join("staging");
        std::fs::create_dir_all(&project).expect("pre-create empty destination");
        std::fs::create_dir_all(&staging).expect("create staging");
        std::fs::write(staging.join("new.txt"), "generated").expect("write staged file");
        // The verified-empty destination fills before the commit lands.
        std::fs::write(project.join("late.txt"), "late content").expect("write late file");

        let error =
            super::commit_staged_project(&staging, &project, super::InitPreflight::EmptyDir)
                .expect_err("commit must refuse a destination that filled mid-generation");

        assert!(
            error.to_string().contains("left untouched"),
            "refusal must say the destination was preserved: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("late.txt")).expect("read late file"),
            "late content",
            "refused commit must not touch the changed destination"
        );
        assert!(
            !staging.exists(),
            "refused commit must still clean the owned staging tree"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_direct_runner_keeps_completed_output_admission() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let process = super::runner_invocation::ProcessRunner {
            #[cfg(target_os = "linux")]
            bootstrap: super::generated_runner_argv_tests::cli_bootstrap(temp.path()),
        };
        let executable = temp.path().join("runner");
        let input = temp.path().join("input λ.txt");
        std::fs::write(&input, "x").unwrap();
        // Every one of these runs leaves nothing behind, so each one proves it
        // for its own owner, also when the runner fails.
        let run = || {
            let (output, receipt) = super::run_runner_executable(
                &process,
                &executable,
                [7; 32],
                &input,
                "ambiguity-json",
                &input,
            )
            .unwrap();
            if cfg!(target_os = "linux") {
                let receipt = receipt.expect("cleanup receipt");
                assert!(receipt.is_for(&[7; 32]) && !receipt.is_for(&[8; 32]));
            } else {
                assert!(receipt.is_none(), "this platform proves no cleanup");
            }
            super::admit_runner_output(&input, "ambiguity-json", output)
        };
        let payload = r#"{"schema":"adze.ambiguity.v1","document_schema":"adze.document.v1","language":{"name":"fixture"},"ambiguities":[]}"#;
        let header = format!(
            "{{\"protocol\":\"adze.static-runner\",\"version\":2,\"operation\":\"ambiguity-json\",\"terminal\":\"output\",\"payload_bytes\":{}}}\n",
            payload.len()
        );
        let framed = format!("{header}{payload}");
        std::fs::write(
            &executable,
            format!("#!/bin/sh\n[ \"$#\" -eq 3 ] || exit 9\n[ \"$3\" = \"--adze-static-runner-protocol=2\" ] || exit 9\nprintf '%s' '{framed}'\nprintf 'legitimate stderr' >&2\n"),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = run().unwrap();
        assert_eq!(output.text(), payload);
        std::fs::write(
            &executable,
            format!("#!/bin/sh\n[ \"$#\" -eq 3 ] || exit 9\n[ \"$3\" = \"--adze-static-runner-protocol=2\" ] || exit 9\nprintf '%s' 'noise{framed}'\n"),
        )
        .unwrap();
        assert!(run().is_err());
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\n[ \"$#\" -eq 3 ] || exit 9\n[ \"$3\" = \"--adze-static-runner-protocol=2\" ] || exit 9\nprintf '%s' '{framed}'\nprintf 'Error: owned failure' >&2\nexit 7\n"
            ),
        )
        .unwrap();
        let error = run().err().unwrap();
        assert!(error.to_string().contains("owned failure"));
        assert!(error.to_string().contains("exit status: 7"));
    }

    /// Even a syntactically valid frame must be refused without native proof.
    /// The direct-executable and native-job tests exercise real positive receipts.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn admit_runner_output_requires_descendant_custody_for_success() {
        #[cfg(target_os = "linux")]
        use std::os::unix::process::ExitStatusExt as _;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt as _;
        let payload = r#"{"schema":"adze.ambiguity.v1","document_schema":"adze.document.v1","language":{"name":"fixture"},"ambiguities":[]}"#;
        let header = format!(
            "{{\"protocol\":\"adze.static-runner\",\"version\":2,\"operation\":\"ambiguity-json\",\"terminal\":\"output\",\"payload_bytes\":{}}}\n",
            payload.len()
        );
        let mut framed = header.into_bytes();
        framed.extend_from_slice(payload.as_bytes());
        let grammar = std::path::Path::new("grammar λ.rs");
        let mut valid = framed.clone();
        super::runner_protocol::unframe(&mut valid, "ambiguity-json").unwrap();
        assert_eq!(valid, payload.as_bytes());

        let output = std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: framed,
            stderr: Vec::new(),
        };
        let refused = match super::admit_runner_output(
            grammar,
            "ambiguity-json",
            super::runner_custody::CapturedOutput::unverified(output),
        ) {
            Ok(_) => panic!("a success without descendant custody must be refused"),
            Err(error) => error,
        };
        let text = format!("{refused:#}");
        assert!(text.contains("did not prove"), "{text}");
        assert!(
            !text.contains("static parse failed"),
            "custody refusal became a parse outcome: {text}"
        );
    }

    #[test]
    fn runner_root_cause_preserves_the_rule_from_the_generated_build_script() {
        let output = r#"warning: an earlier build panicked at this call
error: failed to run custom build command for `adze-cli-parse-runner-abc v0.0.0 (/tmp/parser)`

Caused by:
  process didn't exit successfully: `build-script-build` (exit status: 101)
  --- stdout
  cargo:rerun-if-changed=grammar.rs

  --- stderr
  Failed to build pure-Rust parser: checking grammars in grammar.rs
    Caused by: compiling the grammar
    Caused by: grammar.rs:3:7: Expr::Number: invalid #[adze::leaf]: expected `,`

  thread 'main' panicked at tool/src/build_parsers/pure_rust.rs:48:13
  duplicate panic message
"#;
        for data in [output.to_owned(), output.replace('\n', "\r\n")] {
            let cause = super::runner_root_cause(&data).unwrap();
            assert!(
                cause.contains("grammar.rs:3:7: Expr::Number: invalid #[adze::leaf]: expected `,`")
            );
            assert!(cause.contains("adze check"));
            assert!(!cause.contains("build-script-build") && !cause.contains("panicked"));
        }
    }

    #[test]
    fn runner_root_cause_survives_cargos_backtrace_note() {
        let output = r#"error: failed to run custom build command for `adze-cli-parse-runner-abc v0.0.0 (/tmp/parser)`
note: To improve backtraces for build dependencies, set the CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=true environment variable to enable debug information generation.

Caused by:
  process didn't exit successfully: `build-script-build` (exit status: 1)
  --- stderr
  Failed to build pure-Rust parser: grammar.rs:12:17: `Expr::Add`: type `Missing` is not declared
  Error: adze: failed to generate pure-Rust parsers from grammar.rs

  Stack backtrace:
     0: adze_tool::pure_rust_builder::build_crate_grammars
"#;
        for data in [output.to_owned(), output.replace('\n', "\r\n")] {
            let cause = super::runner_root_cause(&data).unwrap();
            assert!(cause.contains("grammar.rs:12:17: `Expr::Add`: type `Missing`"));
            assert!(cause.contains("adze check"));
            assert!(!cause.contains("adze-cli-parse-runner-") && !cause.contains("backtrace"));
        }
    }

    #[test]
    fn runner_root_cause_keeps_the_regex_diagnostic_inside_generator_stderr() {
        let output = r#"error: failed to run custom build command for `adze-cli-parse-runner-abc v0.0.0`
  --- stderr
  Failed to build pure-Rust parser: checking grammars in grammar.rs
    Caused by: grammar 'calc' cannot emit a token (invalid regex: regex parse error:
      [a
      ^
  error: unclosed character class (pattern: "[a"))
    Caused by: unsupported lexical pattern for '/[a/': invalid regex: regex parse error:
      [a
      ^
  error: unclosed character class (pattern: "[a")

  thread 'main' panicked at tool/src/build_parsers/pure_rust.rs:48:13
  error: duplicate
error: another build"#;
        for data in [output.to_owned(), output.replace('\n', "\r\n")] {
            let cause = super::runner_root_cause(&data).unwrap();
            assert!(cause.contains("unclosed character class"));
            assert!(cause.contains(r#"(pattern: "[a")"#));
            assert!(cause.contains("adze check"));
            assert!(!cause.contains("duplicate") && !cause.contains("another build"));
        }
        let multiline = r#"error: failed to run custom build command for `adze-cli-parse-runner-abc v0.0.0`
  --- stderr
  Failed to build pure-Rust parser: checking grammars in grammar.rs
    Caused by: unsupported lexical pattern for '/ab
  [cd/': invalid regex: regex parse error:
  ~~~
  1: ab
  2: [cd
     ^
  ~~~
  error: unclosed character class (pattern: "ab\n[cd")"#;
        for data in [multiline.to_owned(), multiline.replace('\n', "\r\n")] {
            let cause = super::runner_root_cause(&data).unwrap();
            assert!(cause.contains(r#"unclosed character class (pattern: "ab\n[cd")"#));
        }
        let first = output.split("  error:").next().unwrap();
        for unrelated in ["error: another build", "\n  error: duplicate"] {
            let cause = super::runner_root_cause(&format!("{first}{unrelated}")).unwrap();
            assert!(!cause.contains("duplicate") && !cause.contains("another build"));
        }
    }

    #[test]
    fn runner_root_cause_keeps_unrelated_build_errors_separate() {
        let first =
            "error: failed to run custom build command for `adze-cli-parse-runner-abc v0.0.0`";
        let other = "error: failed to run custom build command for `unrelated v1.0.0`";
        let message = "  --- stderr\n  Failed to build pure-Rust parser: wrong build";
        for output in [
            format!("{first}\n  --- stdout\n  Failed to build pure-Rust parser: wrong stream"),
            format!("{first}\n{other}\n{message}"),
        ] {
            assert_eq!(super::runner_root_cause(&output).as_deref(), Some(first));
        }
        assert_eq!(
            super::runner_root_cause(&format!("{other}\n{message}")).as_deref(),
            Some(other)
        );
    }

    #[test]
    fn runner_root_cause_explains_only_confirmed_offline_resolution_failures() {
        let missing = "error: no matching package named `postcard` found";
        let offline = "As a reminder, you're using offline mode (--offline) which can sometimes cause surprising resolution failures.";
        let output = format!(
            "{missing}\nlocation searched: registry\nrequired by package `parser`\n{offline}"
        );
        let reason = super::runner_root_cause(&output).unwrap();
        assert!(reason.contains("postcard") && reason.contains("offline"));
        assert!(reason.contains("temporary parser") && reason.contains("vendor"));
        for output in [
            missing.to_string(),
            format!("{missing}\nerror: unrelated\n{offline}"),
        ] {
            assert_eq!(super::runner_root_cause(&output).as_deref(), Some(missing));
        }
    }

    #[test]
    fn runner_root_cause_distinguishes_offline_downloads_from_other_failures() {
        let download = "error: failed to download `postcard v1.1.3`";
        let offline = "  attempting to make an HTTP request, but --offline was specified";
        let output = format!("{download}\n\nCaused by:\n{offline}");
        for data in [output.to_owned(), output.replace('\n', "\r\n")] {
            let reason = super::runner_root_cause(&data).unwrap();
            assert!(reason.contains("postcard") && reason.contains("Cargo is offline"));
        }
        for data in [
            format!("{download}\n\nCaused by:\n  connection timed out"),
            format!("{download}\nerror: unrelated\n\nCaused by:\n{offline}"),
            format!("{download}\n\nCaused by:\n  other error\n{offline}"),
        ] {
            assert_eq!(super::runner_root_cause(&data).as_deref(), Some(download));
        }
    }

    #[test]
    fn runner_root_cause_names_the_file_the_linker_could_not_open() {
        let failed = "error: linking with `link.exe` failed: exit code: 1104";
        let reason = "fatal error LNK1104: cannot open file 'C:\\a.exe'";
        assert_eq!(
            super::runner_root_cause(&format!(
                "{failed}\n  |\n  = note: \"link.exe\" \"/OUT:a.exe\"\n  = note: LINK : {reason}\n"
            )),
            Some(format!("{failed}: {reason}"))
        );
        // A later error has its own reason.
        assert_eq!(
            super::runner_root_cause(&format!("{failed}\nerror: other\n{reason}\n")).as_deref(),
            Some(failed)
        );
    }

    #[test]
    fn runner_root_cause_skips_warnings_and_keeps_location() {
        let output = "warning: unused variable\n warning: dead code\nerror[E0425]: cannot find type `Nope` in this scope\n  --> src/grammar.rs:3:16\n";
        assert_eq!(
            super::runner_root_cause(output).as_deref(),
            Some("error[E0425]: cannot find type `Nope` in this scope (--> src/grammar.rs:3:16)")
        );
    }

    #[test]
    fn runner_root_cause_does_not_borrow_a_later_diagnostics_location() {
        // The first error has no location line of its own; the `-->`
        // belongs to the second diagnostic and must not be attached.
        let output = "error: first failure without location\nerror[E0308]: second failure\n  --> src/other.rs:9:3\n";
        assert_eq!(
            super::runner_root_cause(output).as_deref(),
            Some("error: first failure without location")
        );
    }

    #[test]
    fn runner_root_cause_surfaces_runner_and_panic_errors() {
        assert_eq!(
            super::runner_root_cause("Error: \"parse_document failed: boom\"\n").as_deref(),
            Some("Error: \"parse_document failed: boom\"")
        );
        assert_eq!(
            super::runner_root_cause("thread 'main' panicked at src/main.rs:2:1:\nboom\n")
                .as_deref(),
            Some("thread 'main' panicked at src/main.rs:2:1: boom")
        );
        assert_eq!(super::runner_root_cause("warning: only noise\n"), None);
    }

    /// A stored runner may be built for one project and used from another, so its
    /// sources must not name where the grammar was.
    #[test]
    fn test_cached_runner_names_only_the_private_grammar_copy() {
        let roots = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        for (file, library) in [("grammar.rs", false), ("lib.rs", true)] {
            let [first, second] = roots.each_ref().map(|root| {
                let grammar = root.path().join(file);
                std::fs::write(&grammar, "#[adze::grammar(\"t\")]\npub mod grammar {}\n").unwrap();
                let selected = super::static_grammar::StaticGrammar::read(&grammar).unwrap();
                assert_eq!(selected.library, library);
                let spec = super::cached_runner_spec(&grammar, &selected).unwrap();
                [spec.cargo_toml, spec.build_rs, spec.main_rs]
            });
            assert_eq!(first, second);
            let copy = std::path::Path::new("grammar").join(file);
            assert!(first[1].contains(&super::rust_string_literal(copy.to_str().unwrap())));
            let manifest: toml::Table = first[0].parse().unwrap();
            if library {
                assert_eq!(manifest["lib"]["path"].as_str(), copy.to_str());
                assert!(first[2].starts_with("use adze_cli_parse_runner_input as grammar_input;"));
            } else {
                assert!(!manifest.contains_key("lib"));
                let path = std::path::Path::new("..").join(&copy);
                let path = super::rust_string_literal(path.to_str().unwrap());
                assert!(first[2].starts_with(&format!("#[path = {path}]")));
            }
        }
    }

    #[test]
    fn toml_basic_string_literal_escapes_windows_paths() {
        let literal = toml_basic_string_literal(r"\\?\D:\repo\adze\runtime");

        assert_eq!(literal, r#""\\\\?\\D:\\repo\\adze\\runtime""#);
    }

    #[test]
    fn dynamic_parse_rejected_before_any_filesystem_or_loader_work() {
        // Both paths exist, so any failure must come from the capability
        // rejection itself — not from grammar/input validation, and never
        // from loading a shared library or calling a resolved symbol.
        let temp = tempfile::tempdir().expect("tempdir");
        let grammar = temp.path().join("grammar.so");
        let input = temp.path().join("input.txt");
        std::fs::write(&grammar, "not a shared library").expect("write grammar");
        std::fs::write(&input, "1").expect("write input");

        let err = super::parse_file(
            &grammar,
            &input,
            super::OutputFormat::Tree,
            true,
            "language",
        )
        .expect_err("dynamic parse must fail");

        assert!(
            err.to_string()
                .contains("Dynamic parse mode is unavailable"),
            "dynamic rejection should be explicit: {err}"
        );
        assert!(
            err.to_string().contains("no grammar library was loaded"),
            "dynamic rejection should state nothing was loaded: {err}"
        );
        assert!(
            !err.to_string().contains("currently unimplemented"),
            "dynamic rejection must not fall through to the old partial path: {err}"
        );
    }
}
