//! Advisory browser example using the generated arithmetic grammar.
//!
//! The tree view reads the versioned document projection. All diagnostics
//! and numeric conversions come from the same Rust parser used on the host.
//!
//! ```
//! use adze_wasm_demo::parse_arithmetic_document;
//! let document = parse_arithmetic_document("8 - 3 * 2")?;
//! assert!(document.contains("adze.document.v1"));
//! let message = parse_arithmetic_document("8 + 3").unwrap_err();
//! assert!(message.contains("bytes 2..3"));
//! # Ok::<(), String>(())
//! ```

use adze::document::ParseOutcome;
use adze_example::arithmetic::grammar::{self, Expression};
use wasm_bindgen::prelude::*;

/// This limit bounds work and tree depth on the browser's main thread.
/// It applies only to this example, including its direct JS entry points.
const MAX_BYTES: usize = 128;

/// Forward Rust panics to the browser console when the hook is enabled.
#[cfg(feature = "console_error_panic_hook")]
#[wasm_bindgen(start)]
pub fn wasm_demo_start() {
    console_error_panic_hook::set_once();
}

fn check_size(source: &str) -> Result<(), String> {
    if source.len() > MAX_BYTES {
        return Err(format!(
            "This demo accepts up to {MAX_BYTES} UTF-8 bytes. The input has {}.",
            source.len()
        ));
    }
    Ok(())
}

fn describe(errors: &[adze::errors::ParseError], source: &str) -> String {
    errors
        .first()
        .map(|error| error.display_with_source(source).to_string())
        .unwrap_or_else(|| "Could not parse the expression.".into())
}

/// Text preview of the generated typed value, retained for the original demo.
#[wasm_bindgen]
pub fn parse_arithmetic(source: &str) -> String {
    if let Err(message) = check_size(source) {
        return message;
    }
    match grammar::parse(source) {
        Ok(ast) => format!("Parse successful! {ast:?}"),
        Err(errors) => describe(&errors, source),
    }
}

/// Parse once and return the existing `adze.document.v1` projection.
///
/// A syntax tree alone does not establish that a digit sequence fits in
/// `i32`. Require a complete parse and successful typed extraction before
/// showing a tree. On failure the JS caller receives the source diagnostic.
#[wasm_bindgen]
pub fn parse_arithmetic_document(source: &str) -> Result<String, String> {
    check_size(source)?;
    let document = grammar::parse_document(source).map_err(|errors| describe(&errors, source))?;
    if document.outcome() != ParseOutcome::Complete {
        return Err(document
            .diagnostics()
            .first()
            .map(|diagnostic| diagnostic.display_with_source(source).to_string())
            .unwrap_or_else(|| "Incomplete expression.".into()));
    }
    document
        .ast::<Expression>()
        .map_err(|errors| describe(&errors, source))?;
    Ok(document.to_json_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn typed_preview_preserves_precedence_and_reports_the_bad_span() {
        assert_eq!(
            parse_arithmetic("8 - 3 * 2"),
            "Parse successful! Sub(Number(8), (), Mul(Number(3), (), Number(2)))"
        );
        let error = parse_arithmetic("8 + 3");
        assert!(error.contains("bytes 2..3"), "{error}");
        assert!(error.ends_with("8 + 3\n  ^"), "{error}");
    }

    fn parse(source: &str) -> Value {
        let json = parse_arithmetic_document(source).unwrap();
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema"], "adze.document.v1");
        assert_eq!(value["language"]["name"], "arithmetic");
        assert_eq!(value["metadata"]["outcome"], "complete");
        assert_eq!(value["source"]["byte_len"], source.len());
        assert_eq!(value["diagnostics"], serde_json::json!([]));
        assert_eq!(value["tree"]["root"]["kind"], "source_file");
        value
    }

    #[test]
    fn document_preserves_operators_and_half_open_byte_ranges() {
        for (source, nested_kind, nested_start, nested_end) in [
            ("8 - 3 * 2", "Expression_Mul", 4, 9),
            ("8 - 3 - 1", "Expression_Sub", 0, 5),
        ] {
            let document = parse(source);
            let root = &document["tree"]["root"];
            let sub = &root["children"][0]["node"]["children"][0]["node"];
            assert_eq!(sub["kind"], "Expression_Sub");
            assert_eq!(sub["range"]["start_byte"], 0);
            assert_eq!(sub["range"]["end_byte"], 9);
            let index = if nested_start == 0 { 0 } else { 4 };
            let nested = &sub["children"][index]["node"]["children"][0]["node"];
            assert_eq!(nested["kind"], nested_kind);
            assert_eq!(nested["range"]["start_byte"], nested_start);
            assert_eq!(nested["range"]["end_byte"], nested_end);
        }
    }

    #[test]
    fn an_incomplete_or_recovered_document_is_never_a_success() {
        for (source, span) in [
            ("", "bytes 0..0"),
            ("1 -", "bytes 3..3"),
            ("1 + 2", "bytes 2..3"),
            ("2 💡 2", "bytes 2..6"),
        ] {
            let error = parse_arithmetic_document(source).unwrap_err();
            assert!(error.contains(span), "{error}");
            assert!(grammar::parse(source).is_err());
        }
    }

    #[test]
    fn typed_overflow_rejects_an_otherwise_complete_document() {
        let source = "2147483648";
        let document = grammar::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let message = parse_arithmetic_document(source).unwrap_err();
        assert!(message.contains("number too large"), "{message}");
        assert!(message.contains("bytes 0..10"), "{message}");
        assert_eq!(message, parse_arithmetic(source));
        parse("2147483647");
    }

    #[test]
    fn the_demo_bounds_bytes_without_truncating_input() {
        let source = "1*".repeat(63) + "12";
        assert_eq!(source.len(), MAX_BYTES);
        assert!(parse_arithmetic_document(&source).is_ok());
        for long in [source + "0", "💡".repeat(33)] {
            let error = parse_arithmetic_document(&long).unwrap_err();
            assert!(error.contains("128 UTF-8 bytes"), "{error}");
            assert_eq!(parse_arithmetic(&long), error);
        }
    }
}
