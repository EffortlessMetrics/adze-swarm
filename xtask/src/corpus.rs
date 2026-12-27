//! Import checks for downloaded Tree-sitter grammars.
//!
//! A grammar passes when Adze can build a parser from its `grammar.js`. These
//! checks do not run the parser, so they say nothing about the trees it returns
//! or about the grammar's own corpus tests.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use xshell::{Shell, cmd};

use crate::test_grammars::{STEPS, check_grammar_js, grammar_js_path};

/// Grammars to test (start with a subset)
const GRAMMARS: &[&str] = &[
    "javascript",
    "typescript",
    "rust",
    "python",
    "go",
    "java",
    "c",
    "cpp",
    "ruby",
    "bash",
];

/// Grammar test status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TestStatus {
    Pass,
    Fail(String),
    /// The grammar was not available, so nothing ran.
    NotTested(String),
}

impl TestStatus {
    pub fn reason(&self) -> Option<&str> {
        match self {
            TestStatus::Pass => None,
            TestStatus::Fail(reason) | TestStatus::NotTested(reason) => Some(reason),
        }
    }
}

/// Results for a single grammar
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrammarTestResult {
    pub name: String,
    pub status: TestStatus,
    /// Import steps passed: read `grammar.js`, convert it, build the parser.
    pub steps_passed: usize,
    pub steps_total: usize,
}

/// Overall corpus test results
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorpusTestResults {
    pub timestamp: String,
    pub total_grammars: usize,
    pub passing_grammars: usize,
    /// Grammars that failed or were not available.
    pub failing_grammars: usize,
    pub pass_rate: f64,
    pub grammar_results: BTreeMap<String, GrammarTestResult>,
}

impl CorpusTestResults {
    pub fn new(grammar_results: BTreeMap<String, GrammarTestResult>) -> Self {
        let total_grammars = grammar_results.len();
        let passing_grammars = grammar_results
            .values()
            .filter(|result| matches!(result.status, TestStatus::Pass))
            .count();
        Self {
            timestamp: jiff::Timestamp::now().to_string(),
            total_grammars,
            passing_grammars,
            failing_grammars: total_grammars - passing_grammars,
            pass_rate: if total_grammars == 0 {
                0.0
            } else {
                passing_grammars as f64 / total_grammars as f64 * 100.0
            },
            grammar_results,
        }
    }
}

pub struct CorpusRunner {
    corpus_path: PathBuf,
    output_path: PathBuf,
}

impl CorpusRunner {
    pub fn new(corpus_path: PathBuf, output_path: PathBuf) -> Self {
        Self {
            corpus_path,
            output_path,
        }
    }

    /// Test every grammar in the list. Saves the results, then fails unless
    /// all of them passed.
    pub fn run_all(&self) -> Result<()> {
        println!("Running corpus tests...");

        let results = CorpusTestResults::new(
            GRAMMARS
                .iter()
                .map(|name| ((*name).to_string(), self.test_grammar(name)))
                .collect(),
        );
        self.save_results(&results)?;

        print!("\n{}", summary(&results));
        println!("Results saved to {}", self.output_path.display());
        anyhow::ensure!(
            results.failing_grammars == 0,
            "{} of {} grammars did not pass",
            results.failing_grammars,
            results.total_grammars
        );
        Ok(())
    }

    /// Test one grammar and fail unless it passed.
    pub fn run_one(&self, grammar_name: &str) -> Result<()> {
        let result = self.test_grammar(grammar_name);
        if let Some(reason) = result.status.reason() {
            anyhow::bail!("Grammar {grammar_name} did not pass: {reason}");
        }
        println!("Grammar {grammar_name}: a parser can be built from it");
        Ok(())
    }

    fn test_grammar(&self, grammar_name: &str) -> GrammarTestResult {
        println!("Testing grammar: {grammar_name}");

        let grammar_path = self.corpus_path.join(format!("tree-sitter-{grammar_name}"));
        let (status, steps_passed) = if grammar_path.exists() {
            let check = check_grammar_js(&grammar_js_path(&grammar_path, grammar_name));
            let steps_passed = check.steps_passed();
            match check.error {
                None => (TestStatus::Pass, steps_passed),
                Some(error) => (TestStatus::Fail(error), steps_passed),
            }
        } else {
            let reason = format!(
                "{} not found. Run `cargo xtask download-corpus`",
                grammar_path.display()
            );
            (TestStatus::NotTested(reason), 0)
        };
        GrammarTestResult {
            name: grammar_name.to_string(),
            status,
            steps_passed,
            steps_total: STEPS,
        }
    }

    /// Save test results to file
    fn save_results(&self, results: &CorpusTestResults) -> Result<()> {
        fs::create_dir_all(&self.output_path)
            .with_context(|| format!("Failed to create {}", self.output_path.display()))?;
        for (file, content) in [
            (
                "corpus_results.json",
                serde_json::to_string_pretty(results)?,
            ),
            ("corpus_summary.txt", summary(results)),
        ] {
            let path = self.output_path.join(file);
            fs::write(&path, content)
                .with_context(|| format!("Failed to write {}", path.display()))?;
        }
        Ok(())
    }
}

/// Generate a text summary of results
fn summary(results: &CorpusTestResults) -> String {
    let mut out = format!(
        "Corpus Test Results - {}\n\nParsers built: {} of {} ({:.1}%)\n\n",
        results.timestamp, results.passing_grammars, results.total_grammars, results.pass_rate
    );
    for (name, result) in &results.grammar_results {
        let steps = format!("{}/{} steps", result.steps_passed, result.steps_total);
        let _ = match &result.status {
            TestStatus::Pass => writeln!(out, "✅ {name} - Pass ({steps})"),
            TestStatus::Fail(reason) => writeln!(out, "❌ {name} - Fail ({steps}): {reason}"),
            TestStatus::NotTested(reason) => writeln!(out, "⏳ {name} - Not tested: {reason}"),
        };
    }
    out
}

/// Download Tree-sitter grammar corpus
pub fn download_corpus(target_dir: &Path) -> Result<()> {
    let sh = Shell::new()?;

    println!("Downloading Tree-sitter grammar corpus...");

    // The shell's directory changes below, so keep the target independent of it.
    let target_dir = std::path::absolute(target_dir)?;
    fs::create_dir_all(&target_dir)?;

    // List of grammars to download
    let grammars = vec![
        (
            "javascript",
            "https://github.com/tree-sitter/tree-sitter-javascript",
        ),
        (
            "typescript",
            "https://github.com/tree-sitter/tree-sitter-typescript",
        ),
        ("rust", "https://github.com/tree-sitter/tree-sitter-rust"),
        (
            "python",
            "https://github.com/tree-sitter/tree-sitter-python",
        ),
        ("go", "https://github.com/tree-sitter/tree-sitter-go"),
        ("java", "https://github.com/tree-sitter/tree-sitter-java"),
        ("c", "https://github.com/tree-sitter/tree-sitter-c"),
        ("cpp", "https://github.com/tree-sitter/tree-sitter-cpp"),
        ("ruby", "https://github.com/tree-sitter/tree-sitter-ruby"),
        ("bash", "https://github.com/tree-sitter/tree-sitter-bash"),
    ];

    for (name, url) in grammars {
        let grammar_dir = target_dir.join(format!("tree-sitter-{}", name));

        if grammar_dir.exists() {
            println!("  {} already exists, updating...", name);
            sh.change_dir(&grammar_dir);
            cmd!(sh, "git pull").run()?;
        } else {
            println!("  Cloning {}...", name);
            sh.change_dir(&target_dir);
            cmd!(sh, "git clone --depth 1 {url}").run()?;
        }
    }

    println!("Corpus download complete!");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_grammars::fixtures::{BUILDS, UNREADABLE};

    fn runner(dir: &Path) -> CorpusRunner {
        CorpusRunner::new(dir.join("corpus"), dir.join("out"))
    }

    fn add_grammar(dir: &Path, name: &str, source: &str) {
        let grammar = dir.join("corpus").join(format!("tree-sitter-{name}"));
        fs::create_dir_all(&grammar).unwrap();
        fs::write(grammar.join("grammar.js"), source).unwrap();
    }

    #[test]
    fn run_all_fails_and_still_saves_results() {
        let dir = tempfile::tempdir().unwrap();
        add_grammar(dir.path(), "c", BUILDS);
        add_grammar(dir.path(), "rust", UNREADABLE);

        let error = runner(dir.path()).run_all().unwrap_err();
        assert_eq!(error.to_string(), "9 of 10 grammars did not pass");

        let saved = fs::read_to_string(dir.path().join("out/corpus_results.json")).unwrap();
        let saved: CorpusTestResults = serde_json::from_str(&saved).unwrap();
        let c = &saved.grammar_results["c"];
        assert!(matches!(c.status, TestStatus::Pass), "{c:?}");
        assert_eq!((c.steps_passed, c.steps_total), (3, 3));
        let rust = &saved.grammar_results["rust"];
        assert!(matches!(rust.status, TestStatus::Fail(_)), "{rust:?}");
        assert_eq!(rust.steps_passed, 0);
        assert!(matches!(
            saved.grammar_results["go"].status,
            TestStatus::NotTested(_)
        ));
        assert_eq!((saved.passing_grammars, saved.failing_grammars), (1, 9));
    }

    #[test]
    fn run_all_passes_when_every_grammar_builds() {
        let dir = tempfile::tempdir().unwrap();
        for name in GRAMMARS {
            add_grammar(dir.path(), name, BUILDS);
        }
        runner(dir.path()).run_all().unwrap();
    }

    #[test]
    fn run_one_reports_failure_and_missing_grammars() {
        let dir = tempfile::tempdir().unwrap();
        add_grammar(dir.path(), "c", BUILDS);
        add_grammar(dir.path(), "rust", UNREADABLE);
        runner(dir.path()).run_one("c").unwrap();
        runner(dir.path()).run_one("rust").unwrap_err();
        let missing = runner(dir.path()).run_one("go").unwrap_err();
        assert!(missing.to_string().contains("download-corpus"), "{missing}");
    }
}
