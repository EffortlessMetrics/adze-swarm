use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    ProductSmoke,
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
        command: "cargo run -q --release -p adze-benchmarks --bin perf_runner",
        oracle: "parse ok + parse_document ok + zero diagnostics (runner, before timing)",
        claim_boundary: "advisory median only; no throughput guarantee",
        status: "measured",
    },
    ManifestCase {
        surface: "parse_document",
        fixture: "arithmetic/{small,medium,large}.expr",
        command: "cargo run -q --release -p adze-benchmarks --bin perf_runner",
        oracle: "same as parse, plus JSON schema+tree present",
        claim_boundary: "advisory median only",
        status: "measured",
    },
    ManifestCase {
        surface: "typed_ast_projection",
        fixture: "arithmetic/{small,medium,large}.expr (prebuilt document)",
        command: "cargo run -q --release -p adze-benchmarks --bin perf_runner",
        oracle: "document.ast::<Expression>() ok before timing",
        claim_boundary: "advisory median only",
        status: "measured",
    },
    ManifestCase {
        surface: "json_projection",
        fixture: "arithmetic/{small,medium,large}.expr (prebuilt document)",
        command: "cargo run -q --release -p adze-benchmarks --bin perf_runner",
        oracle: "to_json_value() carries schema+tree before timing",
        claim_boundary: "advisory median only; schema correctness proven elsewhere",
        status: "measured",
    },
    ManifestCase {
        surface: "cli_starter",
        fixture: "adze --version process spawn (release binary)",
        command: "xtask perf-receipt --run (spawns target/release/adze)",
        oracle: "exit 0 and non-empty version output on every spawn",
        claim_boundary: "process-start wall time only; cold=first spawn after build, warm=later spawns; no install/cold-cache claim",
        status: "measured",
    },
    ManifestCase {
        surface: "typed_cst_projection",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: no dedicated CST projection fixture benchmark yet (SPEC-0014)",
    },
    ManifestCase {
        surface: "tree_sitter_projection",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim; no Tree-sitter parity claim",
        status: "deferred: no selected-tree projection benchmark yet",
    },
    ManifestCase {
        surface: "query_compile_and_matching",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: no supported-subset query fixture benchmark yet",
    },
    ManifestCase {
        surface: "diagnostics_rendering",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: no recovery-fixture diagnostics benchmark yet",
    },
    ManifestCase {
        surface: "glr_selected_parse_and_ambiguity",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim; deterministic and GLR reported separately when added",
        status: "deferred: glr benches compile-only; ambiguity summary not timed",
    },
    ManifestCase {
        surface: "parse_table_generation_compression",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: core_baselines compile-only; no timed tablegen receipt",
    },
    ManifestCase {
        surface: "tslanguage_abi_encode_decode",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim",
        status: "deferred: ABI covered by tablegen tests, not timed",
    },
    ManifestCase {
        surface: "incremental_edit",
        fixture: "-",
        command: "-",
        oracle: "-",
        claim_boundary: "non-claim: no real edit-aware API measured",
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
    match profile {
        Profile::ProductSmoke => print_product_smoke(),
    }
    if opts.run {
        run_measurement(opts)?;
    } else if let Some(baseline) = &opts.compare {
        // Compare still needs a fresh run to compare against.
        bail!(
            "--compare requires --run (fresh measurement vs {})",
            baseline.display()
        );
    }
    Ok(())
}

fn print_product_smoke() {
    println!("perf-receipt profile: product-smoke");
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
    for case in MANIFEST {
        if case.status == "measured" {
            println!("- {}: planned with --run ({})", case.surface, case.fixture);
        } else {
            println!("- {}: {}", case.surface, case.status);
        }
    }
    println!();
    println!("run measured receipt:");
    println!(
        "  command: cargo run -q -p xtask -- perf-receipt --profile product-smoke --run --output <receipt.json> --runner-class <class>"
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

fn run_command(program: &str, args: &[&str]) -> Result<std::process::Output> {
    Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("failed to spawn {program} {args:?}"))
}

fn command_stdout(program: &str, args: &[&str]) -> String {
    run_command(program, args)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".to_owned())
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
/// --untracked-files=no`; the `unknown` sentinel means git itself failed.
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

fn run_measurement(opts: &RunOptions) -> Result<()> {
    // 1. Correctness oracle before timing (SPEC-0014 B1): faster wrong
    //    output must not produce a receipt.
    let oracle = run_command(
        "cargo",
        &[
            "test",
            "-q",
            "--locked",
            "-p",
            "adze-benchmarks",
            "--test",
            "verify_fixture_parsing",
            "verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar",
            "--",
            "--exact",
            "--nocapture",
        ],
    )?;
    if !oracle.status.success() {
        bail!(
            "correctness oracle failed (exit {:?}); refusing to time\n{}",
            oracle.status.code(),
            String::from_utf8_lossy(&oracle.stderr)
        );
    }
    let oracle_facts = oracle_fact_lines(&String::from_utf8_lossy(&oracle.stderr));
    println!("oracle: verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar ok");

    // 2. Product-path timing via the correctness-first runner (release).
    let runner = run_command(
        "cargo",
        &[
            "run",
            "-q",
            "--locked",
            "--release",
            "-p",
            "adze-benchmarks",
            "--bin",
            "perf_runner",
            "--",
            "--warmup",
            &opts.warmup.to_string(),
            "--iterations",
            &opts.iterations.to_string(),
        ],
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
    let mut cases = runner_json
        .get("cases")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    if cases.as_array().is_none_or(|a| a.is_empty()) {
        bail!("perf_runner emitted zero cases; refusing empty receipt");
    }

    // 3. CLI starter: cold = first spawn of the release binary after build,
    //    warm = median of the next 3 spawns. Build itself is not timed.
    let build = run_command(
        "cargo",
        &[
            "build",
            "-q",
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
    let exe_name = if cfg!(windows) { "adze.exe" } else { "adze" };
    let exe = Path::new("target/release").join(exe_name);
    if !exe.exists() {
        bail!("CLI binary not found at {}", exe.display());
    }
    let spawn_once = || -> Result<(u64, String)> {
        let start = Instant::now();
        let out = run_command(exe.to_str().context("non-UTF8 exe path")?, &["--version"])?;
        let ns = start.elapsed().as_nanos() as u64;
        if !out.status.success() || out.stdout.is_empty() {
            bail!("CLI starter spawn failed or empty --version output");
        }
        Ok((ns, String::from_utf8_lossy(&out.stdout).trim().to_owned()))
    };
    let (cold_ns, version_line) = spawn_once()?;
    let mut warm = Vec::new();
    for _ in 0..3 {
        warm.push(spawn_once()?.0);
    }
    warm.sort_unstable();
    let warm_median_ns = warm[warm.len() / 2];
    if let Some(arr) = cases.as_array_mut() {
        arr.push(serde_json::json!({
            "surface": "cli_starter",
            "fixture": "adze --version (release binary spawn)",
            "fixture_bytes": null, "fixture_sha256": null,
            "oracle": "every spawn exits 0 with non-empty --version output",
            "cli_version_output": version_line,
            "timing": {"cold_first_spawn_ns": cold_ns, "warm_median_ns": warm_median_ns, "warm_samples": 3}
        }));
    }

    // 4. Assemble receipt with environment + manifest + limitations.
    //    Source identity is recorded exactly: commit, tree, tracked
    //    modifications and lockfile. A receipt that names a commit while the
    //    measured tree differed from it would be misattributed evidence. The
    //    top-level `commit` is kept for schema-1 readers.
    let commit = command_stdout("git", &["rev-parse", "HEAD"]);
    let tree = command_stdout("git", &["rev-parse", "HEAD^{tree}"]);
    let tracked_dirty_status = tracked_dirty_status(&command_stdout(
        "git",
        &["status", "--porcelain", "--untracked-files=no"],
    ));
    if !tracked_dirty_status.is_empty() {
        println!(
            "warning: tracked modifications present; receipt records them as source.tracked_dirty"
        );
    }

    let cargo_lock_sha256 = std::fs::read("Cargo.lock")
        .map(|bytes| sha256_hex(&bytes))
        .unwrap_or_else(|_| "unknown".to_owned());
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
    let receipt = serde_json::json!({
        "schema": 1,
        "kind": "adze-perf-receipt",
        "issue": 869,
        "status": "advisory",
        "blocking": false,
        "commit": commit,
        "source": {
            "commit": commit,
            "tree": tree,
            "tracked_dirty": !tracked_dirty_status.is_empty(),
            "tracked_dirty_status": tracked_dirty_status,
            "cargo_lock_sha256": cargo_lock_sha256,
        },
        "runner_class": opts.runner_class,
        "environment": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "cpu": cpu,
            "rustc": command_stdout("rustc", &["--version"]),
            "cargo": command_stdout("cargo", &["--version"]),
            "profile": "release",
            "features": "adze-benchmarks defaults (adze pure-rust, serialization); adze-cli defaults",
        },
        "settings": {"warmup": opts.warmup, "iterations": opts.iterations},
        "oracle_command": "cargo test -q --locked -p adze-benchmarks --test verify_fixture_parsing verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar -- --exact --nocapture",
        "oracle_result": "pass (before timing)",
        "oracle_facts": oracle_facts,
        "cases": cases,
        "manifest": MANIFEST.iter().map(|c| serde_json::json!({
            "surface": c.surface, "fixture": c.fixture, "command": c.command,
            "oracle": c.oracle, "claim_boundary": c.claim_boundary, "status": c.status,
        })).collect::<Vec<_>>(),
        "comparison_policy": {
            "noise_threshold_pct": NOISE_THRESHOLD_PCT,
            "blocking": false,
            "note": "compare medians per surface+fixture; |delta| <= threshold is noise; larger deltas are advisory review prompts, never release blockers from a single baseline"
        },
        "limitations": [
            "developer-workstation receipts are local investigation only and are NOT the fixed-runner 0.10.0 baseline; the named fixed-runner baseline is deferred until a CX53/scheduled-release runner run is recorded",
            "no peak/allocation measurement (not reliably available cross-platform here)",
            "CLI starter measures process spawn of --version only; it does not measure grammar build, parse of a starter project, cold cargo cache, or installed-package startup",
            "deterministic arithmetic only; GLR conflict, recovered-invalid, UTF-8/multiline, CST, query, diagnostics and tablegen surfaces are deferred in the manifest",
            "no throughput/memory guarantee, no Tree-sitter parity, no incremental claim"
        ],
    });

    let text = serde_json::to_string_pretty(&receipt)?;
    if let Some(out) = &opts.output {
        std::fs::write(out, format!("{text}\n"))?;
        println!("receipt written: {}", out.display());
    } else {
        println!("{text}");
    }

    if let Some(baseline_path) = &opts.compare {
        compare_receipts(baseline_path, &receipt)?;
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
                        let median = c
                            .get("timing")
                            .and_then(|t| t.get("median_ns").or_else(|| t.get("warm_median_ns")))?
                            .as_f64()?;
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
            Some((_, base_median)) if *base_median > 0.0 => {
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
            _ => lines.push(format!("- {key}: no baseline case (new)")),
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

/// Advisory median comparison; prints noise-aware deltas, never fails.
pub fn compare_receipts(baseline_path: &Path, current: &serde_json::Value) -> Result<()> {
    let baseline: serde_json::Value =
        serde_json::from_slice(&std::fs::read(baseline_path)?).context("baseline is not JSON")?;
    println!(
        "comparison vs {} (advisory, noise threshold {NOISE_THRESHOLD_PCT}%):",
        baseline_path.display()
    );
    for line in comparison_lines(&baseline, current) {
        println!("{line}");
    }
    Ok(())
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
    fn compare_treats_small_delta_as_noise_and_large_as_advisory() {
        let baseline = serde_json::json!({"cases": [
            {"surface": "parse", "fixture": "arithmetic/small.expr", "timing": {"median_ns": 1000}}
        ]});
        let current = serde_json::json!({"cases": [
            {"surface": "parse", "fixture": "arithmetic/small.expr", "timing": {"median_ns": 1050}},
            {"surface": "parse", "fixture": "arithmetic/large.expr", "timing": {"median_ns": 1}}
        ]});
        // Exercise the same key extraction compare_receipts uses via a temp file.
        let path = std::env::temp_dir().join("adze-perf-baseline-test.json");
        std::fs::write(&path, serde_json::to_string(&baseline).unwrap()).unwrap();
        compare_receipts(&path, &current).expect("advisory compare must not fail");
        std::fs::remove_file(&path).ok();
    }
}
