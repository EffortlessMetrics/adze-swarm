use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::OutputFormat;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrammarTest {
    pub name: String,
    pub repo_url: String,
    pub expected_status: ExpectedStatus,
    pub blocking_features: Vec<String>,
    pub notes: Option<String>,
}

/// A prediction made when the grammar was listed. It never decides a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExpectedStatus {
    Working,
    LikelyWorking,
    Partial,
    Blocked,
}

/// Number of steps [`check_grammar_js`] runs.
pub const STEPS: usize = 3;

/// What happened when Adze imported one `grammar.js`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct GrammarCheck {
    pub parse_success: bool,
    pub convert_success: bool,
    pub build_success: bool,
    /// Why the first failed step failed. `None` only when every step passed.
    pub error: Option<String>,
    pub features_used: Vec<String>,
}

impl GrammarCheck {
    pub fn steps_passed(&self) -> usize {
        [self.parse_success, self.convert_success, self.build_success]
            .into_iter()
            .filter(|passed| *passed)
            .count()
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TestResult {
    pub grammar: String,
    pub expected: ExpectedStatus,
    #[serde(flatten)]
    pub check: GrammarCheck,
}

pub fn get_test_grammars() -> Vec<GrammarTest> {
    vec![
        // Simple grammars that should work
        GrammarTest {
            name: "json".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-json".to_string(),
            expected_status: ExpectedStatus::Working,
            blocking_features: vec![],
            notes: Some("Simple grammar, should work perfectly".to_string()),
        },
        GrammarTest {
            name: "toml".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-toml".to_string(),
            expected_status: ExpectedStatus::Working,
            blocking_features: vec![],
            notes: Some("Simple grammar, should work".to_string()),
        },
        // Grammars that likely work with precedence support
        GrammarTest {
            name: "c".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-c".to_string(),
            expected_status: ExpectedStatus::LikelyWorking,
            blocking_features: vec!["precedence".to_string()],
            notes: Some("Uses precedence, should work now".to_string()),
        },
        GrammarTest {
            name: "go".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-go".to_string(),
            expected_status: ExpectedStatus::LikelyWorking,
            blocking_features: vec!["precedence".to_string()],
            notes: Some("Uses precedence and word token".to_string()),
        },
        GrammarTest {
            name: "java".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-java".to_string(),
            expected_status: ExpectedStatus::LikelyWorking,
            blocking_features: vec!["precedence".to_string()],
            notes: Some("Uses precedence".to_string()),
        },
        // Grammars with partial support
        GrammarTest {
            name: "javascript".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-javascript".to_string(),
            expected_status: ExpectedStatus::Partial,
            blocking_features: vec!["external_scanner".to_string(), "js_functions".to_string()],
            notes: Some("Complex grammar with external scanner".to_string()),
        },
        GrammarTest {
            name: "typescript".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-typescript".to_string(),
            expected_status: ExpectedStatus::Partial,
            blocking_features: vec!["external_scanner".to_string(), "extends_js".to_string()],
            notes: Some("Extends JavaScript grammar".to_string()),
        },
        // Blocked grammars
        GrammarTest {
            name: "python".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-python".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Requires indent/dedent external scanner".to_string()),
        },
        GrammarTest {
            name: "rust".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-rust".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Requires external scanner for raw strings".to_string()),
        },
        GrammarTest {
            name: "cpp".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-cpp".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Requires external scanner".to_string()),
        },
        GrammarTest {
            name: "ruby".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-ruby".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Requires external scanner for heredocs".to_string()),
        },
        GrammarTest {
            name: "bash".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-bash".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Complex external scanner".to_string()),
        },
        // Additional popular grammars
        GrammarTest {
            name: "html".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-html".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Uses external scanner".to_string()),
        },
        GrammarTest {
            name: "css".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-css".to_string(),
            expected_status: ExpectedStatus::LikelyWorking,
            blocking_features: vec!["precedence".to_string()],
            notes: Some("Should work with precedence support".to_string()),
        },
        GrammarTest {
            name: "markdown".to_string(),
            repo_url: "https://github.com/MDeiml/tree-sitter-markdown".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Complex external scanner for blocks".to_string()),
        },
        GrammarTest {
            name: "yaml".to_string(),
            repo_url: "https://github.com/ikatyang/tree-sitter-yaml".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Requires external scanner for indentation".to_string()),
        },
        GrammarTest {
            name: "lua".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-lua".to_string(),
            expected_status: ExpectedStatus::LikelyWorking,
            blocking_features: vec!["precedence".to_string()],
            notes: Some("Should work with precedence".to_string()),
        },
        GrammarTest {
            name: "php".to_string(),
            repo_url: "https://github.com/tree-sitter/tree-sitter-php".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Complex external scanner".to_string()),
        },
        GrammarTest {
            name: "swift".to_string(),
            repo_url: "https://github.com/alex-pinkus/tree-sitter-swift".to_string(),
            expected_status: ExpectedStatus::Blocked,
            blocking_features: vec!["external_scanner".to_string()],
            notes: Some("Uses external scanner".to_string()),
        },
        GrammarTest {
            name: "kotlin".to_string(),
            repo_url: "https://github.com/fwcd/tree-sitter-kotlin".to_string(),
            expected_status: ExpectedStatus::LikelyWorking,
            blocking_features: vec!["precedence".to_string()],
            notes: Some("Should work with precedence".to_string()),
        },
    ]
}

pub fn download_grammar(test: &GrammarTest, target_dir: &Path) -> Result<PathBuf> {
    let grammar_dir = target_dir.join(&test.name);

    if grammar_dir.exists() {
        println!("  Grammar already downloaded at {:?}", grammar_dir);
        return Ok(grammar_dir);
    }

    println!("  Downloading {} from {}", test.name, test.repo_url);

    let output = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            &test.repo_url,
            grammar_dir.to_str().unwrap(),
        ])
        .output()
        .context("Failed to run git clone")?;

    if !output.status.success() {
        anyhow::bail!(
            "Failed to clone {}: {}",
            test.name,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    Ok(grammar_dir)
}

/// Find the `grammar.js` of a grammar in its checkout. A repository with several
/// grammars keeps each one in its own directory, such as `typescript/`.
pub fn grammar_js_path(checkout: &Path, name: &str) -> PathBuf {
    let root = checkout.join("grammar.js");
    [
        root.clone(),
        checkout.join(name).join("grammar.js"),
        checkout
            .join(format!("tree-sitter-{name}"))
            .join("grammar.js"),
    ]
    .into_iter()
    .find(|path| path.is_file())
    .unwrap_or(root)
}

/// Read a `grammar.js`, convert it and build its parser tables.
///
/// This does not run the parser.
pub fn check_grammar_js(grammar_js_path: &Path) -> GrammarCheck {
    let mut check = GrammarCheck::default();
    if let Err(error) = run_steps(grammar_js_path, &mut check) {
        check.error = Some(format!("{error:#}"));
    }
    check
}

fn run_steps(grammar_js_path: &Path, check: &mut GrammarCheck) -> Result<()> {
    use adze_tool::grammar_js::{GrammarJsConverter, GrammarJsParserV3, parse_grammar_js_v2};
    use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};

    let content = fs::read_to_string(grammar_js_path)
        .with_context(|| format!("Failed to read {}", grammar_js_path.display()))?;

    // Same order as `build_parser_from_grammar_js`.
    let grammar_js = match GrammarJsParserV3::new(content.clone()).parse() {
        Ok(grammar) => grammar,
        Err(v3) => {
            let grammar = parse_grammar_js_v2(&content)
                .map_err(|v2| anyhow::anyhow!("Parse error: {v3:#} (v2: {v2:#})"))?;
            check.features_used.push("v2_parser_only".to_string());
            grammar
        }
    };
    check.parse_success = true;
    for (used, feature) in [
        (!grammar_js.externals.is_empty(), "externals"),
        (!grammar_js.precedences.is_empty(), "precedences"),
        (!grammar_js.conflicts.is_empty(), "conflicts"),
        (!grammar_js.supertypes.is_empty(), "supertypes"),
        (grammar_js.word.is_some(), "word"),
    ] {
        if used {
            check.features_used.push(feature.to_string());
        }
    }

    GrammarJsConverter::new(grammar_js)
        .convert()
        .context("Convert error")?;
    check.convert_success = true;

    let out_dir = tempfile::tempdir()?;
    let options = BuildOptions {
        out_dir: out_dir.path().to_string_lossy().into_owned(),
        emit_artifacts: false,
        compress_tables: true,
    };
    build_parser_from_grammar_js(grammar_js_path, options).context("Build error")?;
    check.build_success = true;
    Ok(())
}

/// Download and check every listed grammar. Writes the report, then fails
/// unless a parser was built from each one.
pub fn run_corpus_tests(format: OutputFormat) -> Result<()> {
    let corpus_dir = PathBuf::from("corpus");
    fs::create_dir_all(&corpus_dir)?;

    let grammars = get_test_grammars();
    let mut results = vec![];

    println!("Testing {} grammars...\n", grammars.len());

    for test in &grammars {
        println!("Testing {}...", test.name);
        let check = match download_grammar(test, &corpus_dir) {
            Ok(dir) => check_grammar_js(&grammar_js_path(&dir, &test.name)),
            Err(error) => GrammarCheck {
                error: Some(format!("Download error: {error:#}")),
                ..GrammarCheck::default()
            },
        };
        match &check.error {
            None => println!("  ✅ Parser built"),
            Some(error) => println!("  ❌ {error}"),
        }
        results.push(TestResult {
            grammar: test.name.clone(),
            expected: test.expected_status,
            check,
        });
    }

    match format {
        OutputFormat::Markdown => save_report("GRAMMAR_TEST_RESULTS.md", &markdown(&results))?,
        OutputFormat::Json => save_report(
            "GRAMMAR_TEST_RESULTS.json",
            &serde_json::to_string_pretty(&results)?,
        )?,
        OutputFormat::Console => {}
    }
    require_all_built(&results)
}

fn require_all_built(results: &[TestResult]) -> Result<()> {
    let failed: Vec<_> = results
        .iter()
        .filter(|result| !result.check.build_success)
        .map(|result| result.grammar.as_str())
        .collect();
    anyhow::ensure!(
        failed.is_empty(),
        "No parser built for {} of {} grammars: {}",
        failed.len(),
        results.len(),
        failed.join(", ")
    );
    Ok(())
}

fn save_report(path: &str, report: &str) -> Result<()> {
    fs::write(path, report).with_context(|| format!("Failed to write {path}"))?;
    println!("\n📊 Report saved to {path}");
    Ok(())
}

fn markdown(results: &[TestResult]) -> String {
    let built = results.iter().filter(|r| r.check.build_success).count();
    let mut report = format!(
        "# Grammar Test Results\n\nGenerated: {}\n\n\
         Parsers built: {built} of {}. The parsers were not run.\n\n\
         | Grammar | Expected | Parse | Convert | Build | Features | Error |\n\
         |---------|----------|-------|---------|-------|----------|-------|\n",
        jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S"),
        results.len()
    );
    let mark = |passed| if passed { "✅" } else { "❌" };
    for TestResult {
        grammar,
        expected,
        check,
    } in results
    {
        let error = check.error.as_deref().unwrap_or("-");
        report.push_str(&format!(
            "| {grammar} | {expected:?} | {} | {} | {} | {} | {} |\n",
            mark(check.parse_success),
            mark(check.convert_success),
            mark(check.build_success),
            check.features_used.join(", "),
            error.replace('|', "\\|").replace('\n', " ")
        ));
    }
    report
}

/// Build a parser from one of the grammar submodules.
pub fn test_pure_rust(grammar: crate::Grammar, verbose: bool) -> Result<()> {
    let grammar_js = crate::policy::workspace_root()?
        .join("xtask/fixtures")
        .join(format!("tree-sitter-{}", grammar.name()))
        .join("grammar.js");
    anyhow::ensure!(
        grammar_js.exists(),
        "{} not found. Run `git submodule update --init xtask/fixtures` (python, rust and c only)",
        grammar_js.display()
    );

    println!("Building a {} parser...", grammar.name());
    let check = check_grammar_js(&grammar_js);
    if verbose {
        println!(
            "Read: {}, converted: {}, built: {}, features: {}",
            check.parse_success,
            check.convert_success,
            check.build_success,
            check.features_used.join(", ")
        );
    }
    if let Some(error) = check.error {
        anyhow::bail!("No parser built for {}: {error}", grammar.name());
    }
    println!("✅ Parser built. This command does not run it on example files.");
    Ok(())
}

#[cfg(test)]
pub mod fixtures {
    /// A grammar Adze can build.
    pub const BUILDS: &str = r#"
module.exports = grammar({
  name: 'tiny',
  rules: {
    source_file: $ => $.number,
    number: $ => /\d+/
  }
});
"#;

    /// Not a grammar declaration.
    pub const UNREADABLE: &str = "module.exports = nonsense(";
}

#[cfg(test)]
mod tests {
    use super::fixtures::{BUILDS, UNREADABLE};
    use super::*;

    fn check(source: &str) -> GrammarCheck {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("grammar.js");
        fs::write(&path, source).unwrap();
        check_grammar_js(&path)
    }

    fn result(grammar: &str, expected: ExpectedStatus, check: GrammarCheck) -> TestResult {
        TestResult {
            grammar: grammar.to_string(),
            expected,
            check,
        }
    }

    #[test]
    fn check_reports_each_step() {
        let good = check(BUILDS);
        assert_eq!((good.steps_passed(), &good.error), (STEPS, &None));

        let bad = check(UNREADABLE);
        assert_eq!(bad.steps_passed(), 0);
        assert!(bad.error.unwrap().contains("Parse error"));

        // Reads, but the rule it names does not exist.
        let dangling = check(&BUILDS.replace("$ => $.number", "$ => $.missing"));
        assert!(dangling.parse_success && !dangling.build_success);
        assert!(dangling.error.is_some());

        let missing = check_grammar_js(Path::new("no/such/grammar.js"));
        assert!(missing.error.unwrap().contains("no/such/grammar.js"));
    }

    #[test]
    fn grammar_js_is_found_in_multi_grammar_repositories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("grammar.js");
        assert_eq!(grammar_js_path(dir.path(), "php"), root);

        for nested in ["tree-sitter-php", "php"] {
            let nested = dir.path().join(nested);
            fs::create_dir(&nested).unwrap();
            fs::write(nested.join("grammar.js"), BUILDS).unwrap();
            assert_eq!(
                grammar_js_path(dir.path(), "php"),
                nested.join("grammar.js")
            );
        }
        assert_eq!(grammar_js_path(dir.path(), "other"), root);
        fs::write(&root, BUILDS).unwrap();
        assert_eq!(grammar_js_path(dir.path(), "php"), root);
    }

    /// A grammar that was expected to work must not count as working.
    #[test]
    fn expected_status_does_not_hide_a_failure() {
        let results = [
            result("good", ExpectedStatus::Blocked, check(BUILDS)),
            result("bad", ExpectedStatus::Working, check(UNREADABLE)),
        ];
        let error = require_all_built(&results).unwrap_err().to_string();
        assert_eq!(error, "No parser built for 1 of 2 grammars: bad");
        assert!(require_all_built(&results[..1]).is_ok());

        let report = markdown(&results);
        assert!(report.contains("Parsers built: 1 of 2"), "{report}");
        assert!(
            report.contains("| bad | Working | ❌ | ❌ | ❌ |"),
            "{report}"
        );
    }
}
