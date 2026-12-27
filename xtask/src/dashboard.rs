//! Dashboard generation and management

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::corpus::{CorpusTestResults, TestStatus};

/// Dashboard data structure.
///
/// Holds only what `test-corpus` measured. Speed, memory use, query support and
/// adoption have no measured source here, so the dashboard does not show them.
#[derive(Debug, Serialize, Deserialize)]
pub struct DashboardData {
    pub last_updated: String,
    /// When the corpus results behind this data were produced.
    pub corpus_tested_at: String,
    pub grammar_status: Vec<GrammarStatus>,
    pub corpus_results: CorpusResults,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GrammarStatus {
    pub name: String,
    pub outcome: Outcome,
    /// Import steps passed, out of `steps_total`.
    pub steps_passed: usize,
    pub steps_total: usize,
    pub issues: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Builds,
    Fails,
    NotTested,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CorpusResults {
    pub total_grammars: usize,
    pub passing: usize,
    pub failing: usize,
    pub not_tested: usize,
    pub pass_rate: f64,
}

/// Generate dashboard data from test results
pub fn generate_dashboard_data(input_dir: &Path, output_file: &Path) -> Result<()> {
    println!("Generating dashboard data...");

    let data = dashboard_data(&load_corpus_results(input_dir)?);

    if let Some(parent) = output_file.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(&data)?;
    fs::write(output_file, json)
        .with_context(|| format!("Failed to write {}", output_file.display()))?;

    println!("Dashboard data generated at: {}", output_file.display());
    Ok(())
}

fn dashboard_data(results: &CorpusTestResults) -> DashboardData {
    let grammar_status = generate_grammar_status(results);
    let count = |outcome| {
        grammar_status
            .iter()
            .filter(|status| status.outcome == outcome)
            .count()
    };
    let corpus_results = CorpusResults {
        total_grammars: grammar_status.len(),
        passing: count(Outcome::Builds),
        failing: count(Outcome::Fails),
        not_tested: count(Outcome::NotTested),
        pass_rate: results.pass_rate,
    };
    DashboardData {
        last_updated: jiff::Timestamp::now().to_string(),
        corpus_tested_at: results.timestamp.clone(),
        grammar_status,
        corpus_results,
    }
}

/// Load corpus test results
fn load_corpus_results(input_dir: &Path) -> Result<CorpusTestResults> {
    let results_file = input_dir.join("corpus_results.json");
    let json = fs::read_to_string(&results_file).with_context(|| {
        format!(
            "Failed to read {}. Run `cargo xtask test-corpus` first",
            results_file.display()
        )
    })?;
    serde_json::from_str(&json)
        .with_context(|| format!("Failed to parse {}", results_file.display()))
}

/// Generate grammar status from corpus results
fn generate_grammar_status(results: &CorpusTestResults) -> Vec<GrammarStatus> {
    let mut status_list: Vec<_> = results
        .grammar_results
        .values()
        .map(|result| GrammarStatus {
            name: result.name.clone(),
            outcome: match result.status {
                TestStatus::Pass => Outcome::Builds,
                TestStatus::Fail(_) => Outcome::Fails,
                TestStatus::NotTested(_) => Outcome::NotTested,
            },
            steps_passed: result.steps_passed,
            steps_total: result.steps_total,
            issues: result
                .status
                .reason()
                .map(str::to_owned)
                .into_iter()
                .collect(),
        })
        .collect();
    status_list.sort_by(|a, b| a.name.cmp(&b.name));
    status_list
}

/// Initialize dashboard project
pub fn init_dashboard(dir: &Path) -> Result<()> {
    println!("Initializing dashboard at: {}", dir.display());

    // Create directory structure
    fs::create_dir_all(dir)?;
    fs::create_dir_all(dir.join("src"))?;
    fs::create_dir_all(dir.join("dist"))?;

    // Create index.html
    let index_html = include_str!("../../dashboard-template/index.html");
    fs::write(dir.join("index.html"), index_html)?;

    // Create CSS
    let style_css = include_str!("../../dashboard-template/style.css");
    fs::write(dir.join("style.css"), style_css)?;

    // Create JavaScript
    let dashboard_js = include_str!("../../dashboard-template/dashboard.js");
    fs::write(dir.join("src/dashboard.js"), dashboard_js)?;

    // Create package.json
    let package_json = r#"{
  "name": "adze-dashboard",
  "version": "1.0.0",
  "description": "Compatibility dashboard for Adze",
  "scripts": {
    "build": "cp index.html style.css dist/ && cp src/dashboard.js dist/",
    "serve": "python3 -m http.server 8000 --directory dist"
  }
}"#;
    fs::write(dir.join("package.json"), package_json)?;

    // Create README
    let readme = r#"# Adze Compatibility Dashboard

This dashboard shows which upstream Tree-sitter grammars Adze can build a parser from.

## Building

```bash
npm run build
```

## Running Locally

```bash
npm run serve
```

Then open http://localhost:8000 in your browser.

## Updating Data

Test the grammars, then turn the results into dashboard data. `test-corpus`
exits with an error when any grammar fails. It still writes its results.

```bash
cargo xtask download-corpus
cargo xtask test-corpus
cargo xtask dashboard-data --output dashboard/dist/data.json
```
"#;
    fs::write(dir.join("README.md"), readme)?;

    println!("Dashboard initialized successfully!");
    println!("To view the dashboard:");
    println!("  1. cd {}", dir.display());
    println!("  2. npm run build");
    println!("  3. npm run serve");
    println!("  4. Open http://localhost:8000");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::GrammarTestResult;

    fn result(name: &str, status: TestStatus, steps_passed: usize) -> (String, GrammarTestResult) {
        let result = GrammarTestResult {
            name: name.to_string(),
            status,
            steps_passed,
            steps_total: 3,
        };
        (name.to_string(), result)
    }

    #[test]
    fn dashboard_contains_only_corpus_measurements() {
        let input = tempfile::tempdir().unwrap();
        let results = CorpusTestResults::new(
            [
                result("json", TestStatus::Pass, 3),
                result("rust", TestStatus::Fail("no scanner".to_string()), 2),
                result("ruby", TestStatus::NotTested("missing".to_string()), 0),
            ]
            .into(),
        );
        fs::write(
            input.path().join("corpus_results.json"),
            serde_json::to_string(&results).unwrap(),
        )
        .unwrap();
        let output = input.path().join("site/data.json");
        generate_dashboard_data(input.path(), &output).unwrap();

        let mut data: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(output).unwrap()).unwrap();
        // Compare the whole document so a new unmeasured field fails here.
        assert!(
            data.as_object_mut()
                .unwrap()
                .remove("last_updated")
                .is_some()
        );
        let rate = data["corpus_results"]["pass_rate"].take().as_f64().unwrap();
        assert!((rate - 100.0 / 3.0).abs() < 1e-9);
        assert_eq!(
            data,
            serde_json::json!({
                "corpus_tested_at": results.timestamp,
                "grammar_status": [
                    {"name": "json", "outcome": "builds", "steps_passed": 3, "steps_total": 3, "issues": []},
                    {"name": "ruby", "outcome": "not_tested", "steps_passed": 0, "steps_total": 3, "issues": ["missing"]},
                    {"name": "rust", "outcome": "fails", "steps_passed": 2, "steps_total": 3, "issues": ["no scanner"]},
                ],
                "corpus_results": {
                    "total_grammars": 3, "passing": 1, "failing": 1, "not_tested": 1, "pass_rate": null,
                },
            })
        );
    }

    #[test]
    fn dashboard_needs_corpus_results() {
        let input = tempfile::tempdir().unwrap();
        let output = input.path().join("data.json");
        let error = generate_dashboard_data(input.path(), &output).unwrap_err();
        assert!(format!("{error:#}").contains("test-corpus"), "{error:#}");
        assert!(!output.exists());
    }

    /// Every element the script fills must exist in the page.
    #[test]
    fn dashboard_script_and_page_agree() {
        let html = include_str!("../../dashboard-template/index.html");
        let script = include_str!("../../dashboard-template/dashboard.js");
        let ids: Vec<_> = script
            .split("getElementById('")
            .skip(1)
            .filter_map(|rest| rest.split('\'').next())
            .collect();
        assert!(!ids.is_empty());
        for id in ids {
            assert!(html.contains(&format!("id=\"{id}\"")), "page lacks #{id}");
        }
    }
}
