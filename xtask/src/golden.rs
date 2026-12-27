//! Golden files for `NODE_TYPES.json`.
//!
//! The arithmetic golden is a snapshot of Adze's own output for
//! `example/src/arithmetic.rs`. The others come from the tree-sitter CLI, so
//! only `generate-golden` may write them.

use anyhow::{Context, Result, bail, ensure};
use console::style;
use serde_json::Value;
use similar::{ChangeTag, TextDiff};
use std::fs;
use std::path::{Path, PathBuf};
use xshell::{Shell, cmd};

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate, build_parser_from_json};

use crate::Grammar;

const GOLDEN_DIR: &str = "tests/golden";
const TEMP_DIR: &str = "target/golden-temp";
const NODE_TYPES: &str = "NODE_TYPES.json";
const GRAMMAR_JSON: &str = "grammar.json";
/// Files the tree-sitter CLI writes, and their names in the golden directory.
const TREE_SITTER_FILES: [(&str, &str); 2] = [
    ("src/node-types.json", NODE_TYPES),
    ("src/grammar.json", GRAMMAR_JSON),
];

pub fn generate_golden(sh: &Shell, grammar: Grammar, force: bool) -> Result<()> {
    let golden_dir = golden_path(grammar);

    if golden_dir.exists() && !force {
        bail!(
            "Golden files already exist for {}. Use --force to regenerate.",
            grammar.name()
        );
    }

    println!(
        "Generating golden files for {}...",
        style(grammar.name()).cyan()
    );

    match grammar {
        Grammar::Arithmetic => write_arithmetic(&golden_dir)?,
        _ => generate_external_golden(sh, grammar, &golden_dir)?,
    }

    println!(
        "{} Golden files generated successfully!",
        style("✓").green()
    );
    Ok(())
}

fn generate_external_golden(sh: &Shell, grammar: Grammar, golden_dir: &Path) -> Result<()> {
    let repo_url = grammar
        .repo_url()
        .with_context(|| format!("No repository URL for {}", grammar.name()))?;

    // Clone or update the grammar repository
    let checkout = project_root().join(TEMP_DIR).join(grammar.name());
    if checkout.exists() {
        let _dir = sh.push_dir(&checkout);
        cmd!(sh, "git pull").run()?;
    } else {
        cmd!(sh, "git clone {repo_url} {checkout}").run()?;
    }

    // Generate using tree-sitter CLI
    let _dir = sh.push_dir(&checkout);
    cmd!(sh, "npm install")
        .run()
        .context("Failed to install dependencies. Is npm installed?")?;
    cmd!(sh, "npx tree-sitter generate")
        .run()
        .context("Failed to generate grammar. Is tree-sitter CLI installed?")?;

    copy_tree_sitter_files(&checkout, golden_dir)
}

/// Copy the generated files, or change nothing if one is missing.
fn copy_tree_sitter_files(checkout: &Path, golden_dir: &Path) -> Result<()> {
    for (src, _) in TREE_SITTER_FILES {
        ensure!(
            checkout.join(src).is_file(),
            "tree-sitter did not write {}",
            checkout.join(src).display()
        );
    }
    fs::create_dir_all(golden_dir)?;
    for (src, dst) in TREE_SITTER_FILES {
        fs::copy(checkout.join(src), golden_dir.join(dst))
            .with_context(|| format!("Failed to copy {src} to {dst}"))?;
    }
    Ok(())
}

pub fn diff_golden(grammar: Grammar, verbose: bool) -> Result<()> {
    diff_golden_dir(grammar, &golden_path(grammar), verbose)
}

fn diff_golden_dir(grammar: Grammar, golden_dir: &Path, verbose: bool) -> Result<()> {
    let golden_file = golden_dir.join(NODE_TYPES);
    let golden = fs::read_to_string(&golden_file).with_context(|| {
        format!(
            "No golden file at {}. Run 'cargo xtask generate-golden {}' first",
            golden_file.display(),
            grammar.name()
        )
    })?;
    let golden = normalize(&golden)
        .with_context(|| format!("{} is not a node type list", golden_file.display()))?;
    let current = normalize(&current_node_types(grammar, golden_dir)?)?;

    if golden != current {
        println!("{} Differs: {NODE_TYPES}", style("✗").red());
        if verbose {
            print_diff(&pretty(&golden)?, &pretty(&current)?);
        }
        bail!(
            "Golden test failed for {}. Adze's node types differ from {}",
            grammar.name(),
            golden_file.display()
        );
    }
    println!("{} Matches: {NODE_TYPES}", style("✓").green());
    Ok(())
}

pub fn update_golden(grammar: Grammar) -> Result<()> {
    ensure!(
        matches!(grammar, Grammar::Arithmetic),
        "The {name} golden files come from tree-sitter, so Adze's output can't replace them. \
         Run 'cargo xtask generate-golden {name} --force' to refresh them",
        name = grammar.name()
    );
    write_arithmetic(&golden_path(grammar))?;
    println!("{} Updated: {NODE_TYPES}", style("✓").green());
    Ok(())
}

pub fn test_all_golden(verbose: bool) -> Result<()> {
    let mut compared = 0;
    let mut failed = vec![];

    for grammar in [
        Grammar::Arithmetic,
        Grammar::Javascript,
        Grammar::Rust,
        Grammar::Python,
        Grammar::C,
    ] {
        if !golden_path(grammar).exists() {
            println!(
                "{} Skipping {} (no golden files)",
                style("→").yellow(),
                grammar.name()
            );
            continue;
        }

        println!("\nTesting {}...", style(grammar.name()).cyan());
        compared += 1;
        if let Err(e) = diff_golden(grammar, verbose) {
            eprintln!("{} {}: {e:#}", style("✗").red(), grammar.name());
            failed.push(grammar.name());
        }
    }

    ensure!(compared > 0, "No golden files found, so nothing was tested");
    ensure!(
        failed.is_empty(),
        "Golden tests failed for: {}",
        failed.join(", ")
    );
    println!("{} {compared} golden test(s) passed", style("✓").green());
    Ok(())
}

fn write_arithmetic(golden_dir: &Path) -> Result<()> {
    let node_types = current_node_types(Grammar::Arithmetic, golden_dir)?;
    fs::create_dir_all(golden_dir)?;
    fs::write(
        golden_dir.join(NODE_TYPES),
        pretty(&normalize(&node_types)?)?,
    )?;
    Ok(())
}

/// The node types Adze produces for this grammar now.
fn current_node_types(grammar: Grammar, golden_dir: &Path) -> Result<String> {
    let out_dir = tempfile::tempdir()?;
    let options = BuildOptions {
        out_dir: out_dir.path().to_string_lossy().into_owned(),
        emit_artifacts: false,
        compress_tables: true,
    };
    let result = match grammar {
        Grammar::Arithmetic => {
            let source = project_root().join("example/src/arithmetic.rs");
            build_parser_for_crate(&source, options)?
                .into_iter()
                .find(|result| result.grammar_name == "arithmetic")
                .with_context(|| format!("No arithmetic grammar in {}", source.display()))?
        }
        _ => {
            // Use the grammar that produced the golden node types.
            let source = golden_dir.join(GRAMMAR_JSON);
            let json = fs::read_to_string(&source)
                .with_context(|| format!("Failed to read {}", source.display()))?;
            build_parser_from_json(json, options)
                .with_context(|| format!("Adze can't build {}", source.display()))?
        }
    };
    Ok(result.node_types_json)
}

/// Sort the entries, whose order carries no meaning. Comparing the parsed
/// values also ignores the order of keys.
fn normalize(node_types: &str) -> Result<Vec<Value>> {
    let mut entries: Vec<Value> = serde_json::from_str(node_types)?;
    ensure!(!entries.is_empty(), "the node type list is empty");
    entries.sort_by_key(|entry| (entry["type"].to_string(), entry["named"].to_string()));
    Ok(entries)
}

fn pretty(entries: &[Value]) -> Result<String> {
    Ok(serde_json::to_string_pretty(entries)? + "\n")
}

fn print_diff(golden: &str, current: &str) {
    let diff = TextDiff::from_lines(golden, current);

    println!("\n{}", style("Diff:").bold());
    for change in diff.iter_all_changes() {
        let (sign, style_color) = match change.tag() {
            ChangeTag::Delete => ("-", console::Style::new().red()),
            ChangeTag::Insert => ("+", console::Style::new().green()),
            ChangeTag::Equal => (" ", console::Style::new().dim()),
        };

        print!(
            "{} {}",
            style_color.apply_to(sign),
            style_color.apply_to(change)
        );
    }
    println!();
}

fn golden_path(grammar: Grammar) -> PathBuf {
    project_root().join(GOLDEN_DIR).join(grammar.name())
}

fn project_root() -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop(); // Remove 'xtask'
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_GRAMMAR: &str = r#"{
        "name": "tiny",
        "rules": {
            "source_file": {"type": "SYMBOL", "name": "number"},
            "number": {"type": "PATTERN", "value": "\\d+"}
        }
    }"#;

    #[test]
    fn checked_in_arithmetic_golden_is_current() {
        diff_golden(Grammar::Arithmetic, true)
            .expect("if the change is intended, run `cargo xtask update-golden arithmetic`");
    }

    #[test]
    fn changed_node_type_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_arithmetic(dir.path()).unwrap();
        diff_golden_dir(Grammar::Arithmetic, dir.path(), false).unwrap();

        let path = dir.path().join(NODE_TYPES);
        let golden = fs::read_to_string(&path).unwrap();
        fs::write(&path, golden.replace("Expression_Mul", "Expression_Div")).unwrap();
        let error = diff_golden_dir(Grammar::Arithmetic, dir.path(), false).unwrap_err();
        assert!(error.to_string().contains("differ"), "{error:#}");
    }

    #[test]
    fn external_golden_is_compared_with_a_real_build() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NODE_TYPES);
        fs::write(dir.path().join(GRAMMAR_JSON), TINY_GRAMMAR).unwrap();

        // An empty list used to match the empty list written for these grammars.
        fs::write(&path, "[]").unwrap();
        diff_golden_dir(Grammar::Rust, dir.path(), false).unwrap_err();

        fs::write(&path, r#"[{"type": "other", "named": true}]"#).unwrap();
        diff_golden_dir(Grammar::Rust, dir.path(), false).unwrap_err();

        let current = current_node_types(Grammar::Rust, dir.path()).unwrap();
        fs::write(&path, &current).unwrap();
        diff_golden_dir(Grammar::Rust, dir.path(), false).unwrap();

        // tree-sitter orders entries and keys differently.
        let mut entries: Vec<Value> = serde_json::from_str(&current).unwrap();
        assert!(entries.len() > 1);
        entries.reverse();
        for entry in &mut entries {
            *entry = entry
                .as_object()
                .unwrap()
                .clone()
                .into_iter()
                .rev()
                .collect();
        }
        fs::write(&path, pretty(&entries).unwrap()).unwrap();
        diff_golden_dir(Grammar::Rust, dir.path(), false).unwrap();
    }

    #[test]
    fn update_refuses_to_replace_tree_sitter_output() {
        let error = update_golden(Grammar::Rust).unwrap_err().to_string();
        assert!(error.contains("generate-golden rust --force"), "{error}");
        assert!(!golden_path(Grammar::Rust).exists());
    }

    #[test]
    fn missing_tree_sitter_output_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (checkout, golden) = (dir.path().join("checkout"), dir.path().join("golden"));
        fs::create_dir_all(checkout.join("src")).unwrap();
        fs::write(checkout.join("src/node-types.json"), "[]").unwrap();
        copy_tree_sitter_files(&checkout, &golden).unwrap_err();
        assert!(!golden.exists());

        fs::write(checkout.join("src/grammar.json"), TINY_GRAMMAR).unwrap();
        copy_tree_sitter_files(&checkout, &golden).unwrap();
        assert!(golden.join(GRAMMAR_JSON).exists() && golden.join(NODE_TYPES).exists());
    }
}
