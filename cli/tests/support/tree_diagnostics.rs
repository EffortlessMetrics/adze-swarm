//! Default human view of the same edited starter used in the JSON test.
use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use std::path::Path;

pub(super) fn check(project: &Path, grammar: &Path, input: &Path, document: &Value) {
    let source = std::fs::read_to_string(input).unwrap();
    let output = cargo_bin_cmd!("adze")
        .current_dir(project)
        .env("CARGO_TARGET_DIR", project.join("target"))
        .env("CARGO_BUILD_BUILD_DIR", project.join("target"))
        .arg("parse")
        .arg(grammar)
        .arg(input)
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{err}");
    let tree = String::from_utf8(output.stdout).unwrap();
    assert!(
        tree.starts_with(&format!("source_file [0..{}]", source.len())),
        "{tree}"
    );
    assert!(!tree.contains("Parse "), "{tree}");

    // An uncached build can announce itself before the diagnostic report.
    let report: Vec<_> = err
        .lines()
        .skip_while(|line| !line.starts_with("Parse "))
        .collect();
    let diagnostics = document["diagnostics"].as_array().unwrap();
    assert_eq!(document["metadata"]["error_count"], diagnostics.len());
    if diagnostics.is_empty() {
        assert_eq!(document["metadata"]["outcome"], "complete");
        assert!(report.is_empty(), "{err}");
        return;
    }
    let status = document["metadata"]["outcome"].as_str().unwrap();
    let expected_summary = match source.as_str() {
        "1 + @" => {
            assert_eq!(status, "failed");
            assert_eq!(diagnostics.len(), 2);
            assert_eq!(diagnostics[1]["found"], "end of input");
            assert_eq!(diagnostics[1]["start_byte"], 5);
            "Parse failed, 2 errors, 2 diagnostics"
        }
        "7 +" | "7 +\r\n  " => "Parse recovered, 1 error, 1 diagnostic",
        _ => "Parse failed, 1 error, 1 diagnostic",
    };
    assert_eq!(report.len(), diagnostics.len() + 1, "{err}");
    assert_eq!(report[0], expected_summary);
    let location = |point: &Value| {
        format!(
            "{}:{}",
            point["row"].as_u64().unwrap() + 1,
            point["column"].as_u64().unwrap() + 1
        )
    };
    for (line, d) in report[1..].iter().zip(diagnostics) {
        assert_eq!(d["expected"], serde_json::json!(["number"]));
        let found = d["found"].as_str().unwrap();
        let points = &d["point_range"];
        assert_eq!(
            *line,
            format!(
                "  bytes {}..{} ({} to {})  found {found:?}  expected [\"number\"]",
                d["start_byte"],
                d["end_byte"],
                location(&points["start"]),
                location(&points["end"])
            ),
            "{source:?}"
        );
    }
    println!("tree diagnostics agree for {source:?} ({status})");
}
