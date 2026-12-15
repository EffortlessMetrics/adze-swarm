//! Bind a product smoke measurement to its source, oracle, cases and Cargo image.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use super::{MANIFEST, RunOptions, command_stdout, run_command, sha256_hex, tracked_dirty_status};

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

pub(super) fn cases<'a>(
    runner: &'a Value,
    fixtures: &Fixtures,
    opts: &RunOptions,
) -> Result<&'a [Value]> {
    ensure!(
        runner["schema"] == 1
            && runner["kind"] == "adze-perf-runner"
            && runner["grammar"] == GRAMMAR,
        "wrong perf_runner case schema or grammar"
    );
    let rows = runner["cases"]
        .as_array()
        .context("missing perf_runner cases")?;
    measurements(rows, fixtures, opts.iterations, opts.warmup, false)?;
    Ok(rows)
}

fn measurements(
    rows: &[Value],
    fixtures: &Fixtures,
    iterations: u32,
    warmup: u32,
    with_cli: bool,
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
    if with_cli {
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
            ensure!(
                (case["oracle"] == CLI_ORACLE || case["oracle"] == OLD_CLI_ORACLE)
                    && case["cli_version_output"]
                        .as_str()
                        .and_then(|s| s.strip_prefix("adze "))
                        .is_some_and(|s| semver::Version::parse(s).is_ok())
                    && case.get("cli_sha256").is_none_or(|id| hex_id(id, 64))
                    && timing["warm_samples"] == 3
                    && ["cold_first_spawn_ns", "warm_median_ns"]
                        .iter()
                        .all(|k| timing[*k].as_u64().is_some_and(|n| n > 0)),
                "invalid CLI startup case"
            );
            continue;
        }
        let (bytes, digest) = fixtures
            .files
            .get(fixture)
            .context("unknown case fixture")?;
        ensure!(
            case["fixture_bytes"] == *bytes
                && case["fixture_sha256"] == *digest
                && case["oracle"] == CASE_ORACLE
                && timing["samples"] == iterations
                && timing["warmup"] == warmup
                && valid_summary(timing, iterations),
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

/// Schema 1 predates the optional source object, grammar and ordered oracle
/// facts. Accept the historical form only with its full original case set.
pub(super) fn receipt(receipt: &Value, fixtures: &Fixtures) -> Result<()> {
    ensure!(
        receipt["schema"] == 1
            && receipt["kind"] == "adze-perf-receipt"
            && receipt["issue"] == 869
            && receipt["status"] == "advisory"
            && receipt["blocking"] == false
            && (hex_id(&receipt["commit"], 40) || hex_id(&receipt["commit"], 64))
            && receipt
                .get("source")
                .is_none_or(|s| s["commit"] == receipt["commit"]
                    && (hex_id(&s["tree"], 40) || hex_id(&s["tree"], 64))
                    && hex_id(&s["cargo_lock_sha256"], 64))
            && receipt["environment"]["profile"] == "release"
            && receipt["oracle_result"] == "pass (before timing)"
            && receipt["runner_class"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
            && receipt.get("grammar").is_none_or(|g| g == GRAMMAR)
            && receipt
                .get("oracle_facts")
                .is_none_or(|facts| facts == &json!(fixtures.facts)),
        "invalid product-smoke receipt"
    );
    let count = |name: &str| {
        receipt["settings"][name]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .context("missing measurement settings")
    };
    measurements(
        receipt["cases"]
            .as_array()
            .context("missing baseline cases")?,
        fixtures,
        count("iterations")?,
        count("warmup")?,
        true,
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
