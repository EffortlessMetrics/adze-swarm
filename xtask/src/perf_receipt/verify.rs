//! Bind a product smoke measurement to its source, oracle, cases and Cargo image.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use super::{MANIFEST, RunOptions, command_stdout, sha256_hex, tracked_dirty_status};

pub(super) const ORACLE: &str =
    "verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar";

pub(super) fn source() -> Result<Value> {
    let commit = command_stdout("git", &["rev-parse", "HEAD"])?;
    let tree = command_stdout("git", &["rev-parse", "HEAD^{tree}"])?;
    let status = command_stdout("git", &["status", "--porcelain", "--untracked-files=no"])?;
    ensure!(status != "unknown", "missing Git status");
    let dirty = tracked_dirty_status(&status);
    let lock = fs::read("Cargo.lock").context("reading workspace Cargo.lock")?;
    Ok(json!({
        "commit": commit,
        "tree": tree,
        "tracked_dirty": !dirty.is_empty(),
        "tracked_dirty_status": dirty,
        "cargo_lock_sha256": sha256_hex(&lock),
    }))
}

pub(super) type Fixtures = BTreeMap<String, (usize, String)>;

/// Libtest can exit successfully with a missing selector or an ignored test.
pub(super) fn oracle(stdout: &[u8], facts: &[String]) -> Result<Fixtures> {
    let text = std::str::from_utf8(stdout)?;
    let id = format!("test {ORACLE} ... ok");
    let mut summaries = text.lines().filter(|s| s.starts_with("test result:"));
    ensure!(
        text.lines().filter(|s| *s == id).count() == 1
            && summaries
                .next()
                .is_some_and(|s| s.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
            && summaries.next().is_none(),
        "correctness oracle must execute exactly {ORACLE} once"
    );
    let mut fixtures = Fixtures::new();
    let mut expected = Vec::new();
    for (label, pairs, value) in [
        ("small", 25, -22749),
        ("medium", 100, -1363499),
        ("large", 250, -21021249),
    ] {
        let name = format!("arithmetic/{label}.expr");
        let bytes = fs::read(Path::new("benchmarks/fixtures").join(&name))
            .with_context(|| format!("reading oracle fixture {name}"))?;
        let digest = sha256_hex(&bytes);
        expected.push(format!(
            "{name}: {} bytes, sha256={digest}, {pairs} ordered products, value={value}",
            bytes.len()
        ));
        fixtures.insert(name, (bytes.len(), digest));
    }
    ensure!(
        facts == expected,
        "correctness oracle fixture facts missing or inconsistent"
    );
    Ok(fixtures)
}

fn valid_summary(timing: &Value) -> bool {
    let [Some(min), Some(mean), Some(median), Some(max)] =
        ["min_ns", "mean_ns", "median_ns", "max_ns"].map(|key| timing[key].as_u64())
    else {
        return false;
    };
    (min..=max).contains(&mean) && (min..=max).contains(&median)
}

pub(super) fn cases<'a>(
    runner: &'a Value,
    fixtures: &Fixtures,
    opts: &RunOptions,
) -> Result<&'a [Value]> {
    ensure!(
        runner["schema"] == 1 && runner["kind"] == "adze-perf-runner",
        "wrong perf_runner case schema"
    );
    let cases = runner["cases"]
        .as_array()
        .context("missing perf_runner cases")?;
    let mut required = BTreeSet::new();
    for entry in MANIFEST
        .iter()
        .filter(|c| c.status == "measured" && c.surface != "cli_starter")
    {
        for fixture in fixtures.keys() {
            required.insert((entry.surface, fixture.as_str()));
        }
    }
    for case in cases {
        let surface = case["surface"].as_str().context("missing case surface")?;
        let fixture = case["fixture"].as_str().context("missing case fixture")?;
        ensure!(
            required.remove(&(surface, fixture)),
            "unexpected or duplicate case {surface}/{fixture}"
        );
        let (bytes, digest) = fixtures.get(fixture).context("unknown case fixture")?;
        let timing = &case["timing"];
        ensure!(
            case["fixture_bytes"] == *bytes
                && case["fixture_sha256"] == *digest
                && case["oracle"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                && timing["samples"] == opts.iterations
                && timing["warmup"] == opts.warmup
                && valid_summary(timing),
            "inconsistent case {surface}/{fixture}"
        );
    }
    ensure!(
        required.is_empty(),
        "missing perf_runner cases: {required:?}"
    );
    Ok(cases)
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
