//! Formatting helpers for parse diagnostics.

#[cfg(feature = "pure-rust")]
mod token_name;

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

/// Lists up to this length are shown whole.
const WHOLE_LIST: usize = 12;
/// Names shown of a longer list.
const SHORT_LIST: usize = 8;

/// The names in one line. A list that is too long to read starts with what is
/// most often missing, and ends with the number of names left out.
pub(crate) fn expected_list(expected: &[String]) -> String {
    let mut shown: Vec<&str> = expected.iter().map(String::as_str).collect();
    if shown.len() > WHOLE_LIST {
        shown.sort_by_key(|name| expected_rank(name));
        shown.truncate(SHORT_LIST);
    }
    // Keep ordinary names readable. Quote the entire list if a name could be
    // mistaken for a separator or disappear in the output.
    let quoted = shown.iter().any(|name| {
        name.is_empty()
            || name.trim() != *name
            || name.contains(',')
            || name.starts_with(':')
            || name.ends_with(':')
            || name.chars().any(char::is_control)
    });
    let mut list = if quoted {
        let names: Vec<_> = shown.iter().map(|name| format!("{name:?}")).collect();
        names.join(", ")
    } else {
        shown.join(", ")
    };
    let left_out = expected.len() - shown.len();
    if left_out > 0 {
        list.push_str(&format!(" and {left_out} more"));
    }
    list
}

/// What a reader most likely left out comes first: a closing bracket or a
/// separator, then a name or a value. Operators fit almost everywhere, and
/// hidden tokens and patterns say little.
fn expected_rank(name: &str) -> u8 {
    const VALUES: [&str; 4] = ["identifier", "number", "string", "literal"];
    match name {
        ")" | "]" | "}" | "end" | END_OF_INPUT => 0,
        "," | ";" | ":" | "=" => 1,
        _ if name.starts_with('_') || (name.len() > 2 && name.starts_with('/')) => 5,
        _ if VALUES.iter().any(|value| name.contains(value)) => 2,
        "(" | "[" | "{" => 3,
        _ if name.starts_with(char::is_alphabetic) => 3,
        _ => 4,
    }
}

/// How diagnostics name the place after the last byte.
pub(crate) const END_OF_INPUT: &str = "end of input";

#[cfg(feature = "pure-rust")]
pub(crate) fn diagnostic_symbol_name(raw_name: String) -> String {
    // Generated regex tokens are named by their pattern, wrapped in slashes
    // (with a leading `_` for hidden tokens). Common shapes have a plain name.
    // Every other pattern keeps the raw `/pattern/` rendering so unfamiliar
    // tokens stay precise.
    let pattern = raw_name
        .strip_prefix("_/")
        .or_else(|| raw_name.strip_prefix('/'))
        .and_then(|rest| rest.strip_suffix('/'));
    if let Some(pattern) = pattern {
        let pattern = written_pattern(pattern);
        return token_name::token_name(pattern)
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

/// The pattern without what the import of a `grammar.js` adds around it.
#[cfg(feature = "pure-rust")]
fn written_pattern(pattern: &str) -> &str {
    let Some(pattern) = pattern.strip_prefix("(?-U)") else {
        return pattern;
    };
    let Some(inner) = pattern
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return pattern;
    };
    // The parentheses must belong together, unlike those of `(a)|(b)`.
    let (mut depth, mut class, mut escaped) = (0_usize, false, false);
    for ch in inner.chars() {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' if !class => class = true,
            ']' => class = false,
            '(' if !class => depth += 1,
            ')' if !class => match depth.checked_sub(1) {
                Some(open) => depth = open,
                None => return pattern,
            },
            _ => {}
        }
    }
    if depth == 0 && !escaped && !inner.starts_with('?') {
        inner
    } else {
        pattern
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::{diagnostic_symbol_name, expected_list};

    fn list(names: &[&str]) -> String {
        expected_list(&names.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn a_long_list_starts_with_what_is_most_often_missing() {
        assert_eq!(list(&["+", "-", ")"]), "+, -, )");
        let twelve = ["+", "-", "*", "/", "%", "<", ">", "==", "if", "}", ")", "&"];
        assert_eq!(list(&twelve), twelve.join(", "));
        let mut long = twelve.to_vec();
        long.extend(["identifier", ";", "/[^x]+/", "_automatic_end"]);
        assert_eq!(list(&long), "}, ), ;, identifier, if, +, -, * and 8 more");
        // Names left out do not decide whether the others need quotes.
        long.push(" ");
        assert_eq!(list(&long), "}, ), ;, identifier, if, +, -, * and 9 more");
        long.push(",");
        assert!(list(&long).starts_with(r#""}", ")", ";", ",", "identifier""#));
    }

    #[test]
    fn an_imported_pattern_is_shown_as_it_was_written() {
        for (name, shown) in [
            (r"/(?-U)(\d+)/", "number"),
            (r"/(?-U)([^\n]+)/", r"/[^\n]+/"),
            (r"/(?-U)(a)|(b)/", "/(a)|(b)/"),
            (r"/(?-U)(a[)]b)/", "/a[)]b/"),
            (r"/(?-U)(\)a)/", r"/\)a/"),
            (r"/\r?\n/", "newline"),
        ] {
            assert_eq!(diagnostic_symbol_name(name.into()), shown, "{name}");
        }
    }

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
