use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

mod files;
#[path = "../../benchmarks/src/product_cases.rs"]
mod product_cases;
mod profile;
mod verify;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    ProductSmoke,
    ProductPaths,
}

struct ReceiptCommand {
    surface: &'static str,
    command: &'static str,
    evidence: &'static str,
}

const PRODUCT_SMOKE_COMMANDS: &[ReceiptCommand] = &[
    ReceiptCommand {
        surface: "fixture family inventory",
        command: "cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark_fixture_families_are_documented -- --exact --nocapture",
        evidence: "benchmark fixture families are registered and documented",
    },
    ReceiptCommand {
        surface: "benchmark inventory",
        command: "cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark_inventory_is_exhaustive -- --exact --nocapture",
        evidence: "every registered benchmark has classification metadata and README inventory",
    },
    ReceiptCommand {
        surface: "parse benchmark compile health",
        command: "cargo bench -p adze-benchmarks --bench parse_bench --no-run",
        evidence: "parse-only benchmark fixture compiles without running Criterion measurement",
    },
    ReceiptCommand {
        surface: "document projection benchmark compile health",
        command: "cargo bench -p adze-benchmarks --bench document_projection --no-run",
        evidence: "parse_document, typed AST projection, and JSON projection bench compiles",
    },
];

/// One #869 product path in the machine-readable manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManifestCase {
    pub surface: &'static str,
    pub fixture: &'static str,
    pub command: &'static str,
    pub oracle: &'static str,
    pub claim_boundary: &'static str,
    /// `measured` when `--run` times it, otherwise the deferred reason.
    pub status: &'static str,
}

pub const MANIFEST: &[ManifestCase] = &[
    ManifestCase {
        surface: "parse",
        fixture: "arithmetic/{small,medium,large}.expr",
        command: "cargo run -q --locked --release -p adze-benchmarks --bin perf_runner",
        oracle: "parse ok + parse_document ok + zero diagnostics (runner, before timing)",
        claim_boundary: "advisory median only; no throughput guarantee",
        status: "measured",
    },
    ManifestCase {
        surface: "parse_document",
        fixture: "arithmetic/{small,medium,large}.expr",
        command: "cargo run -q --locked --release -p adze-benchmarks --bin perf_runner",
        oracle: "same as parse, plus JSON schema+tree present",
        claim_boundary: "advisory median only",
        status: "measured",
    },
    ManifestCase {
        surface: "typed_ast_projection",
        fixture: "arithmetic/{small,medium,large}.expr (prebuilt document)",
        command: "cargo run -q --locked --release -p adze-benchmarks --bin perf_runner",
        oracle: "document.ast::<Expression>() ok before timing",
        claim_boundary: "advisory median only",
        status: "measured",
    },
    ManifestCase {
        surface: "json_projection",
        fixture: "arithmetic/{small,medium,large}.expr (prebuilt document)",
        command: "cargo run -q --locked --release -p adze-benchmarks --bin perf_runner",
        oracle: "to_json_value() carries schema+tree before timing",
        claim_boundary: "advisory median only; schema correctness proven elsewhere",
        status: "measured",
    },
    ManifestCase {
        surface: "cli_starter",
        fixture: "adze --version process spawn (release binary)",
        command: "xtask perf-receipt --run (spawns the CLI emitted by Cargo)",
        oracle: "exit 0 and exact manifest version on every spawn",
        claim_boundary: "process-start wall time only; cold=first spawn after build, warm=later spawns; no install/cold-cache claim",
        status: "measured",
    },
    ManifestCase {
        surface: "typed_cst_projection",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "tree_sitter_projection",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim; no Tree-sitter parity claim",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "query_compile_and_matching",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "diagnostics_rendering",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "glr_selected_parse_and_ambiguity",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "outside the deterministic smoke profile",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "parse_table_generation_compression",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "tslanguage_abi_encode_decode",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: use --profile product-paths for this operation",
    },
    ManifestCase {
        surface: "incremental_edit",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim: no real edit-aware API measured",
        // Saved receipts hold this text and must match it to be compared, so it
        // still names a benchmark that has been removed.
        status: "deferred: incremental_bench is full-reparse comparison, not a product claim",
    },
];

/// Advisory noise threshold for `--compare`: deltas within this are noise.
pub const NOISE_THRESHOLD_PCT: f64 = 10.0;

pub struct RunOptions {
    pub run: bool,
    pub output: Option<PathBuf>,
    pub runner_class: String,
    pub iterations: u32,
    pub warmup: u32,
    pub compare: Option<PathBuf>,
}

pub fn run(profile: Profile, opts: &RunOptions) -> Result<()> {
    if opts.run && opts.iterations == 0 {
        bail!("--iterations must be > 0 (a zero-iteration run is not a measurement)");
    }
    print_plan(profile);
    if opts.run {
        run_measurement(profile, opts)?;
    } else if let Some(baseline) = &opts.compare {
        // Compare still needs a fresh run to compare against.
        bail!(
            "--compare requires --run (fresh measurement vs {})",
            baseline.display()
        );
    }
    Ok(())
}

fn print_plan(profile: Profile) {
    let name = profile.name();
    println!("perf-receipt profile: {name}");
    println!("status: advisory");
    println!("blocking: false");
    println!("runner policy: local/manual/scheduled evidence only");
    println!();
    println!("surfaces:");
    println!("- parse only: parse_bench compile receipt");
    println!("- parse_document: document_projection compile receipt");
    println!("- typed AST projection: document_projection compile receipt");
    println!("- JSON projection: document_projection compile receipt");
    println!("- benchmark inventory: fixture and classification receipts");
    println!();
    println!("proof commands:");
    for receipt in PRODUCT_SMOKE_COMMANDS {
        println!("- {}:", receipt.surface);
        println!("  command: {}", receipt.command);
        println!("  evidence: {}", receipt.evidence);
    }
    println!();
    println!("measurement plan (#869 product paths):");
    for case in profile.common() {
        if case.status == "measured" {
            println!("- {}: planned with --run ({})", case.surface, case.fixture);
        } else {
            println!("- {}: {}", case.surface, case.status);
        }
    }
    println!();
    for case in profile.extra() {
        println!("- {}: planned with --run ({})", case.surface, case.fixture);
        println!("  scope: {}", case.boundary);
    }
    println!("run measured receipt:");
    println!(
        "  command: cargo run -q -p xtask -- perf-receipt --profile {name} --run --output <receipt.json> --runner-class <class>"
    );
    println!(
        "  compare: append --compare <baseline.json> (advisory, {NOISE_THRESHOLD_PCT}% noise threshold, never blocking)"
    );
    println!();
    println!("non-claims:");
    println!("- no stable throughput claim");
    println!("- no stable memory-use claim");
    println!("- no Tree-sitter performance parity claim");
    println!("- no incremental parsing performance claim");
    println!("- no release-blocking regression threshold");
}

fn run_command(
    program: impl AsRef<std::ffi::OsStr>,
    args: &[&str],
) -> Result<std::process::Output> {
    let program = program.as_ref();
    Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("failed to spawn {program:?} {args:?}"))
}

fn command_stdout(program: &str, args: &[&str]) -> Result<String> {
    let output = run_command(program, args)?;
    if !output.status.success() {
        bail!(
            "{program} {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(String::from_utf8(output.stdout)?
        .trim_end_matches(['\n', '\r'])
        .to_owned())
}

/// Fixture facts the oracle asserts, captured from its stderr so a receipt
/// carries the checked tree/value claims and not just a pass bit.
fn oracle_fact_lines(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter(|line| line.starts_with("arithmetic/"))
        .map(str::to_owned)
        .collect()
}

/// Tracked-path modifications from `git status --porcelain
/// --untracked-files=no`. Command failures are rejected before parsing.
fn tracked_dirty_status(porcelain: &str) -> Vec<String> {
    porcelain
        .lines()
        .filter(|line| !line.is_empty() && *line != "unknown")
        .map(str::to_owned)
        .collect()
}

/// Lowercase hex SHA-256, used to pin `Cargo.lock` in the receipt.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn run_measurement(profile: Profile, opts: &RunOptions) -> Result<()> {
    // 1. Correctness oracle before timing (SPEC-0014 B1): faster wrong
    //    output must not produce a receipt.
    if opts.runner_class.trim().is_empty() {
        bail!("--runner-class must identify the measurement host");
    }
    let source = verify::source()?;
    let fixtures = verify::fixtures()?;
    let baseline = files::Baseline::load(profile, opts, &fixtures)?;
    let oracle = run_command("cargo", &profile.oracle_args())?;
    if !oracle.status.success() {
        bail!(
            "correctness oracle failed (exit {:?}); refusing to time\n{}",
            oracle.status.code(),
            String::from_utf8_lossy(&oracle.stderr)
        );
    }
    let oracle_facts = verify::oracle(
        &oracle.stdout,
        std::str::from_utf8(&oracle.stderr)?,
        &fixtures,
    )?;
    println!("oracle: {} ok", verify::ORACLE);

    // 2. Product-path timing via the correctness-first runner (release).
    let runner = run_command(
        "cargo",
        &profile.runner_args(&opts.warmup.to_string(), &opts.iterations.to_string()),
    )?;
    if !runner.status.success() {
        bail!(
            "perf_runner failed (exit {:?})\n{}",
            runner.status.code(),
            String::from_utf8_lossy(&runner.stderr)
        );
    }
    let runner_json: serde_json::Value = serde_json::from_slice(&runner.stdout)
        .context("perf_runner did not emit one JSON object on stdout")?;
    let mut cases = verify::cases(profile, &runner_json, &fixtures, opts)?.to_vec();

    // 3. Keep the first spawn separate from the next three. Cargo freshness
    //    distinguishes a reused artifact without assuming a cold OS cache.
    let build = run_command(
        "cargo",
        &[
            "build",
            "-q",
            "--message-format=json-render-diagnostics",
            "--locked",
            "--release",
            "-p",
            "adze-cli",
            "--bin",
            "adze",
        ],
    )?;
    if !build.status.success() {
        bail!(
            "adze-cli release build failed\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
    }
    let (exe, cargo_fresh, version_line) = verify::cli_image(&build.stdout)?;
    let image = files::Image::open(&exe)?;
    let spawn_once = || -> Result<u64> {
        image.check()?;
        let start = Instant::now();
        let out = run_command(&exe, &["--version"])?;
        let ns = start.elapsed().as_nanos() as u64;
        image.check()?;
        if !out.status.success() || std::str::from_utf8(&out.stdout)?.trim() != version_line {
            bail!("CLI starter must report {version_line}");
        }
        Ok(ns)
    };
    let cold_ns = spawn_once()?;
    let mut warm = Vec::new();
    for _ in 0..3 {
        warm.push(spawn_once()?);
    }
    let mut sorted = warm.clone();
    sorted.sort_unstable();
    let warm_median_ns = sorted[sorted.len() / 2];
    // Do not warm the file cache by hashing the image before its first spawn.
    cases.push(serde_json::json!({
        "surface": "cli_starter",
        "fixture": verify::CLI_FIXTURE,
        "fixture_bytes": null, "fixture_sha256": null,
        "oracle": verify::CLI_ORACLE,
        "cli_sha256": image.digest()?,
        "cargo_fresh": cargo_fresh,
        "cli_version_output": version_line,
        "timing": {"cold_first_spawn_ns": cold_ns, "warm_median_ns": warm_median_ns, "warm_samples": 3}
    }));

    // 4. Preserve the schema-1 commit field and refuse source drift.
    if source != verify::source()? {
        bail!("source identity changed during performance measurement");
    }
    if source["tracked_dirty"] == true {
        println!(
            "warning: tracked modifications present; receipt records them as source.tracked_dirty"
        );
    }
    let cpu = std::env::var("PROCESSOR_IDENTIFIER")
        .or_else(|_| {
            std::fs::read_to_string("/proc/cpuinfo").map(|c| {
                c.lines()
                    .find(|l| l.starts_with("model name"))
                    .map(|l| l.split(':').nth(1).unwrap_or("").trim().to_owned())
                    .unwrap_or_else(|| "unknown".to_owned())
            })
        })
        .unwrap_or_else(|_| "unknown".to_owned());
    let mut receipt = serde_json::json!({
        "schema": profile.schema(),
        "kind": "adze-perf-receipt",
        "issue": 869,
        "status": "advisory",
        "blocking": false,
        "grammar":profile.grammar(),
        "commit": source["commit"],
        "source": source,
        "runner_class": opts.runner_class,
        "environment": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "cpu": cpu,
            "rustc": command_stdout("rustc", &["--version"])?,
            "cargo": command_stdout("cargo", &["--version"])?,
            "profile": "release",
            "features": profile.features(),
        },
        "settings": {"warmup": opts.warmup, "iterations": opts.iterations},
        "oracle_command": profile.oracle_command(),
        "oracle_result": "pass (before timing)",
        "oracle_facts": oracle_facts,
        "cases": cases,
        "manifest": profile.manifest(opts.warmup,opts.iterations),
        "comparison_policy": {
            "noise_threshold_pct": NOISE_THRESHOLD_PCT,
            "blocking": false,
            "note": "compare medians per surface+fixture; |delta| <= threshold is noise; larger deltas are advisory review prompts, never release blockers from a single baseline"
        },
        "limitations": [
            "developer-workstation receipts are local investigation only and are NOT the fixed-runner 0.10.0 baseline; the named fixed-runner baseline is deferred until a CX53/scheduled-release runner run is recorded",
            "no peak/allocation measurement (not reliably available cross-platform here)",
            "CLI starter measures process spawn of --version only; it does not measure grammar build, parse of a starter project, cold cargo cache, or installed-package startup",
            profile.scope(),
            "no throughput/memory guarantee, no Tree-sitter parity, no incremental claim"
        ],
    });

    if profile == Profile::ProductPaths {
        receipt["receipt_profile"] = profile.name().into();
        receipt["runner_command"] = profile.runner_command(opts.warmup, opts.iterations).into();
        receipt["environment"]["host"] = profile::host();
        let cli = &mut receipt["cases"][cases.len() - 1];
        cli["origin"] = "cargo-release-cli".into();
        cli["timing"]["warm_samples_ns"] = warm.into();
    }
    verify::receipt(profile, &receipt, &fixtures)?;
    if let Some(reference) = baseline {
        reference.compare(&receipt, opts.output.as_deref())?;
    }
    let text = serde_json::to_string_pretty(&receipt)?;
    if let Some(out) = &opts.output {
        files::write_receipt(out, &text)?;
        println!("receipt written: {}", out.display());
    } else {
        println!("{text}");
    }

    Ok(())
}

/// Advisory comparison lines: deltas, plus cases dropped from or
/// duplicated in either receipt (a dropped case must not pass silently).
pub fn comparison_lines(baseline: &serde_json::Value, current: &serde_json::Value) -> Vec<String> {
    let get_cases = |v: &serde_json::Value| -> Vec<(String, f64)> {
        v.get("cases")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let surface = c.get("surface")?.as_str()?.to_owned();
                        let fixture = c.get("fixture")?.as_str().unwrap_or("");
                        let key = if surface == "cli_starter" {
                            "warm_median_ns"
                        } else {
                            "median_ns"
                        };
                        let median = c.get("timing")?.get(key)?.as_f64()?;
                        Some((format!("{surface}/{fixture}"), median))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let base = get_cases(baseline);
    let cur = get_cases(current);
    let mut lines = Vec::new();
    let duplicates = |cases: &[(String, f64)], side: &str, lines: &mut Vec<String>| {
        let mut seen: Vec<&str> = Vec::new();
        for (key, _) in cases {
            if seen.contains(&key.as_str()) {
                lines.push(format!(
                    "- {key}: ADVISORY: duplicate case in {side} receipt (first occurrence used)"
                ));
            } else {
                seen.push(key.as_str());
            }
        }
    };
    duplicates(&base, "baseline", &mut lines);
    duplicates(&cur, "current", &mut lines);
    for (key, cur_median) in &cur {
        match base.iter().find(|(k, _)| k == key) {
            Some((_, base_median)) if *base_median == 0.0 || *cur_median == 0.0 => {
                lines.push(format!(
                    "- {key}: baseline {base_median:.0} ns, current {cur_median:.0} ns, median below timer resolution (no comparison)"
                ));
            }
            Some((_, base_median)) => {
                let delta = (cur_median - base_median) / base_median * 100.0;
                let verdict = if delta.abs() <= NOISE_THRESHOLD_PCT {
                    "within noise"
                } else if delta > 0.0 {
                    "ADVISORY: slower beyond noise"
                } else {
                    "faster beyond noise"
                };
                lines.push(format!(
                    "- {key}: baseline {base_median:.0} ns, current {cur_median:.0} ns, {delta:+.1}% ({verdict})"
                ));
            }
            None => lines.push(format!("- {key}: no baseline case (new)")),
        }
    }
    for (key, _) in &base {
        if !cur.iter().any(|(k, _)| k == key) {
            lines.push(format!(
                "- {key}: ADVISORY: baseline case missing from current receipt (dropped surface?)"
            ));
        }
    }
    lines
}

/// Print the advisory comparison only after validating both receipts.
fn compare_receipts(
    baseline_path: &Path,
    baseline: &serde_json::Value,
    current: &serde_json::Value,
) {
    println!(
        "comparison vs {} (advisory, noise threshold {NOISE_THRESHOLD_PCT}%):",
        baseline_path.display()
    );
    if ["runner_class", "environment", "settings"]
        .iter()
        .any(|k| baseline[*k] != current[*k])
    {
        println!(
            "ADVISORY: different host, toolchain or settings. Deltas cannot establish a regression."
        );
    }
    for line in comparison_lines(baseline, current) {
        println!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_smoke_profile_names_expected_commands() {
        let commands = PRODUCT_SMOKE_COMMANDS
            .iter()
            .map(|receipt| receipt.command)
            .collect::<Vec<_>>();

        assert!(
            commands
                .iter()
                .any(|command| command.contains("parse_bench --no-run")),
            "product-smoke receipt must include parse benchmark compile health"
        );
        assert!(
            commands
                .iter()
                .any(|command| command.contains("document_projection --no-run")),
            "product-smoke receipt must include document projection compile health"
        );
        assert!(
            commands.iter().any(|command| command.contains(
                "verify_benchmark_fixture_families_are_documented"
            )),
            "product-smoke receipt must include fixture family inventory proof"
        );
    }

    #[test]
    fn manifest_covers_every_869_product_path_measured_or_deferred() {
        // #869 named paths (SPEC-0014 B2 surfaces + CLI starter).
        for surface in [
            "parse",
            "parse_document",
            "typed_ast_projection",
            "typed_cst_projection",
            "tree_sitter_projection",
            "query_compile_and_matching",
            "json_projection",
            "diagnostics_rendering",
            "glr_selected_parse_and_ambiguity",
            "parse_table_generation_compression",
            "tslanguage_abi_encode_decode",
            "incremental_edit",
            "cli_starter",
        ] {
            let case = MANIFEST
                .iter()
                .find(|c| c.surface == surface)
                .unwrap_or_else(|| panic!("manifest must cover {surface}"));
            assert!(
                case.status == "measured" || case.status.starts_with("deferred:"),
                "{surface} must be measured or carry a deferred reason, got {}",
                case.status
            );
            if case.status == "measured" {
                assert_ne!(case.command, "-", "measured {surface} needs a command");
                assert_ne!(case.oracle, "-", "measured {surface} needs an oracle");
            }
        }
    }

    #[test]
    fn comparison_reports_dropped_and_duplicate_cases() {
        let baseline = serde_json::json!({"cases": [
            {"surface": "parse", "fixture": "a", "timing": {"median_ns": 1000}},
            {"surface": "parse", "fixture": "gone", "timing": {"median_ns": 1000}},
            {"surface": "parse", "fixture": "a", "timing": {"median_ns": 1000}}
        ]});
        let current = serde_json::json!({"cases": [
            {"surface": "parse", "fixture": "a", "timing": {"median_ns": 1000}}
        ]});
        let lines = comparison_lines(&baseline, &current).join("\n");
        assert!(lines.contains("missing from current"), "{lines}");
        assert!(lines.contains("duplicate case in baseline"), "{lines}");
    }

    #[test]
    fn oracle_fact_lines_keep_only_fixture_facts() {
        let stderr = "warning: unused\narithmetic/small.expr: 244 bytes, sha256=abc, 25 ordered products, value=-22749\n\nrunning 1 test\n";
        assert_eq!(
            oracle_fact_lines(stderr),
            vec![
                "arithmetic/small.expr: 244 bytes, sha256=abc, 25 ordered products, value=-22749"
                    .to_owned()
            ]
        );
        assert!(oracle_fact_lines("test result: ok. 1 passed").is_empty());
    }

    #[test]
    fn tracked_dirty_status_keeps_tracked_modifications_only() {
        assert!(tracked_dirty_status("unknown").is_empty());
        assert!(tracked_dirty_status("").is_empty());
        assert_eq!(
            tracked_dirty_status(" M runtime/src/lib.rs\nM  xtask/src/main.rs\n"),
            vec![
                " M runtime/src/lib.rs".to_owned(),
                "M  xtask/src/main.rs".to_owned()
            ]
        );
    }

    #[test]
    fn sha256_hex_matches_known_empty_digest() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn run_rejects_zero_iterations() {
        let opts = RunOptions {
            run: true,
            output: None,
            runner_class: "test".into(),
            iterations: 0,
            warmup: 0,
            compare: None,
        };
        assert!(run(Profile::ProductSmoke, &opts).is_err());
    }

    #[test]
    fn a_zero_median_on_either_side_has_no_percentage_comparison() {
        let sample = |n: u64| {
            serde_json::json!({"cases":[
                {"surface":"tree","fixture":"small","timing":{"median_ns":n}}
            ]})
        };
        for (base, current) in [(0, 10), (10, 0), (0, 0)] {
            let lines = comparison_lines(&sample(base), &sample(current));
            assert!(
                lines.iter().any(|s| s.contains("below timer resolution")),
                "{lines:?}"
            );
            assert!(!lines.iter().any(|s| s.contains('%') || s.contains("new")));
        }
    }

    #[test]
    fn compare_treats_small_delta_as_noise_and_large_as_advisory() {
        let baseline = serde_json::json!({"cases": [
            {"surface": "parse", "fixture": "arithmetic/small.expr", "timing": {"median_ns": 1000}},
            {"surface": "cli_starter", "fixture": "cli", "timing": {"warm_median_ns": 1000}}
        ]});
        let current = serde_json::json!({"cases": [
            {"surface": "parse", "fixture": "arithmetic/small.expr", "timing": {"median_ns": 1050}},
            {"surface": "parse", "fixture": "arithmetic/large.expr", "timing": {"median_ns": 1}},
            {"surface": "cli_starter", "fixture": "cli", "timing": {"warm_median_ns": 1500, "median_ns": 1}}
        ]});
        let lines = comparison_lines(&baseline, &current);
        assert!(lines.iter().any(|line| line.contains("within noise")));
        assert!(lines.iter().any(|line| line.contains("no baseline case")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("ADVISORY: slower beyond noise"))
        );
    }
}
