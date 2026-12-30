//! Real generated runner and the public downstream entry points (#898).
use serde_json::{Value, json};
use std::{fs, ops::Range, path::Path, process::Command};

/// The first generated parser remains in place. Add a conflicted grammar
/// to the same starter and read it both as a Rust module and via adze parse.
pub(super) fn check(project: &Path) {
    let grammar = project.join("src/stream.rs");
    fs::write(&grammar, include_str!("../fixtures/stream_898.rs")).unwrap();
    let lib = project.join("src/lib.rs");
    let mut modules = fs::read_to_string(&lib).unwrap();
    modules.push_str("\npub mod stream;\n");
    fs::write(lib, modules).unwrap();
    fs::write(
        project.join("examples/check_stream.rs"),
        include_str!("../fixtures/check_stream_898.rs"),
    )
    .unwrap();

    // In order, including a clean parse on both sides of the failures.
    let cases = [
        ("7 + 2", "complete", None),
        ("7 +", "recovered", Some(3..3)),
        ("7 +\r\n  ", "recovered", Some(7..7)),
        ("7 + + 2", "recovered", Some(4..5)),
        ("7 +\r\n λ", "recovered", Some(6..8)),
        ("7 +\0", "recovered", Some(3..4)),
        // Valid syntax. Only the fallible i32 conversion fails.
        ("2147483648", "complete", None),
        ("7 + 2", "complete", None),
    ];
    let inputs: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(i, (source, _, _))| {
            let input = project.join(format!("expression λ {i}.txt"));
            fs::write(&input, source).unwrap();
            input
        })
        .collect();
    let output = Command::new(env!("CARGO"))
        .current_dir(project)
        .env("CARGO_TARGET_DIR", project.join("target"))
        .env("CARGO_BUILD_BUILD_DIR", project.join("target"))
        .args([
            "run",
            "--quiet",
            "--example",
            "check_stream",
            "--features",
            "adze/glr,adze/serialization,adze/runtime-e2e",
            "--",
        ])
        .args(&inputs)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "direct parse failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for ((source, outcome, span), input) in cases.into_iter().zip(inputs) {
        let direct: Value =
            serde_json::from_slice(&fs::read(input.with_extension("direct.json")).unwrap())
                .unwrap();
        let project_view = |mode| super::parse_projection(project, &grammar, &input, mode);
        let document = project_view("document-json");
        assert_eq!(
            document, direct,
            "CLI disagrees with parse_document on {source:?}"
        );
        assert_eq!(document["schema"], "adze.document.v1");
        assert_eq!(document["metadata"]["outcome"], outcome, "{source:?}");
        assert_eq!(
            document["metadata"]["error_count"],
            usize::from(span.is_some())
        );
        let root = &document["tree"]["root"];
        assert_eq!(root["kind"], "source_file");
        assert_eq!(root["range"]["start_byte"], 0);
        assert_eq!(root["range"]["end_byte"], source.len());
        assert_eq!(root["flags"]["has_error"], span.is_some());
        if let Some(span) = span {
            check_failure(&document, source, span);
        } else {
            assert_eq!(document["diagnostics"], json!([]));
        }
        for (mode, schema, field) in [
            ("tree-json", "adze.tree.v1", "tree"),
            ("diagnostics-json", "adze.diagnostics.v1", "diagnostics"),
        ] {
            let projection = project_view(mode);
            assert_eq!(projection["schema"], schema);
            assert_eq!(projection["document_schema"], "adze.document.v1");
            assert_eq!(projection[field], direct[field], "{mode} for {source:?}");
        }
        println!("streaming views agree for {source:?} ({outcome})");
    }
}

fn check_failure(document: &Value, source: &str, span: Range<usize>) {
    let mut todo = vec![&document["tree"]["root"]];
    let mut errors = Vec::new();
    while let Some(node) = todo.pop() {
        if node["flags"]["error"] == true {
            errors.push(node);
        }
        for edge in node["children"].as_array().unwrap() {
            todo.push(&edge["node"]);
        }
    }
    // Text that ends in a mistake also lacks its last number.
    let eof = span.is_empty();
    let (missing, unexpected): (Vec<&Value>, Vec<&Value>) = errors
        .iter()
        .copied()
        .partition(|node| node["flags"]["missing"] == true);
    assert_eq!(missing.len(), usize::from(span.end == source.len()));
    let error: &Value = match (eof, missing.as_slice(), unexpected.as_slice()) {
        (true, [error], []) | (false, _, [error]) => error,
        _ => panic!("one flagged node required for {source:?}: {errors:?}"),
    };
    let point = |index: usize| {
        let prefix = &source[..index];
        let row = prefix.matches('\n').count();
        let column = prefix.rsplit('\n').next().unwrap().len();
        json!({"row":row, "column":column})
    };
    let (start, end) = (point(span.start), point(span.end));
    assert_eq!(
        error["range"],
        json!({
            "start_byte": span.start, "end_byte": span.end, "start_point": start, "end_point": end
        })
    );
    let (found, message) = if eof {
        assert_eq!(span.start, source.len());
        ("end of input", "unexpected end of input".to_owned())
    } else {
        let found = &source[span.clone()];
        (found, format!("{found}; expected one of: number"))
    };
    assert_eq!(
        document["diagnostics"],
        json!([{
            "start_byte":span.start,"end_byte":span.end,"point_range":{"start":start,"end":end},
            "expected":["number"],"found":found,"message":message,"related_nodes":[error["id"]]
        }])
    );
}
