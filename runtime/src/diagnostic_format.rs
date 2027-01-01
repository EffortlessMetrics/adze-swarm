//! Formatting helpers for parse diagnostics.

use std::fmt;
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

// Keep readable source text intact. Escape terminal and bidirectional controls
// in both the message (which may contain the bad token) and its excerpt.
fn append_visible(output: &mut String, text: &str) {
    for ch in text.chars() {
        if ch.is_control()
            || matches!(ch, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            output.extend(ch.escape_debug());
        } else {
            output.push(ch);
        }
    }
}

// Expand tabs in the excerpt itself so alignment is independent of the
// reader's tab settings. Each stop resets the width modulo eight.
fn append_source(line: &mut String, text: &str) {
    const TAB: usize = 8;
    let mut last_stop = 0;
    for (index, piece) in text.split('\t').enumerate() {
        if index != 0 {
            let spaces = TAB - line.get(last_stop..).unwrap_or_default().width() % TAB;
            line.extend(std::iter::repeat_n(' ', spaces));
            last_stop = line.len();
        }
        append_visible(line, piece);
    }
}

/// Render the first affected line using terminal cells. The caller's heading
/// retains its own byte offsets and line/column conventions.
pub(crate) fn write_with_source(
    f: &mut fmt::Formatter<'_>,
    heading: &str,
    source: &str,
    span: Range<usize>,
) -> fmt::Result {
    let mut line = String::new();
    append_visible(&mut line, heading);
    f.write_str(&line)?;
    if source.is_empty() {
        return Ok(());
    }
    line.clear();

    // A malformed parser span can begin/end inside a UTF-8 scalar. Widen only
    // the displayed token. An insertion point remains a single marker.
    let start = source.floor_char_boundary(span.start);
    let (before, after) = source.split_at_checked(start).unwrap_or_default();
    // Hide CR only when it belongs to a CRLF line ending. A lone CR
    // occupies a byte on this line and append_source renders it as `\r`.
    let before = if after.starts_with('\n') {
        before.strip_suffix('\r').unwrap_or(before)
    } else {
        before
    };
    let prefix = before.rsplit('\n').next().unwrap_or_default();
    let rest = match after.split_once('\n') {
        Some((line, _)) => line.strip_suffix('\r').unwrap_or(line),
        None => after,
    };
    let marked_bytes = if span.end > span.start {
        source
            .ceil_char_boundary(span.end)
            .saturating_sub(start)
            .min(rest.len())
    } else {
        0
    };
    let (marked, suffix) = rest.split_at_checked(marked_bytes).unwrap_or_default();

    // Unfinished input often ends in a line break, which leaves nothing on
    // the line of the insertion point. Show the last text before it too.
    if span.end <= span.start && after.is_empty() && prefix.trim().is_empty() {
        let last = before.trim_end().rsplit('\n').next().unwrap_or_default();
        if !last.is_empty() {
            append_source(&mut line, last);
            write!(f, "\n{line}")?;
            line.clear();
        }
    }

    append_source(&mut line, prefix);
    let mut indent = line.width();
    append_source(&mut line, marked);
    let end = line.width();
    if !marked.is_empty() && end == indent {
        // A combining mark can occupy the previous cell.
        indent = indent.saturating_sub(1);
    }
    append_source(&mut line, suffix);
    let marker = "^".repeat(end.saturating_sub(indent).max(1));
    // A runtime format width panics above u16::MAX, and one minified
    // line can be longer than that.
    let padding = " ".repeat(indent);
    write!(f, "\n{line}\n{padding}{marker}")
}

#[cfg(feature = "pure-rust")]
pub(crate) fn diagnostic_symbol_name(raw_name: String) -> String {
    // Generated regex tokens are named by their pattern, wrapped in slashes
    // (with a leading `_` for hidden tokens). Map the common exact patterns
    // to stable human-readable names; every other pattern keeps the raw
    // `/pattern/` rendering so unfamiliar tokens stay precise.
    let pattern = raw_name
        .strip_prefix("_/")
        .or_else(|| raw_name.strip_prefix('/'))
        .and_then(|rest| rest.strip_suffix('/'));
    if let Some(pattern) = pattern {
        // The generator puts this group in front of the patterns of an imported
        // grammar. It is not in the author's pattern.
        let pattern = pattern.strip_prefix("(?-U)").unwrap_or(pattern);
        return friendly_pattern_name(pattern)
            .map(str::to_string)
            .unwrap_or_else(|| format!("/{pattern}/"));
    }
    // The name of the token `'\0'` ends at its first byte. It marks the end of
    // the input in Tree-sitter grammars such as Go's.
    if raw_name.is_empty() {
        return "end of input".to_owned();
    }
    // A literal token can be named by its source form, `"+"`. The reader
    // wrote `+`.
    match raw_name
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(text) if !text.is_empty() => text.to_string(),
        _ => raw_name,
    }
}

/// Stable display name for an exact regex pattern, when one is unambiguous.
#[cfg(feature = "pure-rust")]
fn friendly_pattern_name(pattern: &str) -> Option<&'static str> {
    match pattern {
        r"\d+" | r"\d" | "[0-9]+" | "[0-9]" => Some("number"),
        "[a-zA-Z_][a-zA-Z0-9_]*"
        | "[a-zA-Z_][a-zA-Z0-9_]+"
        | "[a-z]+"
        | "[a-z_]+"
        | "[A-Za-z_][A-Za-z0-9_]*" => Some("identifier"),
        r#""([^"\\]|\\.)*""# | "'([^'\\\\]|\\\\.)*'" => Some("string"),
        r"\s+" | r"\s" => Some("whitespace"),
        _ => None,
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::diagnostic_symbol_name;

    #[test]
    fn test_diagnostic_symbol_name_when_digit_pattern_number() {
        assert_eq!(diagnostic_symbol_name(r"/\d+/".into()), "number");
        assert_eq!(diagnostic_symbol_name(r"/[0-9]+/".into()), "number");
        assert_eq!(diagnostic_symbol_name(r"_/\d+/".into()), "number");
    }

    #[test]
    fn test_diagnostic_symbol_name_when_identifier_pattern_identifier() {
        assert_eq!(
            diagnostic_symbol_name(r"/[a-zA-Z_][a-zA-Z0-9_]*/".into()),
            "identifier"
        );
        assert_eq!(diagnostic_symbol_name(r"/[a-z_]+/".into()), "identifier");
    }

    #[test]
    fn test_diagnostic_symbol_name_when_string_pattern_string() {
        assert_eq!(
            diagnostic_symbol_name(r#"/"([^"\\]|\\.)*"/"#.into()),
            "string"
        );
    }

    #[test]
    fn test_diagnostic_symbol_name_when_unknown_pattern_keeps_slashes() {
        assert_eq!(
            diagnostic_symbol_name(r"/[0-9a-f]+/".into()),
            r"/[0-9a-f]+/"
        );
        assert_eq!(
            diagnostic_symbol_name(r"_/[0-9a-f]+/".into()),
            r"/[0-9a-f]+/"
        );
    }

    #[test]
    fn test_diagnostic_symbol_name_when_imported_pattern_drops_prefix() {
        assert_eq!(
            diagnostic_symbol_name(r"/(?-U)[0-9a-f]+/".into()),
            "/[0-9a-f]+/"
        );
        assert_eq!(diagnostic_symbol_name(r"/(?-U)\d+/".into()), "number");
    }

    #[test]
    fn test_diagnostic_symbol_name_when_nul_token_end_of_input() {
        assert_eq!(diagnostic_symbol_name(String::new()), "end of input");
    }

    #[test]
    fn test_diagnostic_symbol_name_when_plain_name_unchanged() {
        assert_eq!(diagnostic_symbol_name("+".into()), "+");
        assert_eq!(diagnostic_symbol_name("end".into()), "end");
        assert_eq!(diagnostic_symbol_name("identifier".into()), "identifier");
    }
}

#[cfg(feature = "pure-rust")]
pub(crate) fn unexpected_token_message(found: String, expected: Vec<String>) -> String {
    if expected.is_empty() {
        found
    } else {
        format!("{found}; expected one of: {}", expected.join(", "))
    }
}
