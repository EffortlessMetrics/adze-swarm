//! Compile the embedded producer and check its wire contract through both native CLI parents.
#[path = "../../src/runner_payload.rs"]
mod runner_payload;

use serde_json::{Value, json};

// Use the raw CLI harness on both platforms. A successful JSON decode
// alone cannot establish that different readers see the same fields.
#[test]
fn test_positional_header_cannot_replace_the_versioned_object() {
    let bytes = super::payload();
    let positional = json!([
        "adze.static-runner",
        2,
        "document-json",
        "output",
        bytes.len()
    ]);
    super::reject_raw_with_reason(
        &super::join_raw(&serde_json::to_vec(&positional).unwrap(), &bytes),
        "typed JSON object",
    );
}

fn reject_duplicate(mode: &str, original: &str, repeated: &str) {
    let raw = String::from_utf8(super::payload()).unwrap();
    let bytes = raw.replacen(original, repeated, 1);
    assert_ne!(raw, bytes);
    let output = super::run_raw(mode, &super::valid_frame(bytes.as_bytes()), b"", 0);
    assert!(!output.status.success(), "{mode} admitted {bytes}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("duplicate JSON member in runner output"),
        "{output:?}"
    );
}

#[test]
fn test_conflicting_duplicate_outcome_is_rejected_before_forwarding() {
    reject_duplicate(
        "document-json",
        r#""outcome":"complete""#,
        r#""outcome":"failed","outcome":"complete""#,
    );
}

#[test]
fn test_escaped_duplicate_node_field_is_rejected_before_rendering() {
    reject_duplicate(
        "tree",
        r#""kind":"source_file""#,
        r#""k\u0069nd":"other","kind":"source_file""#,
    );
}

#[test]
fn test_identical_duplicate_schema_is_still_ambiguous() {
    reject_duplicate(
        "json",
        r#""schema":"adze.document.v1""#,
        r#""schema":"adze.document.v1","schema":"adze.document.v1""#,
    );
}

fn frame(
    document: &str,
    operation: &str,
    limit: usize,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    runner_payload::frame(document, operation, "adze.static-runner", 2, limit)
}

fn payload(bytes: &[u8], operation: &str) -> Vec<u8> {
    let lf = bytes.iter().position(|&byte| byte == b'\n').unwrap();
    let header: Value = serde_json::from_slice(&bytes[..lf]).unwrap();
    let payload = &bytes[lf + 1..];
    assert_eq!(
        header,
        json!({
            "protocol": "adze.static-runner",
            "version": 2,
            "operation": operation,
            "terminal": "output",
            "payload_bytes": payload.len(),
        })
    );
    assert!(payload.ends_with(b"\n") && !payload.ends_with(b"\n\n"));
    payload.to_vec()
}

#[test]
fn generated_payload_preserves_pretty_bytes_and_counts_header_in_limit() {
    let document = json!({
        "schema": "adze.document.v1",
        "language": {"name": "arith λ \\\"\\\n{}[],:"},
        "source": {"byte_len": 17},
        "metadata": {"outcome": "recovered", "incremental_used": false},
        "diagnostics": [{"found": "},[\"\\", "expected": ["\u{0}", ":", "é"]}],
        "ambiguities": [],
        "tree": {"root": {"text": "🙂\t", "children": [{}, [], [null, -19, true, 0.5]]}},
    });
    let compact = serde_json::to_string(&document).unwrap();
    for (operation, schema, field) in [
        ("document-json", "adze.document.v1", ""),
        ("tree-json", "adze.tree.v1", "tree"),
        ("diagnostics-json", "adze.diagnostics.v1", "diagnostics"),
        ("ambiguity-json", "adze.ambiguity.v1", "ambiguities"),
    ] {
        let expected = if field.is_empty() {
            document.clone()
        } else {
            json!({
                "schema": schema,
                "document_schema": document["schema"],
                "language": document["language"],
                (field): document[field],
            })
        };
        let mut pretty = serde_json::to_vec_pretty(&expected).unwrap();
        pretty.push(b'\n');
        let bytes = frame(&compact, operation, usize::MAX).unwrap();
        assert_eq!(payload(&bytes, operation), pretty, "{operation}");
        assert_eq!(frame(&compact, operation, bytes.len()).unwrap(), bytes);
        let limit = bytes.len() - 1;
        let denied = frame(&compact, operation, limit).unwrap_err().to_string();
        assert!(denied.contains(&format!("{operation} requires {} bytes", bytes.len())));
        assert!(denied.contains(&format!("stdout limit is {limit} bytes")));
        assert!(frame(&compact, operation, 0).is_err());
    }
}

#[test]
fn generated_payload_handles_deep_json_and_declines_excessive_indentation() {
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(check_deep_projections)
        .unwrap()
        .join()
        .unwrap();
}

fn check_deep_projections() {
    let document = |depth| {
        format!(
            r#"{{"schema":"adze.document.v1","language":{{"name":"deep"}},"diagnostics":[],"ambiguities":[],"tree":{{"root":{}0{}}}}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        )
    };
    // Greater than serde_json's recursive Value limit, within the frame budget.
    let nested = document(256);
    let deep = document(2048);
    for operation in ["document-json", "tree-json"] {
        let bytes = frame(&nested, operation, 1 << 20).unwrap();
        let body = payload(&bytes, operation);
        let _: &serde_json::value::RawValue = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body.iter().filter(|&&b| b == b'[').count(),
            if operation == "document-json" {
                258
            } else {
                256
            }
        );
        // Just 4 KiB of brackets would expand to over 8 MiB of indentation.
        let error = frame(&deep, operation, 1 << 20).unwrap_err();
        assert!(error.to_string().contains("--output diagnostics-json"));
    }
    for operation in ["diagnostics-json", "ambiguity-json"] {
        let small = frame(&deep, operation, 512).unwrap();
        assert_eq!(small, frame(&nested, operation, 512).unwrap());
    }
}

#[test]
fn generated_payload_rejects_unknown_operations_and_missing_projection_fields() {
    assert!(frame("}", "document-json", 512).is_err());
    assert!(frame("{}", "tree", 512).is_err());
    assert!(frame("{}", "diagnostics-json", 512).is_err());
}
