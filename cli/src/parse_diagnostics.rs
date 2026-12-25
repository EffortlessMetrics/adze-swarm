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
    row: u32,
    column: u32,
}

impl std::fmt::Display for Point {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // One-based lines and byte columns. Widen before adding one.
        write!(
            f,
            "{}:{}",
            u64::from(self.row) + 1,
            u64::from(self.column) + 1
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
    writeln!(
        output,
        "Parse {outcome}, {error_count} error{}, {count} diagnostic{}",
        if error_count == 1 { "" } else { "s" },
        if count == 1 { "" } else { "s" }
    )?;
    for raw in diagnostics {
        let d = Diagnostic::deserialize(raw)?;
        write!(
            output,
            "  bytes {}..{} ({} to {})",
            d.start_byte, d.end_byte, d.point_range.start, d.point_range.end
        )?;
        // Token text can contain line breaks, NUL or terminal controls.
        // Use quoted facts, never a second parse of the rendered message.
        if let Some(found) = d.found {
            write!(output, "  found {found:?}")?;
        }
        if !d.expected.is_empty() {
            write!(output, "  expected {:?}", d.expected)?;
        }
        if d.found.is_none() && d.expected.is_empty() {
            write!(output, "  {:?}", d.message)?;
        }
        writeln!(output)?;
    }
    Ok(())
}
