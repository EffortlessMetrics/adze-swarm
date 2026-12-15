//! Exercise the sample binary against its native parse errors.

use adze_config_dsl::grammar;
use std::process::Command;
use unicode_width::UnicodeWidthStr;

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
fn grouped_excerpts_keep_lone_cr_on_the_same_document_line() {
    for (separator, context, position) in [
        ("\r", r"retries=3;\rtargets=[api];", "1:26"),
        ("\r\t", r"retries=3;\r\ttargets=[api];", "1:27"),
        ("\r\n", "targets=[api];", "2:15"),
        ("\n", "targets=[api];", "2:15"),
    ] {
        let prefix = format!("retries=3;{separator}targets=[api];");
        let source = format!("{prefix}backoff=7;\r\n");
        let stderr = reject(&source);
        let mut lines = stderr.lines();
        let start = prefix.len();
        let end = start + "backoff=7;".len();
        let heading = lines.next().expect("grouped diagnostic");
        assert!(
            heading.ends_with(&format!("at {position} (bytes {start}..{end})")),
            "{stderr:?}"
        );
        assert_eq!(
            lines.next().expect("source line"),
            format!("{context}backoff=7;")
        );
        assert_eq!(
            lines.next().expect("marker"),
            format!("{}^^^^^^^^^^", " ".repeat(context.width()))
        );
        assert_eq!(lines.next(), None);
    }
}

#[test]
fn combining_marks_use_the_previous_cell_but_eof_uses_the_insertion_point() {
    for separator in ["", "\r", "\r\n"] {
        let prefix = format!("retries=3;targets=[api];{separator}");
        for suffix in ["\u{301}", "\u{301}\u{300}", "timeout="] {
            let stderr = reject(&format!("{prefix}{suffix}"));
            let mut lines = stderr.lines();
            let heading = lines.next().expect("diagnostic");
            let excerpt = lines.next().expect("source line");
            let marker = lines.next().expect("marker");
            let column = if suffix == "timeout=" {
                assert!(heading.contains("unexpected end of input"), "{stderr:?}");
                excerpt.width()
            } else {
                assert!(excerpt.ends_with(suffix), "{stderr:?}");
                excerpt.width().saturating_sub(1)
            };
            assert_eq!(marker, format!("{}^", " ".repeat(column)), "{stderr:?}");
        }
    }
}

#[test]
fn lone_cr_cannot_bypass_the_conversion_excerpt_limit() {
    let padding = " ".repeat(4096);
    for (source, range) in [
        (
            format!("{padding}\rretries=65536;targets=[api];"),
            "4105..4110",
        ),
        (format!("retries=65536;targets=[api];\r{padding}"), "8..13"),
    ] {
        let stderr = reject(&source);
        assert!(stderr.len() < 600, "{} bytes on stderr", stderr.len());
        let mut lines = stderr.lines();
        let heading = lines.next().expect("conversion diagnostic");
        assert!(
            heading.contains("leaf conversion failed") && heading.contains(range),
            "{stderr}"
        );
        let excerpt = lines.next().expect("source line");
        assert!(
            excerpt.contains(r"\r") && excerpt.contains('…'),
            "{stderr:?}"
        );
        let prefix = excerpt.split_once("65536").expect("visible operand").0;
        assert_eq!(
            lines.next().expect("marker"),
            format!("{}^^^^^", " ".repeat(prefix.width()))
        );
        assert!(stderr.contains("rerun adze-config-dsl"), "{stderr}");
    }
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

#[test]
fn long_values_and_punctuation_get_bounded_context_and_the_next_setting() {
    let prefix = "retries=3;targets=[api];";
    for bad in [
        format!("backoff={};", "7".repeat(2048)),
        format!("{};", "?".repeat(1024)),
        format!("{};", "🤔".repeat(512)),
    ] {
        let next = prefix.len() + bad.len();
        let source = format!("{prefix}{bad}delay=9;");
        let total = grammar::parse(&source).expect_err("bad settings").len();
        let stderr = reject(&source);
        assert!(stderr.len() < 1600, "{} bytes on stderr", stderr.len());
        assert!(
            stderr.contains(&format!("{total} parser diagnostics")),
            "{stderr}"
        );
        assert!(stderr.contains("rerun adze-config-dsl"), "{stderr}");
        assert!(stderr.contains(&format!("(bytes 24..{next})")), "{stderr}");
        assert!(
            stderr.contains(&format!("(bytes {next}..{})", source.len())),
            "{stderr}"
        );
        assert!(stderr.contains("\"delay=9;\""), "{stderr}");
        assert!(stderr.contains("…"), "{stderr}");
        assert!(
            stderr.lines().all(|line| line.chars().count() < 160),
            "{stderr}"
        );
    }
}

#[test]
fn many_independent_errors_keep_first_last_and_the_omitted_count() {
    let source = format!("retries=3;targets=[api];{}delay=9;", ";".repeat(256));
    let errors = grammar::parse(&source).expect_err("unexpected delimiters");
    let stderr = reject(&source);
    assert!(stderr.len() < 2200, "{} bytes on stderr", stderr.len());
    assert!(stderr.contains("(bytes 24..25)"), "{stderr}");
    assert!(stderr.contains("\"delay=9;\""), "{stderr}");
    assert!(stderr.contains("(bytes 280..288)"), "{stderr}");
    let shown = stderr
        .lines()
        .filter(|line| line.contains("(bytes "))
        .count();
    // The last excerpt accounts for all eight characters of delay=9;.
    let omitted = errors.len() - (shown - 1) - 8;
    assert!(omitted > 0);
    assert!(
        stderr.contains(&format!("{omitted} diagnostics omitted")),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("{} parser diagnostics", errors.len())),
        "{stderr}"
    );
}

#[test]
fn a_long_single_conversion_or_eof_error_keeps_its_cause_and_range() {
    for (value, reason, range) in [
        (
            format!("{};", "9".repeat(2048)),
            "leaf conversion failed",
            "32..2080",
        ),
        ("0".repeat(2048), "unexpected end of input", "2080..2080"),
    ] {
        let source = format!("retries=3;targets=[api];timeout={value}");
        let stderr = reject(&source);
        assert!(stderr.len() < 600, "{} bytes on stderr", stderr.len());
        assert!(
            stderr.contains(reason) && stderr.contains(range),
            "{stderr}"
        );
        assert!(
            stderr.contains('^') && stderr.contains("rerun adze-config-dsl"),
            "{stderr}"
        );
    }
}

#[test]
fn wide_and_combining_characters_align_with_the_following_setting() {
    for part in ["日", "🤔", "a\u{301}"] {
        for count in [8, 256] {
            let bad = format!("{};", part.repeat(count));
            let source = format!("retries=3;targets=[api];{bad}delay=9;");
            let stderr = reject(&source);
            let lines: Vec<_> = stderr.lines().collect();
            let next = lines
                .iter()
                .position(|line| line.starts_with("unexpected input \"delay=9;\""))
                .expect("following setting");
            let prefix = lines[next + 1]
                .split_once("delay=9;")
                .expect("setting visible")
                .0;
            assert_eq!(lines[next + 2].find('^'), Some(prefix.width()), "{stderr}");
            let count = bad.chars().count();
            assert!(
                lines[0].contains(&format!(
                    "({count} characters), expected end of input or timeout"
                )),
                "{stderr}"
            );
            assert!(lines[1].contains(part), "{stderr}");
            if !lines[1].contains('…') {
                assert_eq!(lines[2].trim().len(), bad.width(), "{stderr}");
            }
        }
    }
}

#[test]
fn control_characters_are_visible_without_changing_the_terminal() {
    for bad in ["\u{202e}", "\u{1b}", "x\u{2066}y"] {
        let source = format!("retries=3;targets=[api];{bad}");
        let stderr = reject(&source);
        assert!(
            !stderr
                .chars()
                .any(|ch| matches!(ch, '\u{202e}' | '\u{1b}' | '\u{2066}')),
            "{stderr:?}"
        );
        assert!(stderr.contains("\\u{"), "{stderr:?}");
    }
}

#[test]
fn clipped_preview_keeps_whole_escapes_and_the_singleton_marker() {
    let source = format!("retries=3;targets=[api];{};\t;", "\u{202e}".repeat(12));
    let stderr = reject(&source);
    let mut lines = stderr.lines();
    let header = lines.next().expect("escaped preview");
    assert!(
        header.starts_with(&format!(
            "unexpected input \"{}…\" (13 characters), expected end of input or timeout",
            "\\u{202e}".repeat(4)
        )),
        "{stderr:?}"
    );
    let excerpt = lines.nth(3).expect("later singleton excerpt");
    assert!(excerpt.ends_with(";\\t;"), "{stderr:?}");
    assert_eq!(
        lines.next().expect("marker").find('^'),
        Some(excerpt.width() - 1),
        "{stderr:?}"
    );
}
