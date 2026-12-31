//! Show the line of Rust source that a grammar error points at.

use crate::ToolError;
use std::path::Path;

/// The longest source line, in characters, that is worth repeating.
const MAX_LINE: usize = 200;

/// Render one source line with a marker below the reported characters.
///
/// `line` counts from one, `column` counts characters from zero. The marker
/// covers `width` characters, but at least one and never past the line. A
/// missing, empty or very long line gives `None`.
#[must_use]
pub fn line_excerpt(source: &str, line: usize, column: usize, width: usize) -> Option<String> {
    // syn strips a leading BOM without counting it as a column.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let text = source.lines().nth(line.checked_sub(1)?)?.trim_end();
    let length = text.chars().count();
    if length == 0 || length > MAX_LINE || column > length {
        return None;
    }
    let mut shown = String::new();
    let mut indent = 0;
    let mut marked = 0;
    for (index, ch) in text.chars().enumerate() {
        let before = shown.chars().count();
        match ch {
            '\t' => shown.push_str("    "),
            // Keep terminal and bidirectional controls visible and harmless.
            ch if ch.is_control()
                || matches!(ch, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
            {
                shown.extend(ch.escape_debug());
            }
            ch => shown.push(ch),
        }
        let cells = shown.chars().count() - before;
        if index < column {
            indent += cells;
        } else if index - column < width {
            marked += cells;
        }
    }
    let number = line.to_string();
    let gutter = " ".repeat(number.len());
    let padding = " ".repeat(indent);
    let marker = "^".repeat(marked.max(1));
    Some(format!("{number} | {shown}\n{gutter} | {padding}{marker}"))
}

/// Render the line that a located syntax error points at in `source`.
#[must_use]
pub fn syntax_error_excerpt(source: &str, error: &syn::Error) -> Option<String> {
    let (start, end) = (error.span().start(), error.span().end());
    let width = if end.line > start.line {
        usize::MAX
    } else {
        end.column.saturating_sub(start.column)
    };
    line_excerpt(source, start.line, start.column, width)
}

/// Find the source line for an error of a file-backed build. Its message
/// starts with the file and the position of its own span.
pub(crate) fn build_error_excerpt(error: &anyhow::Error) -> Option<String> {
    let located = error
        .downcast_ref::<syn::Error>()
        .or_else(|| match error.downcast_ref() {
            Some(ToolError::SynError { syn_error }) => Some(syn_error),
            _ => None,
        })?;
    located_excerpt(located)
}

/// The source line of an error whose message starts with its file and position.
pub(crate) fn located_excerpt(located: &syn::Error) -> Option<String> {
    let start = located.span().start();
    let message = located.to_string();
    let position = format!(":{}:{}: ", start.line, start.column + 1);
    let (file, _) = message.split_once(&position)?;
    let source = std::fs::read_to_string(Path::new(file)).ok()?;
    syntax_error_excerpt(&source, located)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_the_reported_characters() {
        let source = "\u{feff}first\n\tλ: Missing,\r\n";
        assert_eq!(
            line_excerpt(source, 2, 4, 7).as_deref(),
            Some("2 |     λ: Missing,\n  |        ^^^^^^^")
        );
        // A position after the last character, and a span over several lines.
        assert_eq!(
            line_excerpt("ab", 1, 2, 0).as_deref(),
            Some("1 | ab\n  |   ^")
        );
        assert_eq!(
            line_excerpt("ab(\n)", 1, 1, usize::MAX).as_deref(),
            Some("1 | ab(\n  |  ^^")
        );
    }

    #[test]
    fn escapes_controls_and_skips_unusable_lines() {
        assert_eq!(
            line_excerpt("\u{202e}x", 1, 1, 1).as_deref(),
            Some("1 | \\u{202e}x\n  |         ^")
        );
        let long = "x".repeat(MAX_LINE + 1);
        for (source, line, column) in [
            ("", 1, 0),
            ("a", 0, 0),
            ("a", 2, 0),
            ("a", 1, 2),
            (&long, 1, 0),
        ] {
            assert_eq!(line_excerpt(source, line, column, 1), None, "{source:?}");
        }
    }
}
