//! Bind a product measurement to its source, oracle, cases and Cargo image.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use super::{
    MANIFEST, Profile, RunOptions, command_stdout, run_command, sha256_hex, tracked_dirty_status,
};

pub(super) const ORACLE: &str =
    "verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar";
// Schema 1 of benchmarks/src/bin/perf_runner.rs.
pub(super) const GRAMMAR: &str = "arithmetic (adze-example, pure-rust)";
const CASE_ORACLE: &str =
    "parse ok; parse_document ok; zero diagnostics; typed AST ok; JSON schema+tree present";
pub(super) const CLI_FIXTURE: &str = "adze --version (release binary spawn)";
pub(super) const CLI_ORACLE: &str = "every spawn exits 0 with the expected CLI version";
const OLD_CLI_ORACLE: &str = "every spawn exits 0 with non-empty --version output";

pub(super) fn source() -> Result<Value> {
    let commit = command_stdout("git", &["rev-parse", "HEAD"])?;
    let tree = command_stdout("git", &["rev-parse", "HEAD^{tree}"])?;
    let status = command_stdout("git", &["status", "--porcelain", "--untracked-files=no"])?;
    ensure!(status != "unknown", "missing Git status");
    let dirty = tracked_dirty_status(&status);
    let lock = fs::read("Cargo.lock").context("reading workspace Cargo.lock")?;
    let mut source = json!({
        "commit": commit,
        "tree": tree,
        "tracked_dirty": !dirty.is_empty(),
        "tracked_dirty_status": dirty,
        "cargo_lock_sha256": sha256_hex(&lock),
    });
    if !dirty.is_empty() {
        // The same modified paths can have different bytes after the run.
        let diff = run_command(
            "git",
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--binary",
                "HEAD",
                "--",
            ],
        )?;
        ensure!(diff.status.success(), "could not identify tracked changes");
        source["tracked_diff_sha256"] = Value::String(sha256_hex(&diff.stdout));
    }
    Ok(source)
}

pub(super) struct Fixtures {
    files: BTreeMap<String, (usize, String)>,
    facts: Vec<String>,
}

pub(super) fn fixtures() -> Result<Fixtures> {
    let mut files = BTreeMap::new();
    let mut facts = Vec::new();
    for (label, pairs, value) in [
        ("small", 25, -22749),
        ("medium", 100, -1363499),
        ("large", 250, -21021249),
    ] {
        let name = format!("arithmetic/{label}.expr");
        let bytes = fs::read(Path::new("benchmarks/fixtures").join(&name))
            .with_context(|| format!("reading oracle fixture {name}"))?;
        let digest = sha256_hex(&bytes);
        facts.push(format!(
            "{name}: {} bytes, sha256={digest}, {pairs} ordered products, value={value}",
            bytes.len()
        ));
        files.insert(name, (bytes.len(), digest));
    }
    Ok(Fixtures { files, facts })
}

/// Libtest can exit successfully with a missing selector or an ignored test.
pub(super) fn oracle(stdout: &[u8], stderr: &str, fixtures: &Fixtures) -> Result<Vec<String>> {
    let text = std::str::from_utf8(stdout)?;
    let mut lines = text.lines().filter(|s| !s.is_empty());
    let header = lines.next();
    let row = lines.next();
    let complete = lines
        .next()
        .and_then(|s| {
            s.strip_prefix("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; ")
        })
        .and_then(|s| s.split_once(" filtered out; finished in "))
        .is_some_and(|(filtered, elapsed)| {
            filtered.parse::<usize>().is_ok()
                && elapsed
                    .strip_suffix('s')
                    .and_then(|s| s.parse::<f64>().ok())
                    .is_some_and(|n| n.is_finite() && n >= 0.0)
        });
    ensure!(
        header == Some("running 1 test")
            && row == Some(format!("test {ORACLE} ... ok").as_str())
            && complete
            && lines.next().is_none()
            && !stderr
                .lines()
                .map(str::trim_start)
                .any(|s| s.starts_with("running ") || s.starts_with("test ")),
        "correctness oracle must execute exactly {ORACLE} once"
    );
    let facts = super::oracle_fact_lines(stderr);
    ensure!(
        facts == fixtures.facts,
        "correctness oracle fixture facts missing or inconsistent"
    );
    Ok(facts)
}

/// The runner takes the integer mean and the middle sample (or the integer
/// mean of the middle pair). Bound the sum of a sorted sample set with the
/// observed endpoints and median. Work in u128 as in perf_timing.rs.
fn valid_summary(timing: &Value, samples: u32) -> bool {
    let [Some(min), Some(mean), Some(median), Some(max)] =
        ["min_ns", "mean_ns", "median_ns", "max_ns"]
            .map(|key| timing[key].as_u64().map(u128::from))
    else {
        return false;
    };
    if min == 0 || !(min..=max).contains(&median) {
        return false;
    }
    match u128::from(samples) {
        0 => false,
        1 => min == max && mean == min,
        2 => mean == median && median == (min + max) / 2,
        n => {
            // Each extreme packs one side with its endpoint and the
            // remaining interior samples with the median. An even-sized
            // middle pair may sum to 2 * median + 1 due to truncation.
            let side = (n - 1) / 2;
            let middle = n - side - 1;
            let least = side * min + middle * median + max;
            let most = min
                + middle * median
                + side * max
                + u128::from(n.is_multiple_of(2) && median < max);
            (least / n..=most / n).contains(&mean)
        }
    }
}

/// Independently recalculate the whole schema-2 summary from the retained
/// samples, including the median absolute deviation (MAD). Integer division
/// matches the runner for even-sized samples and the nanosecond mean.
fn valid_samples(timing: &Value, iterations: u32) -> bool {
    fn median(sorted: &[u64]) -> u64 {
        let middle = sorted.len() / 2;
        sorted[(sorted.len() - 1) / 2].midpoint(sorted[middle])
    }
    let Some(raw) = timing["samples_ns"].as_array() else {
        return false;
    };
    if raw.is_empty() || raw.len() != iterations as usize {
        return false;
    }
    let Some(mut times) = raw.iter().map(Value::as_u64).collect::<Option<Vec<_>>>() else {
        return false;
    };
    times.sort_unstable();
    let center = median(&times);
    let mean = times.iter().copied().map(u128::from).sum::<u128>() / u128::from(iterations);
    // A single elapsed duration may round down to zero. Keep all ticks
    // and validate them against the summary, including a zero median.
    if timing["min_ns"] != times[0]
        || timing["max_ns"] != times[times.len() - 1]
        || timing["median_ns"] != center
        || timing["mean_ns"] != mean as u64
    {
        return false;
    }
    for ns in &mut times {
        *ns = ns.abs_diff(center);
    }
    times.sort_unstable();
    timing["mad_ns"] == median(&times)
}

fn valid_spawns(timing: &Value) -> bool {
    let Ok(mut times) = serde_json::from_value::<[u64; 3]>(timing["warm_samples_ns"].clone())
    else {
        return false;
    };
    times.sort_unstable();
    times[0] > 0 && timing["warm_median_ns"] == times[1]
}

pub(super) fn cases<'a>(
    profile: Profile,
    runner: &'a Value,
    fixtures: &Fixtures,
    opts: &RunOptions,
) -> Result<&'a [Value]> {
    ensure!(
        runner["schema"] == profile.schema()
            && runner["kind"] == "adze-perf-runner"
            && runner["grammar"] == profile.grammar(),
        "wrong perf_runner case schema or grammar"
    );
    let rows = runner["cases"]
        .as_array()
        .context("missing perf_runner cases")?;
    measurements(profile, rows, fixtures, opts.iterations, opts.warmup, None)?;
    Ok(rows)
}

fn measurements(
    profile: Profile,
    rows: &[Value],
    fixtures: &Fixtures,
    iterations: u32,
    warmup: u32,
    receipt: Option<ReceiptFormat>,
) -> Result<()> {
    let mut required = BTreeSet::new();
    for entry in MANIFEST
        .iter()
        .filter(|c| c.status == "measured" && c.surface != "cli_starter")
    {
        for fixture in fixtures.files.keys() {
            required.insert((entry.surface, fixture.as_str()));
        }
    }
    for case in profile.extra() {
        ensure!(
            required.insert((case.surface, case.fixture)),
            "duplicate manifest measurement"
        );
    }
    if receipt.is_some() {
        required.insert(("cli_starter", CLI_FIXTURE));
    }
    for case in rows {
        let surface = case["surface"].as_str().context("missing case surface")?;
        let fixture = case["fixture"].as_str().context("missing case fixture")?;
        ensure!(
            required.remove(&(surface, fixture)),
            "unexpected or duplicate case {surface}/{fixture}"
        );
        let timing = &case["timing"];
        if surface == "cli_starter" {
            let matches_producer = if receipt == Some(ReceiptFormat::Current) {
                case["oracle"] == CLI_ORACLE
                    && hex_id(&case["cli_sha256"], 64)
                    && case["cargo_fresh"].is_boolean()
            } else {
                case["oracle"] == OLD_CLI_ORACLE
                    && case.get("cli_sha256").is_none()
                    && case.get("cargo_fresh").is_none()
            };
            ensure!(
                matches_producer
                    && case["cli_version_output"]
                        .as_str()
                        .and_then(|s| s.strip_prefix("adze "))
                        .is_some_and(|s| semver::Version::parse(s).is_ok())
                    && timing["warm_samples"] == 3
                    && (profile == Profile::ProductSmoke
                        || (case["origin"] == "cargo-release-cli" && valid_spawns(timing)))
                    && ["cold_first_spawn_ns", "warm_median_ns"]
                        .iter()
                        .all(|k| timing[*k].as_u64().is_some_and(|n| n > 0)),
                "invalid CLI startup case"
            );
            continue;
        }
        let fixture_ok = if let Some(entry) = profile
            .extra()
            .iter()
            .find(|e| e.surface == surface && e.fixture == fixture)
        {
            case["fixture_bytes"] == entry.source.len()
                && case["origin"] == entry.origin
                && case["query"] == json!(entry.query())
                && case["fixture_sha256"] == sha256_hex(entry.source.as_bytes())
                && case["oracle"] == entry.oracle
                && case["claim_boundary"] == entry.boundary
        } else {
            let (bytes, digest) = fixtures
                .files
                .get(fixture)
                .context("unknown case fixture")?;
            case["fixture_bytes"] == *bytes
                && (profile == Profile::ProductSmoke || case["origin"] == super::product_cases::LR)
                && case["fixture_sha256"] == *digest
                && case["oracle"] == CASE_ORACLE
        };
        ensure!(
            fixture_ok
                && timing["samples"] == iterations
                && timing["warmup"] == warmup
                && match profile {
                    Profile::ProductSmoke => valid_summary(timing, iterations),
                    Profile::ProductPaths => valid_samples(timing, iterations),
                },
            "inconsistent case {surface}/{fixture}"
        );
    }
    ensure!(
        required.is_empty(),
        "missing perf_runner cases: {required:?}"
    );
    Ok(())
}

fn hex_id(value: &Value, len: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The three schema-1 producers used distinct oracle commands. Each added
/// fields together. Missing current evidence cannot select an older format.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiptFormat {
    Original,
    Locked,
    Current,
}

fn receipt_format(profile: Profile, receipt: &Value) -> Result<ReceiptFormat> {
    let command = receipt["oracle_command"]
        .as_str()
        .context("missing oracle command")?;
    let legacy =
        format!("-p adze-benchmarks --test verify_fixture_parsing {ORACLE} -- --exact --nocapture");
    if command == profile.oracle_command() {
        Ok(ReceiptFormat::Current)
    } else if profile == Profile::ProductPaths {
        anyhow::bail!("unrecognized product-paths oracle command")
    } else if command == format!("cargo test -q --locked {legacy}") {
        Ok(ReceiptFormat::Locked)
    } else if command == format!("cargo test -q {legacy}") {
        Ok(ReceiptFormat::Original)
    } else {
        anyhow::bail!("unrecognized product-smoke oracle command")
    }
}

fn nonblank(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn valid_host(host: &Value) -> bool {
    let Some(fields) = host.as_object() else {
        return false;
    };
    ["available_parallelism", "memory_kib"].iter().all(|key| {
        fields
            .get(*key)
            .is_some_and(|v| v.is_null() || v.as_u64().is_some_and(|n| n > 0))
    }) && ["kernel_release", "cgroup_memory_max", "cgroup_cpu_max"]
        .iter()
        .all(|key| fields.get(*key).is_some_and(|v| v.is_null() || nonblank(v)))
}

fn valid_source(source: &Value, commit: &str, format: ReceiptFormat) -> bool {
    let Some(status) = source["tracked_dirty_status"].as_array() else {
        return false;
    };
    let dirty = !status.is_empty();
    source["commit"] == commit
        && hex_id(&source["tree"], commit.len())
        && hex_id(&source["cargo_lock_sha256"], 64)
        && status.iter().all(nonblank)
        && source["tracked_dirty"] == dirty
        && if dirty && format == ReceiptFormat::Current {
            hex_id(&source["tracked_diff_sha256"], 64)
        } else {
            source.get("tracked_diff_sha256").is_none()
        }
}

pub(super) fn receipt(profile: Profile, receipt: &Value, fixtures: &Fixtures) -> Result<()> {
    ensure!(
        receipt["schema"] == profile.schema(),
        "expected {} schema {}",
        profile.name(),
        profile.schema()
    );
    let format = receipt_format(profile, receipt)?;
    let commit = receipt["commit"]
        .as_str()
        .context("missing receipt commit")?;
    let env = &receipt["environment"];
    ensure!(
        receipt["kind"] == "adze-perf-receipt"
            && receipt["issue"] == 869
            && receipt["status"] == "advisory"
            && receipt["blocking"] == false
            && (hex_id(&receipt["commit"], 40) || hex_id(&receipt["commit"], 64))
            && env["profile"] == "release"
            && ["os", "arch", "cpu", "rustc", "cargo", "features"]
                .iter()
                .all(|key| nonblank(&env[*key]))
            && receipt["oracle_result"] == "pass (before timing)"
            && nonblank(&receipt["runner_class"]),
        "invalid {} receipt",
        profile.name()
    );
    ensure!(
        if format == ReceiptFormat::Original {
            receipt.get("source").is_none() && receipt.get("oracle_facts").is_none()
        } else {
            valid_source(&receipt["source"], commit, format)
                && receipt["oracle_facts"] == json!(fixtures.facts)
        },
        "missing or inconsistent source or fixture evidence"
    );
    ensure!(
        if format == ReceiptFormat::Current {
            receipt["grammar"] == profile.grammar()
        } else {
            receipt.get("grammar").is_none()
        },
        "grammar does not match the receipt format"
    );
    let count = |name: &str| {
        receipt["settings"][name]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .context("missing measurement settings")
    };
    let iterations = count("iterations")?;
    let warmup = count("warmup")?;
    if profile == Profile::ProductPaths {
        ensure!(
            receipt["receipt_profile"] == profile.name()
                && env["features"] == profile.features()
                && valid_host(&env["host"])
                && receipt["comparison_policy"]["noise_threshold_pct"]
                    == super::NOISE_THRESHOLD_PCT
                && receipt["comparison_policy"]["blocking"] == false
                && receipt["limitations"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|s| s == profile.scope()))
                && receipt["manifest"] == Value::Array(profile.manifest(warmup, iterations))
                && receipt["runner_command"] == profile.runner_command(warmup, iterations),
            "inconsistent product-paths profile, command or manifest"
        );
    }
    measurements(
        profile,
        receipt["cases"]
            .as_array()
            .context("missing baseline cases")?,
        fixtures,
        iterations,
        warmup,
        Some(format),
    )
}

/// Cargo resolves config, target triples and CARGO_TARGET_DIR. Its artifact
/// message is authoritative even when an older same-version CLI exists.
pub(super) fn cli_image(messages: &[u8]) -> Result<(PathBuf, bool, String)> {
    let manifest = fs::canonicalize("cli/Cargo.toml")?;
    let package = fs::read_to_string(&manifest)?.parse::<toml::Table>()?;
    let version = package
        .get("package")
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str)
        .context("missing CLI version")?;
    let mut image = None;
    for line in std::str::from_utf8(messages)?.lines() {
        let message: Value = serde_json::from_str(line).context("reading Cargo build messages")?;
        if message["reason"] != "compiler-artifact"
            || message["target"]["name"] != "adze"
            || message["target"]["kind"] != json!(["bin"])
        {
            continue;
        }
        let owner = message["manifest_path"]
            .as_str()
            .context("missing CLI manifest")?;
        ensure!(
            fs::canonicalize(owner)? == manifest && image.is_none(),
            "expected a single adze-cli artifact"
        );
        let path = PathBuf::from(
            message["executable"]
                .as_str()
                .context("missing CLI executable")?,
        );
        ensure!(
            path.is_absolute() && path.is_file(),
            "missing CLI artifact at {}",
            path.display()
        );
        let fresh = message["fresh"]
            .as_bool()
            .context("missing Cargo freshness")?;
        image = Some((path, fresh, format!("adze {version}")));
    }
    image.context("no adze-cli binary from this Cargo build")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_contradictory_or_partial_libtest_reports() {
        let fixtures = Fixtures {
            files: BTreeMap::new(),
            facts: vec![],
        };
        let report = format!(
            "running 1 test\ntest {ORACLE} ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s\n"
        );
        assert!(oracle(report.as_bytes(), "", &fixtures).is_ok());
        for bad in [
            report.replace("running 1 test", "running 0 tests"),
            report.replace("running 1 test", ""),
            report.replace(
                "running 1 test",
                "running 2 tests\ntest another ... ignored",
            ),
            report.replace("0 measured; 9 filtered out; finished in 0.01s", ""),
        ] {
            assert!(oracle(bad.as_bytes(), "", &fixtures).is_err(), "{bad}");
        }
        assert!(oracle(report.as_bytes(), "running 0 tests\n", &fixtures).is_err());
    }

    #[test]
    fn schema_two_retains_sub_tick_measurements_with_exact_summaries() {
        for (raw, mean, median, mad) in [
            ([0, 100, 100], 66, 100, 0),
            ([0, 0, 100], 33, 0, 0),
            ([0, 0, 0], 0, 0, 0),
        ] {
            let mut timing = json!({"samples_ns":raw,"min_ns":0,"max_ns":raw[2],"mean_ns":mean,"median_ns":median,"mad_ns":mad});
            assert!(valid_samples(&timing, 3), "{timing}");
            timing["min_ns"] = json!(1);
            assert!(!valid_samples(&timing, 3));
        }
    }

    #[test]
    fn recomputes_timing_and_deviation_for_unsorted_even_odd_and_large_inputs() {
        for (raw, min, max, mean, median, mad) in [
            (vec![17, 5, 2], 2, 17, 8, 5, 3),
            (vec![1, 10, 4, 5], 1, 10, 5, 4, 2),
            (
                vec![u64::MAX, 1],
                1,
                u64::MAX,
                1u64 << 63,
                1u64 << 63,
                (1u64 << 63) - 1,
            ),
        ] {
            let n = u32::try_from(raw.len()).unwrap();
            let summary = json!({"samples_ns":raw,"min_ns":min,"max_ns":max,"mean_ns":mean,"median_ns":median,"mad_ns":mad});
            assert!(valid_samples(&summary, n));
            assert!(!valid_samples(&summary, n + 1));
            for k in ["min_ns", "max_ns", "mean_ns", "median_ns", "mad_ns"] {
                let mut bad = summary.clone();
                bad[k] = json!(0);
                assert!(!valid_samples(&bad, n), "{k}");
            }
        }
        for raw in [
            json!([]),
            json!([0]),
            json!([-1]),
            json!([1.25]),
            json!(["2"]),
        ] {
            assert!(!valid_samples(&json!({"samples_ns":raw}), 1));
        }
    }

    #[test]
    fn integer_summary_bounds_match_enumerated_samples() {
        // Independently enumerate every array of one to six values in 1..=4.
        for n in 1..=6 {
            let mut observed = BTreeSet::new();
            for mut digits in 0..4u32.pow(n) {
                let mut row = (0..n)
                    .map(|_| {
                        let value = digits % 4 + 1;
                        digits /= 4;
                        value
                    })
                    .collect::<Vec<_>>();
                row.sort_unstable();
                let len = row.len();
                observed.insert((
                    row[0],
                    row.iter().sum::<u32>() / n,
                    (row[(len - 1) / 2] + row[len / 2]) / 2,
                    row[len - 1],
                ));
            }
            for code in 0..256u32 {
                let [min, mean, median, max] = [0, 2, 4, 6].map(|shift| 1 + ((code >> shift) & 3));
                let summary = json!({"min_ns":min,"mean_ns":mean,"median_ns":median,"max_ns":max});
                assert_eq!(
                    valid_summary(&summary, n),
                    observed.contains(&(min, mean, median, max)),
                    "n={n}, {summary}"
                );
            }
        }
        let impossible = json!({"min_ns":1,"mean_ns":100,"median_ns":1,"max_ns":100});
        assert!(!valid_summary(&impossible, 30));
    }
}
