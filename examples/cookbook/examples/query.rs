//! Find whole CSV cells named `blue` and report their UTF-8 byte ranges.
//! The Stabilizing query subset needs `pure-rust` and `query`. The grammar
//! accepts identifier cells only. The sample row has hits at 0..4 and 13..17.
//! Run the two tests with
//! `cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features query --example query`.
//! Run from the checkout with
//! `cargo run --manifest-path examples/cookbook/Cargo.toml --features query --example query`.

use adze::document::ParseOutcome;
use adze_cookbook::csv;
use std::process::ExitCode;

// ANCHOR: captures
use adze::document::AdzeDocument;
use adze::query::compile_query_for_document;
use std::error::Error;
use std::ops::Range;

fn blue_cells(document: &AdzeDocument) -> Result<Vec<Range<usize>>, Box<dyn Error>> {
    let query = compile_query_for_document(r#"(Cell) @cell (#eq? @cell "blue")"#, document)?;
    let mut ranges = Vec::new();
    for hit in query.matches_document(document)? {
        for capture in hit.captures {
            let node = document
                .tree()
                .node(capture.node_id)
                .ok_or("missing cell")?;
            ranges.push(node.byte_range());
        }
    }
    Ok(ranges)
}
// ANCHOR_END: captures

fn run(source: &str) -> Result<(), Box<dyn Error>> {
    let document = csv::parse_document(source).map_err(|errors| {
        errors
            .first()
            .map(|error| error.display_with_source(source).to_string())
            .unwrap_or_else(|| "Could not parse the row".to_string())
    })?;
    if document.outcome() != ParseOutcome::Complete {
        return Err(document
            .diagnostics()
            .first()
            .map(|error| error.display_with_source(source).to_string())
            .unwrap_or_else(|| "Incomplete row".to_string())
            .into());
    }

    let ranges = blue_cells(&document)?;
    for range in &ranges {
        let text = document
            .source_slice(range.clone())
            .ok_or("invalid cell range")?;
        println!("{range:?} {text}");
    }
    println!("{} matches", ranges.len());
    Ok(())
}

fn main() -> ExitCode {
    let source = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "blue, green, blue".to_string());
    match run(&source) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookbook_document_query_selects_whole_cells_and_their_ranges() {
        let document = csv::parse_document("blue, green, blue").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        let row = document.ast::<csv::Row>().unwrap();
        assert_eq!(
            row.cells
                .iter()
                .map(|cell| cell.value.as_str())
                .collect::<Vec<_>>(),
            ["blue", "green", "blue"]
        );
        assert_eq!(blue_cells(&document).unwrap(), [0..4, 13..17]);
        let other = csv::parse_document("blueberry, red").unwrap();
        assert!(blue_cells(&other).unwrap().is_empty());
    }

    #[test]
    fn cookbook_document_query_reports_bad_input_before_matching() {
        let source = "blue, @";
        let document = csv::parse_document(source).unwrap();
        assert_ne!(document.outcome(), ParseOutcome::Complete);
        assert_eq!(document.diagnostics()[0].byte_span(), 6..7);
        let message = run(source).unwrap_err().to_string();
        assert!(message.contains("bytes 6..7"), "{message}");
        assert!(message.contains(source), "{message}");
    }
}
