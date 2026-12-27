//! Validation of evidence supplied to an otherwise possibly incomplete packet.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use super::{Receipt, git_output, git_show_bytes, sha256_hex};

/// Keep duplicate counters visible at the JSON boundary. A normal Value
/// would silently replace the first `failed` count with the second.
pub(super) fn read_counts<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Value, D::Error> {
    struct Counts;
    impl<'de> serde::de::Visitor<'de> for Counts {
        type Value = Value;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an unsigned executed_counts integer or object")
        }

        fn visit_u64<E>(self, n: u64) -> Result<Value, E> {
            Ok(Value::from(n))
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
            let mut fields = serde_json::Map::new();
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                if fields.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate executed_counts key"));
                }
            }
            Ok(Value::Object(fields))
        }
    }
    deserializer.deserialize_any(Counts)
}

/// A count may come from more than one counter, but they must agree.
fn record(slot: &mut Option<u64>, count: u64) -> Result<()> {
    ensure!(
        slot.replace(count).is_none_or(|prior| prior == count),
        "contradictory test counts"
    );
    Ok(())
}

/// Successful runs have equal passed and executed counts. A total may also
/// include non-executed cases, so never take it as a second success counter.
pub(super) fn successful_tests(counts: &Value) -> Result<u64> {
    if let Some(count) = counts.as_u64() {
        return Ok(count);
    }
    let fields = counts
        .as_object()
        .context("expected an unsigned count or count object")?;
    let mut executed = None;
    let mut total = None;
    let mut selected = None;
    let mut ignored = None;
    let mut excluded = 0u64;
    for (field, value) in fields {
        let n = value
            .as_u64()
            .with_context(|| format!("{field} must be a nonnegative integer"))?;
        match field.to_ascii_lowercase().as_str() {
            "failed" | "failure" | "failures" | "failed_count" | "tests_failed" | "errors" => {
                ensure!(n == 0, "reports {n} failed test(s)");
            }
            "passed" | "passed_count" | "tests_passed" | "executed" | "executed_count"
            | "tests_executed" | "total_executed" | "run" | "ran" | "count" => {
                record(&mut executed, n)?;
            }
            "total" => record(&mut total, n)?,
            "selected" => record(&mut selected, n)?,
            "ignored" => record(&mut ignored, n)?,
            "skipped" | "filtered_out" | "measured" => {
                excluded = excluded.checked_add(n).context("excluded count overflow")?;
            }
            _ => bail!("unknown test count {field:?}"),
        }
    }
    let ignored = ignored.unwrap_or(0);
    let excluded = excluded
        .checked_add(ignored)
        .context("excluded count overflow")?;
    if let Some(total) = total {
        record(
            &mut executed,
            total
                .checked_sub(excluded)
                .context("excluded count exceeds total")?,
        )?;
    }
    if let Some(selected) = selected {
        // Same accounting as executed_proof::Counts. Selection alone
        // cannot establish that any test reached execution.
        ensure!(
            executed.and_then(|n| n.checked_add(ignored)) == Some(selected),
            "selected must equal executed plus ignored"
        );
    }
    Ok(executed.unwrap_or(0))
}

/// A URL must actually identify a resource. This is an offline structural
/// check and makes no statement about remote contents or accessibility.
pub(super) fn is_location(url: &str) -> bool {
    let Some((_, resource)) = url.split_once("://") else {
        return false;
    };
    let Some((host, path)) = resource.split_once('/') else {
        return false;
    };
    let host = if let Some((name, port)) = host.rsplit_once(':') {
        if port.parse::<u16>().is_err() {
            return false;
        }
        name
    } else {
        host
    };
    !url.chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        && path.split(['?', '#']).next().is_some_and(|path| {
            path.trim_matches('/')
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."))
        })
}

/// Local evidence may be staged alongside the packet after the candidate
/// was frozen. Pin the Git blob, so checkout line endings have no effect.
pub(super) fn bind_artifact(root: &Path, receipt: &mut Receipt) -> Result<Option<Vec<u8>>> {
    let path = receipt.artifact.trim();
    if let Some(digest) = &receipt.artifact_sha256 {
        ensure!(
            digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid artifact SHA-256"
        );
    }
    if is_location(path) {
        return Ok(None);
    }
    let bytes = tracked_bytes(root, path)?;
    let digest = sha256_hex(&bytes);
    if let Some(expected) = &receipt.artifact_sha256 {
        ensure!(
            expected.eq_ignore_ascii_case(&digest),
            "artifact SHA-256 mismatch"
        );
    }
    receipt.artifact_sha256 = Some(digest);
    Ok(Some(bytes))
}

/// Read the same staged bytes for the receipt and its companion reports.
pub(super) fn tracked_bytes(root: &Path, path: &str) -> Result<Vec<u8>> {
    let file = root.join(path).symlink_metadata()?;
    ensure!(
        file.is_file() && file.len() > 0,
        "expected a nonempty regular file"
    );
    let literal = format!(":(literal){path}");
    git_output(root, &["diff", "--quiet", "--no-ext-diff", "--", &literal])
        .context("artifact has unstaged changes")?;
    let bytes = git_show_bytes(root, "", path).context("artifact must be tracked by Git")?;
    ensure!(!bytes.is_empty(), "empty artifact");
    Ok(bytes)
}
