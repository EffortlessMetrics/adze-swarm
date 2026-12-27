/// Performance baseline management and comparison
///
/// This module implements baseline capture and comparison for Criterion benchmarks,
/// replacing placeholder logic with real JSON parsing.
///
/// ## Usage
///
/// Save baseline:
/// ```bash
/// cargo xtask bench --save-baseline --baseline-name before
/// ```
///
/// Compare against baseline:
/// ```bash
/// cargo xtask bench
/// cargo xtask compare-baseline before --threshold 5
/// ```
///
/// ## Implementation
///
/// - Reads only the results of the latest `cargo xtask bench`, and only if all
///   its benchmarks finished. Criterion writes results as it goes and never
///   removes those of benchmarks that a later run leaves out.
/// - Finds results and baselines from the workspace root, not the current
///   directory
/// - When a run finishes, checks that every benchmark it measured has a complete
///   result and writes them all to one file, which saving and comparing read
/// - Parses each `base/estimates.json` file, named by the `full_id` that
///   Criterion records in `base/benchmark.json` beside it
/// - Extracts mean and std dev in nanoseconds
/// - Saves to `baselines/<version>.json`
/// - Compares current results against saved baseline
/// - Detects regressions above configurable threshold
/// - Fails when a saved benchmark has no current result to compare
///
/// Related: docs/specs/BASELINE_MANAGEMENT_SPEC.md
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Results of the latest `cargo xtask bench` whose benchmarks all finished,
/// under the workspace root. Only that command writes here.
const RESULTS_DIR: &str = "target/xtask-criterion";

/// All results of that run in one file, written once they are known to be
/// complete. Criterion's own files can lose a benchmark without a trace.
const RESULTS_FILE: &str = "results.json";

fn results_dir(root: &Path) -> PathBuf {
    root.join(RESULTS_DIR)
}

fn read_results(root: &Path) -> Result<HashMap<String, BenchmarkResult>> {
    let path = results_dir(root).join(RESULTS_FILE);
    let json = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "No complete benchmark results in {}\nRun benchmarks first: cargo xtask bench",
            path.display()
        )
    })?;
    serde_json::from_str(&json).with_context(|| format!("Failed to parse {}", path.display()))
}

fn baseline_path(root: &Path, version: &str) -> PathBuf {
    root.join("baselines").join(format!("{version}.json"))
}

/// Give `run` an empty directory for Criterion and keep what it writes there
/// only if it succeeds. The previous results go first, so a failed or
/// interrupted run leaves nothing that could be saved or compared.
pub fn record_results(root: &Path, run: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let results = results_dir(root);
    match std::fs::remove_dir_all(&results) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error)
                .with_context(|| format!("Failed to remove old results in {}", results.display()));
        }
        _ => {}
    }

    // Beside the final directory, so that the rename stays on one filesystem.
    let target = root.join("target");
    std::fs::create_dir_all(&target)
        .with_context(|| format!("Failed to create {}", target.display()))?;
    let running = tempfile::Builder::new()
        .prefix("xtask-criterion-running-")
        .tempdir_in(&target)
        .context("Failed to create a directory for this run")?;
    run(running.path())?;
    let benchmarks =
        discover_benchmarks(running.path()).context("The run left incomplete results")?;
    if benchmarks.is_empty() {
        bail!("The run left no benchmark results");
    }
    let json = serde_json::to_string_pretty(&benchmarks).context("Failed to serialize results")?;
    std::fs::write(running.path().join(RESULTS_FILE), json).context("Failed to write results")?;
    std::fs::rename(running.path(), &results)
        .with_context(|| format!("Failed to move the results to {}", results.display()))
}

/// Performance baseline data
#[derive(Debug, Serialize, Deserialize)]
pub struct Baseline {
    /// Version identifier (e.g., "v0.8.0")
    pub version: String,
    /// Timestamp when baseline was captured
    pub date: String,
    /// Platform information
    pub platform: String,
    /// Benchmark results (name → result)
    pub benchmarks: HashMap<String, BenchmarkResult>,
}

/// Individual benchmark result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkResult {
    /// Mean time in nanoseconds
    pub mean_ns: f64,
    /// Standard deviation in nanoseconds
    pub stddev_ns: f64,
    /// Number of samples
    pub samples: usize,
}

/// Criterion estimates.json structure (subset we care about)
#[derive(Debug, Deserialize)]
struct CriterionEstimates {
    mean: Estimate,
    std_dev: Estimate,
}

#[derive(Debug, Deserialize)]
struct Estimate {
    point_estimate: f64,
    #[allow(dead_code)]
    standard_error: f64,
    #[allow(dead_code)]
    confidence_interval: ConfidenceInterval,
}

#[derive(Debug, Deserialize)]
struct ConfidenceInterval {
    #[allow(dead_code)]
    confidence_level: f64,
    #[allow(dead_code)]
    lower_bound: f64,
    #[allow(dead_code)]
    upper_bound: f64,
}

/// Criterion benchmark.json structure (subset we care about)
#[derive(Debug, Deserialize)]
struct CriterionBenchmark {
    /// The benchmark's identity. Directory names are shortened and sanitized
    /// forms of it.
    full_id: String,
}

/// Comparison result between two benchmarks
#[derive(Debug)]
pub struct Comparison {
    pub name: String,
    pub baseline: BenchmarkResult,
    pub current: BenchmarkResult,
    pub change_percent: f64,
    pub is_regression: bool,
}

/// Save current benchmark results as a new baseline
pub fn save_baseline(root: &Path, version: &str) -> Result<()> {
    println!("Saving performance baseline for version {}...", version);

    let benchmarks = read_results(root)?;
    println!("Discovered {} benchmarks", benchmarks.len());

    // Create baseline
    let baseline = Baseline {
        version: version.to_string(),
        date: jiff::Zoned::now()
            .strftime("%Y-%m-%dT%H:%M:%S%.f%:z")
            .to_string(),
        platform: format!(
            "{} {} (Rust {})",
            std::env::consts::OS,
            std::env::consts::ARCH,
            rustc_version()
        ),
        benchmarks,
    };

    // Save to baselines directory
    std::fs::create_dir_all(root.join("baselines"))
        .context("Failed to create baselines directory")?;

    let baseline_path = baseline_path(root, version);
    let json = serde_json::to_string_pretty(&baseline).context("Failed to serialize baseline")?;
    std::fs::write(&baseline_path, json).context("Failed to write baseline file")?;

    println!("✅ Baseline saved: {}", baseline_path.display());
    println!("📊 Benchmarks captured: {}", baseline.benchmarks.len());
    println!("\nSample results:");
    for (name, result) in baseline.benchmarks.iter().take(3) {
        println!(
            "  {}: {:.2} µs ± {:.2} µs",
            name,
            result.mean_ns / 1000.0,
            result.stddev_ns / 1000.0
        );
    }

    Ok(())
}

/// Discover all benchmarks in Criterion output directory
///
/// Criterion writes a measurement to `new/`, then copies it to `base/`. A file
/// in either one shows that the benchmark was measured, so its `base/` must
/// hold both estimates.json and benchmark.json. Anything less is an error:
/// leaving the benchmark out would make the run look smaller than it was.
fn discover_benchmarks(criterion_dir: &Path) -> Result<HashMap<String, BenchmarkResult>> {
    let mut benchmarks = HashMap::new();
    let mut seen = HashSet::new();

    for entry in WalkDir::new(criterion_dir).follow_links(false) {
        let entry = entry.context("Failed to read the results directory")?;
        let path = entry.path();

        let Some(measurement) = path.parent().filter(|dir| {
            entry.file_type().is_file() && (dir.ends_with("new") || dir.ends_with("base"))
        }) else {
            continue;
        };
        let base = measurement.with_file_name("base");
        if !seen.insert(base.clone()) {
            continue;
        }

        let name = read_benchmark_id(&base.join("benchmark.json"))?;
        let result = parse_criterion_estimates(&base.join("estimates.json"))?;
        if benchmarks.insert(name.clone(), result).is_some() {
            bail!("Two results have the benchmark name {name}");
        }
    }

    Ok(benchmarks)
}

/// Read the benchmark's full name from Criterion's benchmark.json
fn read_benchmark_id(path: &Path) -> Result<String> {
    let json = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read the benchmark name from {}", path.display()))?;
    let benchmark: CriterionBenchmark = serde_json::from_str(&json)
        .with_context(|| format!("Failed to read the benchmark name from {}", path.display()))?;
    if benchmark.full_id.is_empty() {
        bail!("Empty benchmark name in {}", path.display());
    }
    Ok(benchmark.full_id)
}

/// Parse Criterion estimates.json file
fn parse_criterion_estimates(path: &Path) -> Result<BenchmarkResult> {
    let json = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;

    let estimates: CriterionEstimates = serde_json::from_str(&json)
        .with_context(|| format!("Failed to parse JSON from {}", path.display()))?;

    Ok(BenchmarkResult {
        mean_ns: estimates.mean.point_estimate,
        stddev_ns: estimates.std_dev.point_estimate,
        // Criterion's default. Its output does not record the actual count here.
        samples: 100,
    })
}

/// Compare current benchmark results against a baseline
pub fn compare_baseline(root: &Path, baseline_version: &str, threshold_percent: f64) -> Result<()> {
    println!(
        "Comparing against baseline {} (threshold: {}%)...",
        baseline_version, threshold_percent
    );

    let baseline_path = baseline_path(root, baseline_version);

    // Load baseline
    if !baseline_path.exists() {
        bail!(
            "Baseline not found: {}\nRun 'cargo xtask bench --save-baseline --baseline-name {}' first",
            baseline_path.display(),
            baseline_version
        );
    }

    let baseline_json =
        std::fs::read_to_string(&baseline_path).context("Failed to read baseline file")?;
    let baseline: Baseline =
        serde_json::from_str(&baseline_json).context("Failed to parse baseline JSON")?;

    println!("Baseline: {} ({})", baseline.version, baseline.date);
    println!("Platform: {}", baseline.platform);

    let current_benchmarks = read_results(root)?;
    println!("Found {} current benchmarks", current_benchmarks.len());

    // Compare results
    let comparisons = compare_results(&baseline.benchmarks, &current_benchmarks);

    // Print comparison report
    print_comparison_report(&comparisons, threshold_percent);

    // A renamed or skipped benchmark has nothing to compare. Passing would
    // report a slowdown there as success.
    let mut missing: Vec<_> = baseline
        .benchmarks
        .keys()
        .filter(|name| !current_benchmarks.contains_key(*name))
        .map(String::as_str)
        .collect();
    missing.sort_unstable();
    if !missing.is_empty() {
        eprintln!("\n❌ Baseline benchmarks without a current result:\n");
        for name in &missing {
            eprintln!("  - {name}");
        }
    }

    // Check for regressions
    let regressions: Vec<_> = comparisons
        .iter()
        .filter(|c| c.is_regression && c.change_percent.abs() > threshold_percent)
        .collect();

    if !regressions.is_empty() {
        eprintln!("\n❌ Performance regressions detected:\n");
        for reg in &regressions {
            eprintln!(
                "  - {}: {:.2}µs → {:.2}µs ({:+.1}%, threshold {}%)",
                reg.name,
                reg.baseline.mean_ns / 1000.0,
                reg.current.mean_ns / 1000.0,
                reg.change_percent,
                threshold_percent
            );
        }
        bail!(
            "{} benchmark(s) regressed beyond threshold",
            regressions.len()
        );
    }

    if comparisons.is_empty() || !missing.is_empty() {
        bail!(
            "Compared {} of {} baseline benchmarks. Run the missing benchmarks, or save a new \
             baseline if they were renamed or removed",
            comparisons.len(),
            baseline.benchmarks.len()
        );
    }

    println!("\n✅ All benchmarks within performance threshold!");
    Ok(())
}

/// Compare baseline and current results
fn compare_results(
    baseline: &HashMap<String, BenchmarkResult>,
    current: &HashMap<String, BenchmarkResult>,
) -> Vec<Comparison> {
    let mut comparisons = Vec::new();

    for (name, baseline_result) in baseline {
        if let Some(current_result) = current.get(name) {
            let change_percent = ((current_result.mean_ns - baseline_result.mean_ns)
                / baseline_result.mean_ns)
                * 100.0;

            comparisons.push(Comparison {
                name: name.clone(),
                baseline: baseline_result.clone(),
                current: current_result.clone(),
                change_percent,
                is_regression: current_result.mean_ns > baseline_result.mean_ns,
            });
        }
    }

    // Sort by change magnitude (absolute value)
    comparisons.sort_by(|a, b| {
        b.change_percent
            .abs()
            .partial_cmp(&a.change_percent.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    comparisons
}

/// Print comparison report
fn print_comparison_report(comparisons: &[Comparison], threshold: f64) {
    println!("\n📊 Performance Comparison Report\n");
    println!(
        "{:<50} {:>12} {:>12} {:>10}",
        "Benchmark", "Baseline", "Current", "Change"
    );
    println!("{}", "=".repeat(90));

    for comp in comparisons {
        let symbol = if comp.is_regression {
            if comp.change_percent.abs() > threshold {
                "❌"
            } else {
                "⚠️ "
            }
        } else {
            "✅"
        };

        println!(
            "{} {:<48} {:>10.2}µs {:>10.2}µs {:>9.1}%",
            symbol,
            truncate(&comp.name, 48),
            comp.baseline.mean_ns / 1000.0,
            comp.current.mean_ns / 1000.0,
            comp.change_percent
        );
    }

    // Summary
    let improvements = comparisons.iter().filter(|c| !c.is_regression).count();
    let regressions = comparisons.iter().filter(|c| c.is_regression).count();
    let significant_regressions = comparisons
        .iter()
        .filter(|c| c.is_regression && c.change_percent.abs() > threshold)
        .count();

    println!("\n{}", "=".repeat(90));
    println!("Summary:");
    println!("  ✅ Improvements: {}", improvements);
    println!("  ⚠️  Regressions: {}", regressions);
    println!(
        "  ❌ Significant regressions (>{}%): {}",
        threshold, significant_regressions
    );
}

/// Truncate string to max length
fn truncate(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}...", &s[..max_len - 3])
    }
}

/// Get rustc version string
fn rustc_version() -> String {
    std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|s| s.split_whitespace().nth(1).map(String::from))
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_criterion_estimates() {
        use std::io::Write;

        let json = r#"{
            "mean": {
                "point_estimate": 6268.862773980828,
                "standard_error": 44.195293747354924,
                "confidence_interval": {
                    "confidence_level": 0.95,
                    "lower_bound": 6195.969135585125,
                    "upper_bound": 6366.260892037904
                }
            },
            "std_dev": {
                "point_estimate": 442.79896892051346,
                "standard_error": 142.07254888249162,
                "confidence_interval": {
                    "confidence_level": 0.95,
                    "lower_bound": 152.28083463396484,
                    "upper_bound": 680.3554002947283
                }
            }
        }"#;

        let temp_dir = std::env::temp_dir();
        let temp_file = temp_dir.join("test_estimates.json");
        let mut file = std::fs::File::create(&temp_file).unwrap();
        file.write_all(json.as_bytes()).unwrap();

        let result = parse_criterion_estimates(&temp_file).unwrap();
        assert!((result.mean_ns - 6268.862773980828).abs() < 0.001);
        assert!((result.stddev_ns - 442.79896892051346).abs() < 0.001);
        assert_eq!(result.samples, 100);

        std::fs::remove_file(&temp_file).ok();
    }

    /// Save one completed run, then compare another against it.
    fn compare(saved: &[(&str, f64)], current: &[(&str, f64)]) -> Result<()> {
        let root = tempfile::tempdir().unwrap();
        record_results(root.path(), |dir| write_results(dir, saved)).unwrap();
        save_baseline(root.path(), "saved").unwrap();
        record_results(root.path(), |dir| write_results(dir, current)).unwrap();
        compare_baseline(root.path(), "saved", 5.0)
    }

    fn write_results(criterion_dir: &Path, results: &[(&str, f64)]) -> Result<()> {
        for &(name, mean) in results {
            write_result(criterion_dir, name, name, mean);
        }
        Ok(())
    }

    /// Write what Criterion writes for one benchmark.
    fn write_result(criterion_dir: &Path, directory_name: &str, full_id: &str, mean: f64) {
        let base = criterion_dir.join(directory_name).join("base");
        std::fs::create_dir_all(&base).unwrap();
        let estimate = serde_json::json!({
            "point_estimate": mean,
            "standard_error": 0.0,
            "confidence_interval": {
                "confidence_level": 0.95, "lower_bound": mean, "upper_bound": mean
            }
        });
        let estimates = serde_json::json!({ "mean": estimate, "std_dev": estimate });
        std::fs::write(base.join("estimates.json"), estimates.to_string()).unwrap();
        let (group_id, function_id) = match full_id.split_once('/') {
            Some((group, function)) => (group, Some(function)),
            None => (full_id, None),
        };
        let benchmark = serde_json::json!({
            "group_id": group_id,
            "function_id": function_id,
            "value_str": null,
            "throughput": null,
            "full_id": full_id,
            "directory_name": directory_name,
            "title": full_id
        });
        std::fs::write(base.join("benchmark.json"), benchmark.to_string()).unwrap();
    }

    #[test]
    fn test_compare_baseline_without_matching_names_fails() {
        let error = compare(&[("old/small", 100.0)], &[("new/small", 900.0)]).unwrap_err();
        assert!(error.to_string().contains("Compared 0 of 1"), "{error}");
    }

    #[test]
    fn test_compare_baseline_with_one_missing_name_fails() {
        let saved = [("parse/small", 100.0), ("parse/large", 100.0)];
        let error = compare(&saved, &[("parse/small", 100.0)]).unwrap_err();
        assert!(error.to_string().contains("Compared 1 of 2"), "{error}");
    }

    #[test]
    fn test_compare_baseline_checks_threshold_and_allows_new_benchmarks() {
        let saved = [("parse/small", 100.0)];
        compare(&saved, &[("parse/small", 104.0), ("parse/new", 1.0)]).unwrap();
        let error = compare(&saved, &[("parse/small", 106.0)]).unwrap_err();
        assert!(error.to_string().contains("1 benchmark(s) regressed"));
    }

    #[test]
    fn test_compare_baseline_keeps_base_in_benchmark_names() {
        let saved = [("parse/small", 100.0)];
        let error = compare(&saved, &[("parse/base/small", 100.0)]).unwrap_err();
        assert!(error.to_string().contains("Compared 0 of 1"), "{error}");
        let both = [("parse/small", 100.0), ("parse/base/small", 900.0)];
        compare(&both, &both).unwrap();
    }

    #[test]
    fn test_empty_baseline_fails() {
        let root = tempfile::tempdir().unwrap();
        record_results(root.path(), |dir| write_results(dir, &[("new", 900.0)])).unwrap();
        std::fs::create_dir(root.path().join("baselines")).unwrap();
        let empty = r#"{"version":"empty","date":"","platform":"","benchmarks":{}}"#;
        std::fs::write(baseline_path(root.path(), "empty"), empty).unwrap();
        let error = compare_baseline(root.path(), "empty", 5.0).unwrap_err();
        assert!(error.to_string().contains("Compared 0 of 0"), "{error}");
    }

    #[test]
    fn test_benchmarks_are_named_by_criterion_id_not_directory() {
        let dir = tempfile::tempdir().unwrap();
        write_result(dir.path(), "parse/a_b", "parse/a?b", 100.0);
        let current = discover_benchmarks(dir.path()).unwrap();
        assert_eq!(current.keys().collect::<Vec<_>>(), ["parse/a?b"]);

        // Another benchmark in the same directory is not the saved one.
        let root = tempfile::tempdir().unwrap();
        for id in ["parse/a?b", "parse/a*b"] {
            record_results(root.path(), |dir| {
                write_result(dir, "parse/a_b", id, 100.0);
                Ok(())
            })
            .unwrap();
            if id == "parse/a?b" {
                save_baseline(root.path(), "saved").unwrap();
            }
        }
        let error = compare_baseline(root.path(), "saved", 5.0).unwrap_err();
        assert!(error.to_string().contains("Compared 0 of 1"), "{error}");
    }

    #[test]
    fn test_missing_empty_or_duplicate_ids_fail() {
        let dir = tempfile::tempdir().unwrap();
        write_result(dir.path(), "one", "same", 100.0);
        write_result(dir.path(), "two", "same", 900.0);
        let error = discover_benchmarks(dir.path()).unwrap_err();
        assert!(error.to_string().contains("Two results"), "{error}");

        let metadata = dir.path().join("two/base/benchmark.json");
        for broken in [r#"{"full_id":""}"#, r#"{"group_id":"two"}"#, "{"] {
            std::fs::write(&metadata, broken).unwrap();
            let error = discover_benchmarks(dir.path()).unwrap_err();
            assert!(error.to_string().contains("benchmark name"), "{error}");
        }
        std::fs::remove_file(&metadata).unwrap();
        let error = discover_benchmarks(dir.path()).unwrap_err();
        assert!(error.to_string().contains("benchmark name"), "{error}");
    }

    #[test]
    fn test_measured_benchmark_without_a_complete_base_is_refused() {
        // Files that `large` has after the run. Criterion writes all of these
        // to `new`, then copies them to `base`.
        let cases: [&[&str]; 5] = [
            &["base/benchmark.json"],
            &["base/estimates.json"],
            &["base/sample.json"],
            &["new/estimates.json", "new/benchmark.json"],
            &[
                "new/estimates.json",
                "new/benchmark.json",
                "base/sample.json",
            ],
        ];
        for kept in cases {
            let root = tempfile::tempdir().unwrap();
            let error = record_results(root.path(), |dir| {
                write_results(dir, &[("small", 100.0), ("large", 1000.0)])?;
                let large = dir.join("large");
                std::fs::rename(large.join("base"), large.join("full")).unwrap();
                for file in kept {
                    let (to, name) = file.split_once('/').unwrap();
                    std::fs::create_dir_all(large.join(to)).unwrap();
                    let from = large.join("full").join(name);
                    if from.exists() {
                        std::fs::copy(from, large.join(file)).unwrap();
                    } else {
                        std::fs::write(large.join(file), "{}").unwrap();
                    }
                }
                Ok(())
            })
            .unwrap_err();
            assert!(
                error.to_string().contains("incomplete results"),
                "{kept:?}: {error}"
            );
            assert!(save_baseline(root.path(), "partial").is_err(), "{kept:?}");
        }
    }

    #[test]
    fn test_benchmarks_can_be_named_new_or_base() {
        let names = [
            ("parse/new", 1.0),
            ("parse/base", 2.0),
            ("new/base/new", 3.0),
        ];
        compare(&names, &names).unwrap();
        let error = compare(&names, &names[..2]).unwrap_err();
        assert!(error.to_string().contains("Compared 2 of 3"), "{error}");
    }

    #[test]
    fn test_later_damage_to_criterion_files_cannot_hide_a_benchmark() {
        let root = tempfile::tempdir().unwrap();
        let both = [("small", 100.0), ("large", 1000.0)];
        record_results(root.path(), |dir| write_results(dir, &both)).unwrap();
        std::fs::remove_dir_all(results_dir(root.path()).join("large")).unwrap();
        save_baseline(root.path(), "saved").unwrap();
        record_results(root.path(), |dir| write_results(dir, &both[..1])).unwrap();
        let error = compare_baseline(root.path(), "saved", 5.0).unwrap_err();
        assert!(error.to_string().contains("Compared 1 of 2"), "{error}");

        std::fs::remove_file(results_dir(root.path()).join(RESULTS_FILE)).unwrap();
        assert!(save_baseline(root.path(), "partial").is_err());
        assert!(compare_baseline(root.path(), "saved", 5.0).is_err());
    }

    #[test]
    fn test_run_without_results_fails() {
        let root = tempfile::tempdir().unwrap();
        let error = record_results(root.path(), |_| Ok(())).unwrap_err();
        assert!(error.to_string().contains("no benchmark results"));
        assert!(!results_dir(root.path()).exists());
    }

    #[test]
    fn test_failed_run_leaves_nothing_to_save_or_compare() {
        let root = tempfile::tempdir().unwrap();
        let both = [("parse/small", 100.0), ("parse/large", 100.0)];
        record_results(root.path(), |dir| write_results(dir, &both)).unwrap();
        save_baseline(root.path(), "saved").unwrap();

        let failed = record_results(root.path(), |dir| {
            write_results(dir, &both[..1])?;
            // An interrupted run stops here, with one result written.
            assert!(save_baseline(root.path(), "partial").is_err());
            bail!("launcher failed after its first result")
        });
        assert!(failed.is_err());
        for error in [
            save_baseline(root.path(), "partial").unwrap_err(),
            compare_baseline(root.path(), "saved", 5.0).unwrap_err(),
        ] {
            assert!(
                error.to_string().contains("Run benchmarks first"),
                "{error}"
            );
        }
        assert!(!baseline_path(root.path(), "partial").exists());
        let left = std::fs::read_dir(root.path().join("target")).unwrap();
        assert_eq!(left.count(), 0, "the failed run's directory is removed");
    }

    #[test]
    fn test_complete_results_survive_a_failed_baseline_write() {
        let root = tempfile::tempdir().unwrap();
        record_results(root.path(), |dir| write_results(dir, &[("parse", 100.0)])).unwrap();
        assert!(save_baseline(root.path(), "no-such-directory/saved").is_err());
        save_baseline(root.path(), "saved").unwrap();
        compare_baseline(root.path(), "saved", 5.0).unwrap();
    }

    #[test]
    fn test_run_drops_benchmarks_that_it_omits() {
        let root = tempfile::tempdir().unwrap();
        let both = [("parse/small", 100.0), ("parse/large", 100.0)];
        for results in [&both[..], &both[..1]] {
            record_results(root.path(), |dir| write_results(dir, results)).unwrap();
        }
        let current = read_results(root.path()).unwrap();
        assert_eq!(current.keys().collect::<Vec<_>>(), ["parse/small"]);
    }
}
