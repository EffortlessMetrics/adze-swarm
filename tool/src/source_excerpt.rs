//! Show the line of Rust source that a grammar error points at.

use crate::ToolError;
use std::path::Path;

/// The longest source line, in characters, that is shown in full.
const MAX_LINE: usize = 200;
/// The characters shown of a longer line, and how many of them come first.
const CUT_LINE: usize = 120;
const CUT_BEFORE: usize = 40;

/// Render one source line with a marker below the reported characters.
///
/// `line` counts from one, `column` counts characters from zero. The marker
/// covers `width` characters, but at least one and never past the line. Of a
/// very long line only the part around `column` is shown, with `...` for the
/// rest. A missing or empty line gives `None`.
#[must_use]
pub fn line_excerpt(source: &str, line: usize, column: usize, width: usize) -> Option<String> {
    // syn strips a leading BOM without counting it as a column.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let text = source.lines().nth(line.checked_sub(1)?)?.trim_end();
    let length = text.chars().count();
    if length == 0 || column > length {
        return None;
    }
    let (first, last) = if length > MAX_LINE {
        let first = column
            .saturating_sub(CUT_BEFORE)
            .min(length.saturating_sub(CUT_LINE));
        (first, first + CUT_LINE)
    } else {
        (0, length)
    };
    let mut shown = String::new();
    if first > 0 {
        shown.push_str("...");
    }
    let mut indent = shown.len();
    let mut marked = 0;
    for (index, ch) in text.chars().enumerate().take(last).skip(first) {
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
    if last < length {
        shown.push_str("...");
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

/// Say where and why `source` is not valid Rust. Gives the one-based line and
/// column with the reason, and the source line.
#[must_use]
pub fn explain_syntax_error(source: &str, error: &syn::Error) -> (String, Option<String>) {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let reason = error.to_string();
    // An unexpected end of input can have a call-site span (1:1) instead of
    // the span of a token. Point behind the last text of the file.
    if error.span().source_text().is_none() && reason.contains("unexpected end of input") {
        let end = text.trim_end();
        let line = end.matches('\n').count() + 1;
        let column = end.rsplit('\n').next().unwrap_or_default().chars().count();
        return (
            format!("{line}:{}: {reason}", column + 1),
            line_excerpt(text, line, column, 1),
        );
    }
    let start = error.span().start();
    // The tokenizer reports an unmatched bracket or quote only by position.
    let found = (reason == "cannot parse string into token stream")
        .then(|| {
            let line = text.lines().nth(start.line.checked_sub(1)?)?;
            line.chars().nth(start.column)
        })
        .flatten();
    let reason = match found {
        Some(found @ ('(' | '[' | '{')) => {
            format!("this `{found}` has no matching closing bracket")
        }
        Some(found @ (')' | ']' | '}')) => {
            format!("this `{found}` does not match an open bracket")
        }
        Some('"' | '\'') => {
            format!("this quote starts a literal that is never closed ({reason})")
        }
        Some(found) => format!("cannot read Rust code from `{found}` on"),
        None => reason,
    };
    (
        format!("{}:{}: {reason}", start.line, start.column + 1),
        syntax_error_excerpt(text, error),
    )
}

/// Find the source line for an error of a file-backed build. Its message
/// starts with the file and the position of the mistake.
pub(crate) fn build_error_excerpt(error: &anyhow::Error, root_file: &Path) -> Option<String> {
    let located = error
        .downcast_ref::<syn::Error>()
        .or_else(|| match error.downcast_ref() {
            Some(ToolError::SynError { syn_error }) => Some(syn_error),
            _ => None,
        })?;
    located_excerpt(located).or_else(|| {
        // The end of the root file has a position but no span.
        let message = located.to_string();
        let position = message.strip_prefix(&format!("{}:", root_file.display()))?;
        let mut numbers = position.splitn(3, ':').map(str::parse::<usize>);
        let (line, column) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
        let source = std::fs::read_to_string(root_file).ok()?;
        line_excerpt(&source, line, column.checked_sub(1)?, 1)
    })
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
        for (source, line, column) in [("", 1, 0), ("a", 0, 0), ("a", 2, 0), ("a", 1, 2)] {
            assert_eq!(line_excerpt(source, line, column, 1), None, "{source:?}");
        }
    }

    #[test]
    fn cuts_a_long_line_around_the_reported_characters() {
        let full = "x".repeat(MAX_LINE);
        assert_eq!(
            line_excerpt(&full, 1, 0, 1),
            Some(format!("1 | {full}\n  | ^"))
        );
        let x = |count: usize| "x".repeat(count);
        for (before, after, shown, indent) in [
            (0, 300, format!("Bad{}...", x(CUT_LINE - 3)), 0),
            (
                300,
                300,
                format!("...{}Bad{}...", x(CUT_BEFORE), x(CUT_LINE - CUT_BEFORE - 3)),
                CUT_BEFORE + 3,
            ),
            (300, 0, format!("...{}Bad", x(CUT_LINE - 3)), CUT_LINE),
        ] {
            let line = format!("{}Bad{}", x(before), x(after));
            assert_eq!(
                line_excerpt(&line, 1, before, 3),
                Some(format!("1 | {shown}\n  | {}^^^", " ".repeat(indent)))
            );
        }
        // The marker stays inside the shown part, and the end of the line has one.
        let wide = line_excerpt(&x(900), 1, 0, usize::MAX).unwrap();
        assert!(wide.ends_with(&format!("\n  | {}", "^".repeat(CUT_LINE))));
        let end = line_excerpt(&x(900), 1, 900, 1).unwrap();
        assert!(end.ends_with(&format!("\n  | {}^", " ".repeat(CUT_LINE + 3))));
    }

    #[test]
    fn explains_a_file_that_is_not_valid_rust() {
        for (source, position, excerpt) in [
            (
                "\u{feff}\nstruct É\n\n",
                "2:9: unexpected end of input",
                "2 | struct É\n  |         ^",
            ),
            (
                "struct A {\r\n    b C,\r\n}",
                "2:7: expected `:`",
                "2 |     b C,\n  |       ^",
            ),
            (
                "fn a() {",
                "1:8: this `{` has no matching closing bracket",
                "1 | fn a() {\n  |        ^",
            ),
            (
                "fn a() )",
                "1:8: this `)` does not match an open bracket",
                "1 | fn a() )\n  |        ^",
            ),
            (
                "const A: &str = \"b;",
                "1:17: this quote starts a literal",
                "1 | const A: &str = \"b;\n  |                 ^",
            ),
        ] {
            let error = syn::parse_file(source).err().unwrap();
            let (message, shown) = explain_syntax_error(source, &error);
            assert!(message.starts_with(position), "{message}");
            assert_eq!(shown.as_deref(), Some(excerpt));
        }
    }
}
