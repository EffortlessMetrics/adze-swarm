//! Text beside the default selected tree. The admitted runner document
//! already owns the outcome, error total, diagnostic order and positions.
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::io::Write;

#[derive(Deserialize)]
struct Metadata<'a> {
    outcome: &'a str,
    error_count: u64,
}

#[derive(Deserialize)]
struct Point {
    row: u64,
    column: u64,
}

impl std::fmt::Display for Point {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // One-based lines and byte columns. Widen before adding one.
        write!(
            f,
            "{}:{}",
            u128::from(self.row) + 1,
            u128::from(self.column) + 1
        )
    }
}

#[derive(Deserialize)]
struct Positions {
    start: Point,
    end: Point,
}

#[derive(Deserialize)]
struct Diagnostic<'a> {
    start_byte: u64,
    end_byte: u64,
    point_range: Positions,
    found: Option<&'a str>,
    #[serde(borrow)]
    expected: Vec<&'a str>,
    message: &'a str,
}

impl std::fmt::Display for Diagnostic<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "  bytes {}..{} ({} to {})",
            self.start_byte, self.end_byte, self.point_range.start, self.point_range.end
        )?;
        // Token text can contain line breaks, NUL or terminal controls.
        // Use quoted facts, never a second parse of the rendered message.
        if let Some(found) = self.found {
            write!(f, "  found {found:?}")?;
        }
        if !self.expected.is_empty() {
            write!(f, "  expected {:?}", self.expected)?;
        }
        if self.found.is_none() && self.expected.is_empty() {
            write!(f, "  {:?}", self.message)?;
        }
        Ok(())
    }
}

pub(super) fn write_tree_diagnostics(document: &Value, mut output: impl Write) -> Result<()> {
    let Metadata {
        outcome,
        error_count,
    } = Metadata::deserialize(
        document
            .get("metadata")
            .context("missing document metadata")?,
    )?;
    let diagnostics = document
        .get("diagnostics")
        .and_then(Value::as_array)
        .context("missing document diagnostics")?;
    let count = diagnostics.len();
    if outcome == "complete" && error_count == 0 && count == 0 {
        return Ok(());
    }

    // A parser can report more errors than the number of retained diagnostics.
    // The tree remains usable if the reader of stderr has gone away.
    // Continue decoding every admitted fact even after a write fails.
    let _ = writeln!(
        output,
        "Parse {outcome}, {error_count} error{}, {count} diagnostic{}",
        if error_count == 1 { "" } else { "s" },
        if count == 1 { "" } else { "s" }
    );
    for raw in diagnostics {
        let d = Diagnostic::deserialize(raw)?;
        let _ = writeln!(output, "{d}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Disconnected;

    impl Write for Disconnected {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn disconnected_stderr_does_not_block_the_tree_or_hide_malformed_data() {
        let mut document = json!({
            "metadata": {"outcome":"failed", "error_count":1},
            "diagnostics":[{
                "start_byte":3, "end_byte":3,
                "point_range":{"start":{"row":0,"column":3},"end":{"row":0,"column":3}},
                "found":null, "expected":["number"], "message":"missing number"
            }]
        });
        write_tree_diagnostics(&document, Disconnected).unwrap();
        document["diagnostics"][0]["start_byte"] = Value::Null;
        assert!(write_tree_diagnostics(&document, Disconnected).is_err());
    }
}
