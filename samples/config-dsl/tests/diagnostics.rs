//! Exercise the sample binary against its native parse errors.

use adze_config_dsl::grammar;
use std::process::Command;

fn reject(source: &str) -> String {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("bad.policy");
    std::fs::write(&path, source).expect("write policy");
    let output = Command::new(env!("CARGO_BIN_EXE_adze-config-dsl"))
        .arg(path)
        .output()
        .expect("run sample binary");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).expect("UTF-8 diagnostics")
}

#[test]
fn rejected_setting_gets_one_excerpt_and_its_full_range() {
    let source = "retries=3;targets=[api];backoff=7;";
    let stderr = reject(source);
    assert_eq!(
        stderr.lines().filter(|line| *line == source).count(),
        1,
        "{stderr}"
    );
    assert!(
        stderr.contains("unexpected input \"backoff=7;\""),
        "{stderr}"
    );
    assert!(stderr.contains("10 characters"), "{stderr}");
    assert!(
        stderr.contains("expected end of input or timeout"),
        "{stderr}"
    );
    assert!(stderr.contains("1:25 (bytes 24..34)"), "{stderr}");
    assert_eq!(
        stderr.lines().last(),
        Some("                        ^^^^^^^^^^")
    );
}

#[test]
fn adjacent_settings_and_later_syntax_errors_remain_separate() {
    let source = "retries=3;targets=[api];backoff=7;delay=9;timeout=;";
    let stderr = reject(source);
    let mut headers = stderr.lines().filter(|line| line.contains("(bytes "));
    let first = headers.next().expect("backoff diagnostic");
    let second = headers.next().expect("delay diagnostic");
    assert!(
        first.contains("\"backoff=7;\"") && first.contains("24..34"),
        "{stderr}"
    );
    assert!(
        second.contains("\"delay=9;\"") && second.contains("34..42"),
        "{stderr}"
    );

    let errors = grammar::parse(source).expect_err("invalid policy");
    let tail: String = errors
        .iter()
        .filter(|error| error.start >= 42)
        .map(|error| format!("{}\n", error.display_with_source(source)))
        .collect();
    assert!(tail.contains("number"), "{tail}");
    assert!(stderr.ends_with(&tail), "{stderr}");
}

#[test]
fn grouped_offsets_are_bytes_and_underline_counts_characters() {
    let source = "# café λ\r\nretries=3;targets=[api];délai=5;";
    let stderr = reject(source);
    assert!(stderr.contains("\"délai=5;\""), "{stderr}");
    assert!(stderr.contains("8 characters"), "{stderr}");
    assert!(stderr.contains("2:25 (bytes 36..45)"), "{stderr}");
    assert_eq!(
        stderr.lines().last(),
        Some("                        ^^^^^^^^")
    );
}

#[test]
fn unrelated_failures_keep_the_native_diagnostics_in_order() {
    for source in [
        "retries=3;targets=[api][];",
        "retries=3;targets=[api,,bad,,];",
        "retries=3;targets=[api];x y",
        "retries=3;targets=[api];timeout=65536;",
        "retries=3;targets=[api];timeout=77",
        "",
    ] {
        let errors = grammar::parse(source).expect_err("invalid policy");
        assert!(!errors.is_empty());
        let native: String = errors
            .iter()
            .map(|error| format!("{}\n", error.display_with_source(source)))
            .collect();
        assert_eq!(reject(source), native, "{source:?}");
    }
}
