use adze_tool::pure_rust_builder::{BuildOptions, BuildResult, build_parser_for_crate};
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use colored::Colorize;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Command;
use walkdir::WalkDir;

mod doctor_report;
mod grammar_analysis;
mod runner_output;
#[cfg(target_os = "linux")]
mod runner_process;
mod runner_protocol;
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
    /// Enable verbose output
    #[arg(short, long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Commands {
    /// Initialize a new adze grammar project
    Init {
        /// Name of the grammar (single directory name; existing non-empty directories are refused)
        name: String,
        /// Output directory (defaults to current directory)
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
        /// <project>/target/adze-build)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Watch for changes and rebuild automatically
        #[arg(short, long)]
        watch: bool,
    },

    /// Parse a file using the grammar
    Parse {
        /// Grammar file to parse with (shared-library grammars are not supported)
        grammar: PathBuf,
        /// Input file to parse
        input: PathBuf,
        /// Output format (alias --output). One of: tree (default), json, sexp, dot, document-json, tree-json, diagnostics-json, ambiguity-json. Note: json prints the full document envelope.
        #[arg(short, long, visible_alias = "output", default_value = "tree")]
        format: OutputFormat,
        /// Dynamic parsing is unavailable and fails without loading anything (not implemented)
        #[arg(long)]
        dynamic: bool,
        /// Optional exported symbol (default: "language")
        #[arg(long, default_value = "language")]
        symbol: String,
    },

    /// Test grammar against test files
    Test {
        /// Path to the grammar project directory or its Cargo.toml (defaults to the current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Update test snapshots (sets INSTA_UPDATE=always for the cargo test run)
        #[arg(short, long)]
        update: bool,
    },

    /// Generate grammar documentation
    Doc {
        /// Path to grammar file
        grammar: PathBuf,
        /// Output file (defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Validate grammar syntax
    Check {
        /// Path to grammar file
        grammar: PathBuf,
    },

    /// Show grammar statistics
    Stats {
        /// Path to grammar file
        grammar: PathBuf,
    },

    /// Show version information
    Version,

    /// Diagnose project setup (read-only: toolchain, manifest, dependencies, features)
    Doctor {
        /// Path to the grammar project directory or its Cargo.toml (defaults to the current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Emit the versioned JSON report (adze.doctor.v1) instead of human text
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::ValueEnum, Clone, Debug)]
pub(crate) enum OutputFormat {
    Tree,
    Json,
    Sexp,
    Dot,
    #[value(name = "document-json")]
    DocumentJson,
    #[value(name = "tree-json")]
    TreeJson,
    #[value(name = "diagnostics-json")]
    DiagnosticsJson,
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
    let result = run_cli();
    #[cfg(target_os = "linux")]
    if let Err(error) = &result
        && let Some(signal) = error
            .downcast_ref::<runner_process::CaptureError>()
            .and_then(runner_process::CaptureError::cancellation)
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
    {
        // run_cli has released the temporary runner after bounded job cleanup.
        // Exit this process only; do not broadcast a console event to the shell.
        eprintln!("{error:#}");
        std::process::exit(event.exit_code());
    }
    result
}

fn run_cli() -> Result<()> {
    env_logger::init();
    let cli = Cli::parse();

    if cli.verbose {
        log::set_max_level(log::LevelFilter::Debug);
    }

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
                build_grammar(&path, output.as_deref())?;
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
        Commands::Doc { grammar, output } => generate_docs(&grammar, output)?,
        Commands::Check { grammar } => check_grammar(&grammar)?,
        Commands::Stats { grammar } => show_stats(&grammar)?,
        Commands::Version => print_version(),
        Commands::Doctor { path, json } => {
            let exit_code = run_doctor(&path, json)?;
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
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

    println!(
        "{} Project created at {}",
        "✅".green(),
        project_dir.display().to_string().bright_blue()
    );
    println!("\n{}", "Next steps:".bright_yellow());
    println!("  cd {}", name);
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

    // Create Cargo.toml
    let dependency_block = scaffold_dependency_block()?;
    let cargo_toml = format!(
        r#"[package]
name = "{}"
version = "0.1.0"
edition = "2024"

{}

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]

[dev-dependencies]
insta = "1.40"

[workspace]
"#,
        name, dependency_block
    );

    fs::write(project_dir.join("Cargo.toml"), cargo_toml)?;

    // Create build.rs
    let build_rs = r#"use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=src/grammar.rs");
    adze_tool::build_parsers(&PathBuf::from("src/lib.rs"));
}
"#;

    fs::write(project_dir.join("build.rs"), build_rs)?;

    // Create example grammar
    let grammar_name = name.replace('-', "_");
    let grammar_rs = format!(
        r#"//! {} grammar definition

#[adze::grammar("{}")]
pub mod grammar {{
    /// Arithmetic expression grammar.
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {{
        Number(
            #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
            i32,
        ),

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
    let crate_name = name.replace('-', "_");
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
        .expect("parse_document should return partial document facts for recoverable input");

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

An Adze arithmetic grammar for {}. This starter project keeps the default
user path small:

```text
Rust grammar types -> generated parser -> grammar::parse(...) -> typed Expr
```

## First Run

```bash
cargo test
cargo run --example parse -- "1 + 2 * 3"
```

## Which API Should I Use?

Use the typed parser when your application wants Rust values:

```rust
let expr = {}::grammar::parse("1 + 2 * 3")?;
```

Use the document parser when tooling needs diagnostics, ranges, syntax facts,
or recoverable parse data:

```rust
let document = {}::grammar::parse_document("1 +")?;
for diagnostic in document.diagnostics() {{
    eprintln!("{{diagnostic}}");
}}
```

The generated tests cover both paths:

```bash
cargo test
```

The generated example prints the typed parse result and renders parse errors
with source excerpts:

```bash
cargo run --example parse -- "1 + 2 * 3"
cargo run --example parse -- "1 + @"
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
fn build_one_grammar(root_file: &Path, output_dir: &Path) -> Result<Vec<BuildResult>> {
    if !root_file.is_file() {
        anyhow::bail!("Grammar file does not exist: {}", root_file.display());
    }
    let content = fs::read_to_string(root_file)
        .with_context(|| format!("Could not read grammar file: {}", root_file.display()))?;
    syn::parse_file(&content)
        .with_context(|| format!("Grammar syntax is invalid: {}", root_file.display()))?;

    let options = BuildOptions {
        out_dir: output_dir.to_string_lossy().into_owned(),
        emit_artifacts: false,
        compress_tables: true,
    };
    let root = root_file.to_path_buf();
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        build_parser_for_crate(&root, options)
    }))
    .map_err(|_| anyhow::anyhow!("Grammar generation panicked for {}", root_file.display()))?;
    built.with_context(|| format!("Failed to build grammar from {}", root_file.display()))
}

fn build_grammar(path: &Path, output: Option<&Path>) -> Result<()> {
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

    println!("{} Building grammar...", "🔨".blue());
    println!("  {} {}", "Output".bright_black(), output_dir.display());
    let mut built = 0;
    for root in &roots {
        println!("  {} {}", "Building".bright_black(), root.display());
        for result in build_one_grammar(root, &output_dir)? {
            println!(
                "  {} {} -> {}",
                "Built".bright_black(),
                result.grammar_name,
                result.parser_path
            );
            built += 1;
        }
    }
    if built == 0 {
        anyhow::bail!("No adze grammar definitions found in {}", path.display());
    }
    println!("{} Grammar built successfully!", "✅".green());
    Ok(())
}

fn watch_and_build(path: &Path, output: Option<PathBuf>) -> Result<()> {
    use notify::{Event, RecursiveMode, Watcher};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    println!("{} Watching for changes...", "👀".blue());

    let (tx, rx) = channel();
    let mut watcher = notify::recommended_watcher(move |res: Result<Event, _>| {
        if let Ok(event) = res {
            let _ = tx.send(event);
        }
    })?;

    watcher.watch(path, RecursiveMode::Recursive)?;

    // Initial build
    build_grammar(path, output.as_deref())?;

    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => {
                if event
                    .paths
                    .iter()
                    .any(|p| p.extension().is_some_and(|ext| ext == "rs"))
                {
                    println!("{} Change detected, rebuilding...", "🔄".yellow());
                    if let Err(e) = build_grammar(path, output.as_deref()) {
                        eprintln!("{} Build failed: {}", "❌".red(), e);
                    }
                }
            }
            Err(_) => continue,
        }
    }
}

fn parse_file(
    grammar: &Path,
    input: &Path,
    format: OutputFormat,
    dynamic: bool,
    _symbol: &str,
) -> Result<()> {
    if dynamic {
        anyhow::bail!(
            "{}",
            "Dynamic parse mode is unavailable: `adze parse --dynamic` is not implemented and no grammar library was loaded. Parse statically with `adze parse <grammar.rs> <input>` instead.".red()
        );
    }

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

    let module = single_top_level_grammar_module(&grammar)?;
    let runner = tempfile::tempdir()?;
    let src_dir = runner.path().join("src");
    fs::create_dir_all(&src_dir)?;
    fs::write(runner.path().join("Cargo.toml"), parse_runner_cargo_toml()?)?;
    fs::write(
        runner.path().join("build.rs"),
        parse_runner_build_rs(&grammar),
    )?;
    fs::write(
        src_dir.join("main.rs"),
        parse_runner_main_rs(&grammar, &module),
    )?;

    let mut output = {
        eprintln!("compiling temporary parse runner (first run may take a while)...");
        #[cfg(windows)]
        {
            use runner_windows_request::{EnvironmentChange, EnvironmentPolicy, RunnerRequest};
            let request = RunnerRequest {
                program: "cargo".into(),
                args: vec![
                    "run".into(),
                    "--quiet".into(),
                    "--manifest-path".into(),
                    runner.path().join("Cargo.toml").into_os_string(),
                    "--".into(),
                    input.clone().into_os_string(),
                    output_format.into(),
                    runner_protocol::request_token().into(),
                ],
                environment: EnvironmentPolicy::Inherit,
                changes: vec![EnvironmentChange::Set(
                    "ADZE_USE_PURE_RUST".into(),
                    "1".into(),
                )],
                cwd: None,
            };
            runner_windows::capture(
                &request,
                &std::env::current_exe()?,
                runner_windows::CARGO_RUN_POLICY,
            )
            .with_context(|| format!("static runner process for {}", grammar.display()))?
        }
        #[cfg(not(windows))]
        {
            let mut command = Command::new("cargo");
            command
                .arg("run")
                .arg("--quiet")
                .arg("--manifest-path")
                .arg(runner.path().join("Cargo.toml"))
                .arg("--")
                .arg(&input)
                .arg(output_format)
                .arg(runner_protocol::request_token())
                .env("ADZE_USE_PURE_RUST", "1");
            // Preserve input/operation positions, environment and inherited Cargo
            // cwd; the explicit private version token follows the existing args.
            // Linux owns bounded group/pipe custody. Other non-Windows platforms
            // retain the existing path and are not qualified for those bounds.
            #[cfg(target_os = "linux")]
            let output = runner_process::capture(&mut command, runner_process::CARGO_RUN_POLICY)
                .with_context(|| format!("static runner process for {}", grammar.display()))?;
            #[cfg(not(target_os = "linux"))]
            let output = command.output()?;
            output
        }
    };

    // A failed child keeps actual status/root-cause precedence even if it
    // printed a purported success frame or malformed bytes. Only successful
    // transport reaches framing, then the unchanged public-output admission.
    if output.status.success() {
        runner_protocol::unframe(&mut output.stdout, output_format).with_context(|| {
            format!("static runner protocol rejected for {}", grammar.display())
        })?;
    }
    interpret_runner_output(&grammar, output_format, output)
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
    let lines: Vec<&str> = output.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.contains("panicked at") {
            let detail = lines[index + 1..]
                .iter()
                .map(|next| next.trim())
                .find(|next| !next.is_empty());
            return Some(match detail {
                Some(detail) => format!("{trimmed} {detail}"),
                None => trimmed.to_string(),
            });
        }
        let is_error = trimmed.starts_with("Error:")
            || trimmed.starts_with("error:")
            || (trimmed.starts_with("error[") && trimmed.contains("]:"));
        if is_error {
            // Only the immediately following line can be this diagnostic's
            // location; scanning further would borrow a later error's span.
            let location = lines
                .get(index + 1)
                .map(|next| next.trim())
                .filter(|next| next.starts_with("-->"));
            return Some(match location {
                Some(location) => format!("{trimmed} ({location})"),
                None => trimmed.to_string(),
            });
        }
    }
    None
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

fn single_top_level_grammar_module(grammar: &Path) -> Result<String> {
    let content = fs::read_to_string(grammar)
        .map_err(|e| anyhow::anyhow!("Could not read grammar file {}: {}", grammar.display(), e))?;
    let file = syn::parse_file(&content)
        .map_err(|e| anyhow::anyhow!("Grammar syntax is invalid: {}: {}", grammar.display(), e))?;

    let modules = file
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(module) if has_adze_grammar_attr(&module.attrs) => {
                Some(module.ident.to_string())
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    match modules.as_slice() {
        [module] => Ok(module.clone()),
        [] => anyhow::bail!(
            "No top-level adze grammar module found in {}",
            grammar.display()
        ),
        _ => anyhow::bail!(
            "Static CLI parse supports exactly one top-level grammar module; found {} in {}",
            modules.len(),
            grammar.display()
        ),
    }
}

fn has_adze_grammar_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "grammar")
    })
}

fn parse_runner_cargo_toml() -> Result<String> {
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
        format!("{{ path = {} }}", scaffold_path_literal(&tool_path))
    } else {
        format!("{{ version = \"{version}\" }}")
    };

    Ok(format!(
        r#"[package]
name = "adze-cli-parse-runner"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
adze = {adze_dependency}
serde_json = "1"

[build-dependencies]
adze-tool = {tool_dependency}
"#
    ))
}

fn parse_runner_build_rs(grammar: &Path) -> String {
    let grammar = rust_string_literal(&grammar.display().to_string());
    format!(
        r#"fn main() {{
    let grammar = std::path::PathBuf::from({grammar});
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo:rerun-if-changed={{}}", grammar.display());
    adze_tool::build_parsers(&grammar);
}}
"#
    )
}

fn parse_runner_main_rs(grammar: &Path, module: &str) -> String {
    let grammar = rust_string_literal(&grammar.display().to_string());
    let protocol_name = rust_string_literal(runner_protocol::PROTOCOL_NAME);
    let protocol_version = runner_protocol::PROTOCOL_VERSION;
    let request_token = rust_string_literal(&runner_protocol::request_token());
    format!(
        r#"#[path = {grammar}]
mod grammar_input;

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
    let document_json = document.to_json_value();
    let output = match operation {{
        "document-json" => document_json,
        "tree-json" => serde_json::json!({{
            "schema": "adze.tree.v1",
            "document_schema": document_json["schema"].clone(),
            "language": document_json["language"].clone(),
            "tree": document_json["tree"].clone(),
        }}),
        "diagnostics-json" => serde_json::json!({{
            "schema": "adze.diagnostics.v1",
            "document_schema": document_json["schema"].clone(),
            "language": document_json["language"].clone(),
            "diagnostics": document_json["diagnostics"].clone(),
        }}),
        "ambiguity-json" => serde_json::json!({{
            "schema": "adze.ambiguity.v1",
            "document_schema": document_json["schema"].clone(),
            "language": document_json["language"].clone(),
            "ambiguities": document_json["ambiguities"].clone(),
        }}),
        other => return Err(format!("unsupported output format: {{other}}").into()),
    }};

    // Preserve the prior public pretty-JSON bytes and its single newline.
    // The private terminal reports completed serialization, not parse success.
    let payload = format!("{{}}\n", serde_json::to_string_pretty(&output)?);
    let header = serde_json::json!({{
        "protocol": {protocol_name},
        "version": {protocol_version},
        "operation": operation,
        "terminal": "output",
        "payload_bytes": payload.len(),
    }});
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    serde_json::to_writer(&mut stdout, &header)?;
    stdout.write_all(b"\n")?;
    stdout.write_all(payload.as_bytes())?;
    stdout.flush()?;
    Ok(())
}}
"#
    )
}

fn rust_string_literal(value: &str) -> String {
    format!("{value:?}")
}

/// Render a canonicalized path for a generated `Cargo.toml`.
///
/// Windows `canonicalize()` returns verbatim paths (`\\?\C:\...` or
/// `\\?\UNC\server\share\...`). Those prefixes must not leak into a
/// beginner's first project file, so strip them to the plain form Cargo
/// and humans expect.
fn scaffold_path_literal(path: &std::path::Path) -> String {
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
    let plain = if plain_candidate == rendered || resolves_same {
        plain_candidate
    } else {
        rendered
    };
    toml_basic_string_literal(&plain)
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

/// Outcome of one bounded `--version` probe.
enum VersionProbe {
    Passed(String),
    Missing(String),
    Unknown(String),
}

/// Run `<program> --version` with a hard deadline; never through a shell and
/// never longer than five seconds, so a hung shim cannot hang the doctor.
fn probe_version(program: &str) -> VersionProbe {
    let spawned = std::process::Command::new(program)
        .arg("--version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return VersionProbe::Missing(program.to_string());
        }
        Err(error) => return VersionProbe::Unknown(format!("{program}: {error}")),
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let Some(output) = child.wait_with_output().ok() else {
                    return VersionProbe::Unknown(format!(
                        "{program} --version output could not be collected"
                    ));
                };
                if !output.status.success() {
                    return VersionProbe::Unknown(format!(
                        "{program} --version exited with {}",
                        output.status
                    ));
                }
                let version = String::from_utf8(output.stdout)
                    .ok()
                    .and_then(|text| text.lines().next().map(str::trim).map(str::to_owned))
                    .filter(|line| !line.is_empty());
                return match version {
                    Some(line) => VersionProbe::Passed(line),
                    None => VersionProbe::Unknown(format!(
                        "{program} --version produced no usable output"
                    )),
                };
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return VersionProbe::Unknown(format!(
                    "{program} --version did not finish within 5 seconds"
                ));
            }
            Err(error) => {
                return VersionProbe::Unknown(format!("{program}: {error}"));
            }
        }
    }
}

fn toolchain_finding() -> doctor_report::Finding {
    use doctor_report::{Finding, Status};
    let install = "Install Rust with rustup (https://rustup.rs), then re-run `adze doctor`.";
    match (probe_version("rustc"), probe_version("cargo")) {
        (VersionProbe::Passed(rustc), VersionProbe::Passed(cargo)) => Finding {
            status: Status::Passed,
            message: format!("{rustc}; {cargo}"),
            next_action: None,
        },
        (VersionProbe::Missing(program), _) | (_, VersionProbe::Missing(program)) => Finding {
            status: Status::Blocked,
            message: format!("`{program}` was not found on PATH"),
            next_action: Some(install.into()),
        },
        (VersionProbe::Unknown(detail), _) | (_, VersionProbe::Unknown(detail)) => Finding {
            status: Status::Unknown,
            message: detail,
            next_action: Some(
                "Run `rustc --version` and `cargo --version` yourself and fix any error they report, then re-run `adze doctor`.".into(),
            ),
        },
    }
}

/// Manifest lines with TOML comments removed (`#` inside quotes is kept).
fn manifest_code_lines(manifest: &str) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let mut section = String::new();
    for raw in manifest.lines() {
        let mut code = String::new();
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for ch in raw.chars() {
            if escaped {
                code.push(ch);
                escaped = false;
            } else if quote == Some('"') && ch == '\\' {
                code.push(ch);
                escaped = true;
            } else if quote.is_some() && ch == quote.unwrap() {
                code.push(ch);
                quote = None;
            } else if quote.is_none() && (ch == '"' || ch == '\'') {
                code.push(ch);
                quote = Some(ch);
            } else if quote.is_none() && ch == '#' {
                break;
            } else {
                code.push(ch);
            }
        }
        let trimmed = code.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
        }
        lines.push((section.clone(), code));
    }
    lines
}

fn is_dependencies_table(section: &str) -> bool {
    let parts: Vec<&str> = section.split('.').map(str::trim).collect();
    matches!(
        parts.as_slice(),
        ["dependencies"]
            | ["build-dependencies"]
            | ["dev-dependencies"]
            | ["workspace", "dependencies"]
    ) || (parts.first() == Some(&"target")
        && matches!(parts.last(), Some(part) if matches!(*part, "dependencies" | "build-dependencies" | "dev-dependencies")))
}

fn dependency_entry_name(section: &str) -> Option<String> {
    let parts: Vec<&str> = section.split('.').map(str::trim).collect();
    let table = parts.iter().rposition(|part| {
        matches!(
            *part,
            "dependencies" | "build-dependencies" | "dev-dependencies"
        )
    })?;
    parts
        .get(table + 1)
        .map(|name| name.trim_matches(|c| c == '"' || c == '\'').to_string())
}

fn line_key(line: &str) -> String {
    line.split('=')
        .next()
        .unwrap_or_default()
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string()
}

/// Extract `path = "..."` values only from dependency declarations, so
/// `[[bin]] path`, `[lib] path`, and commented-out entries cannot block or
/// clear the dependencies check.
fn manifest_path_deps(lines: &[(String, String)]) -> Vec<String> {
    let mut deps = Vec::new();
    for (section, line) in lines {
        if !is_dependencies_table(section) && dependency_entry_name(section).is_none() {
            continue;
        }
        let bytes = line.as_bytes();
        let mut start = 0;
        while let Some(found) = line[start..].find("path") {
            let at = start + found;
            let before_ok = at == 0
                || !matches!(bytes[at - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-');
            let rest = line[at + 4..].trim_start();
            if before_ok && rest.starts_with('=') {
                let rest = rest[1..].trim_start();
                if let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'')
                    && let Some(end) = rest[1..].find(quote)
                {
                    deps.push(rest[1..1 + end].to_string());
                }
            }
            start = at + 4;
        }
    }
    deps
}

fn has_adze_dependency(lines: &[(String, String)]) -> bool {
    lines.iter().any(|(section, line)| {
        dependency_entry_name(section).is_some_and(|name| name == "adze" || name == "adze-tool")
            || (is_dependencies_table(section)
                && matches!(line_key(line).as_str(), "adze" | "adze-tool"))
    })
}

fn dependencies_finding(manifest_path: &Path, manifest: &str) -> doctor_report::Finding {
    use doctor_report::{Finding, Status};
    let lines = manifest_code_lines(manifest);
    if !has_adze_dependency(&lines) {
        return Finding {
            status: Status::Blocked,
            message: "The selected manifest does not depend on adze or adze-tool".into(),
            next_action: Some(
                "Add the adze runtime and adze-tool build dependencies shown by `adze init`, then re-run `adze doctor`.".into(),
            ),
        };
    }
    let project_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let path_deps = manifest_path_deps(&lines);
    let missing: Vec<&String> = path_deps
        .iter()
        .filter(|dep| !project_dir.join(dep.as_str()).exists())
        .collect();
    if let Some(first) = missing.first() {
        return Finding {
            status: Status::Blocked,
            message: format!(
                "{} path dependenc{} in the manifest do not exist (first: {first})",
                missing.len(),
                if missing.len() == 1 { "y" } else { "ies" }
            ),
            next_action: Some(
                "Restore the missing path dependency or update its `path` in Cargo.toml, then re-run `adze doctor`. (Registry dependencies are not contacted.)".into(),
            ),
        };
    }
    Finding {
        status: Status::Passed,
        message:
            "Manifest depends on adze and every path dependency exists (registry not contacted)"
                .into(),
        next_action: None,
    }
}

fn features_finding(manifest: &str) -> doctor_report::Finding {
    use doctor_report::{Finding, Status};
    let maps_pure_rust = manifest_code_lines(manifest)
        .iter()
        .any(|(section, line)| section.trim() == "features" && line.contains("adze/pure-rust"));
    if maps_pure_rust {
        Finding {
            status: Status::Passed,
            message: "A feature maps to `adze/pure-rust`, matching the starter project".into(),
            next_action: None,
        }
    } else {
        Finding {
            status: Status::Unknown,
            message: "No feature maps to `adze/pure-rust`; the pure-Rust parser may not be enabled".into(),
            next_action: Some(
                "Add `pure-rust = [\"adze/pure-rust\"]` under [features] (as `adze init` generates), or confirm your project enables it another way.".into(),
            ),
        }
    }
}

fn record_doctor(
    report: &mut doctor_report::DoctorReport,
    id: doctor_report::CheckId,
    finding: doctor_report::Finding,
) -> Result<()> {
    report
        .record(id, finding)
        .map_err(|message| anyhow::anyhow!(message))
}

/// Read-only `adze doctor`: same manifest resolution as `adze test`, bounded
/// offline probes, no builds, no writes, and no environment dumps.
fn run_doctor(path: &Path, json: bool) -> Result<u8> {
    use doctor_report::{CheckId, DoctorReport, Finding, Status};

    let requested = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    let mut report = DoctorReport::default();
    let manifest = resolve_project_manifest(&requested);
    match &manifest {
        Ok(manifest_path) => {
            record_doctor(&mut report,
                CheckId::Project,
                Finding {
                    status: Status::Passed,
                    message: "Selected project has a Cargo.toml (path withheld; re-run with an explicit project path to change it)".into(),
                    next_action: None,
                },
            )?;
            match fs::read_to_string(manifest_path) {
                Ok(text) => {
                    record_doctor(
                        &mut report,
                        CheckId::Dependencies,
                        dependencies_finding(manifest_path, &text),
                    )?;
                    record_doctor(&mut report, CheckId::Features, features_finding(&text))?;
                }
                Err(error) => {
                    let blocked = |message: String| Finding {
                        status: Status::Blocked,
                        message,
                        next_action: Some(
                            "Make the selected Cargo.toml readable, then re-run `adze doctor`."
                                .into(),
                        ),
                    };
                    record_doctor(
                        &mut report,
                        CheckId::Dependencies,
                        blocked(format!("Could not read the selected Cargo.toml: {error}")),
                    )?;
                    record_doctor(
                        &mut report,
                        CheckId::Features,
                        blocked(
                            "Features were not checked because the manifest is unreadable".into(),
                        ),
                    )?;
                }
            }
        }
        Err(_) => {
            record_doctor(&mut report,
                CheckId::Project,
                Finding {
                    status: Status::Blocked,
                    message: "The selected path is not an Adze project directory or Cargo.toml"
                        .into(),
                    next_action: Some(
                        "Run `adze doctor` inside an Adze project, pass a project directory or Cargo.toml path, or create one with `adze init <name>`.".into(),
                    ),
                },
            )?;
            let not_run = |what: &str| Finding {
                status: Status::NotRun,
                message: format!("{what} were not checked because no project was selected"),
                next_action: Some(
                    "Select a readable Adze project first, then re-run `adze doctor`.".into(),
                ),
            };
            record_doctor(&mut report, CheckId::Dependencies, not_run("Dependencies"))?;
            record_doctor(&mut report, CheckId::Features, not_run("Features"))?;
        }
    }
    record_doctor(&mut report, CheckId::Toolchain, toolchain_finding())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.as_json()).context("render doctor JSON")?
        );
    } else {
        print!("{}", report.render_text());
    }
    Ok(report.summary().exit_code())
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

fn generate_docs(grammar: &Path, output: Option<PathBuf>) -> Result<()> {
    println!("{} Generating documentation...", "📚".blue());

    let content = fs::read_to_string(grammar)?;

    // Simple doc generation - extract doc comments
    let mut docs = String::from("# Grammar Documentation\n\n");

    for line in content.lines() {
        if line.trim().starts_with("///") {
            docs.push_str(line.trim_start_matches("///").trim());
            docs.push('\n');
        }
    }

    if let Some(output) = output {
        fs::write(output, docs)?;
        println!("{} Documentation written to file", "✅".green());
    } else {
        println!("{}", docs);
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
    println!(
        "    {} {}",
        "Conflicts:".bright_black(),
        result.build_stats.conflict_cells
    );
}

fn print_version() {
    println!("adze {}", env!("CARGO_PKG_VERSION"));
}

#[cfg(test)]
mod generated_runner_argv_tests;

#[cfg(test)]
mod tests {
    use super::toml_basic_string_literal;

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
