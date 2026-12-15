//! Human-readable diagnostics for the policy file. Keep the parser's full
//! error list intact so callers can still inspect each original byte range.

use adze::errors::{ParseError, ParseErrorReason};
use unicode_width::UnicodeWidthStr;

// Recovery can reject an entire setting one character at a time. Share an
// excerpt only for contiguous characters with the same expected tokens.
// A semicolon ends the setting, even if the next setting is also invalid.
fn continues_setting(source: &str, left: &ParseError, right: &ParseError) -> bool {
    if left.end != right.start || left.expected.is_empty() || left.expected != right.expected {
        return false;
    }
    let character = |error: &ParseError| {
        if !matches!(error.reason, ParseErrorReason::UnexpectedToken(_)) {
            return None;
        }
        let text = source.get(error.byte_span())?;
        let ch = text.chars().next()?;
        (ch.len_utf8() == text.len()).then_some(ch)
    };
    let (Some(a), Some(b)) = (character(left), character(right)) else {
        return false;
    };
    let part = |ch: char| !ch.is_whitespace() && !matches!(ch, '=' | ';' | ',' | '[' | ']');
    (part(a) && (part(b) || matches!(b, '=' | ';'))) || (a == '=' && part(b))
}

// Leave normal Unicode text visible. Terminal commands and bidirectional
// controls must not change the excerpt's layout.
fn needs_escape(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[derive(Clone, Copy)]
enum Fragment {
    Before,
    After,
    Quoted,
}

// Keep the original byte count separately. Both the number of source
// characters and the displayed width are bounded, including escape sequences.
fn fragment(input: &str, limit: usize, kind: Fragment) -> (String, usize) {
    let mut text = String::with_capacity(limit);
    let mut piece = String::new();
    let mut bytes = 0;
    let mut chars = input.chars();
    let backwards = matches!(kind, Fragment::Before);
    for _ in 0..limit {
        let Some(ch) = (if backwards {
            chars.next_back()
        } else {
            chars.next()
        }) else {
            break;
        };
        piece.clear();
        if needs_escape(ch) || (matches!(kind, Fragment::Quoted) && matches!(ch, '"' | '\\')) {
            piece.extend(ch.escape_debug());
        } else {
            piece.push(ch);
        }
        // Measure the combined string so accents and emoji sequences share cells.
        let pos = if backwards { 0 } else { text.len() };
        text.insert_str(pos, &piece);
        if text.width() > limit {
            text.replace_range(pos..pos + piece.len(), "");
            break;
        }
        bytes += ch.len_utf8();
    }
    (text, bytes)
}

fn report_group(source: &str, group: &[ParseError]) -> bool {
    const WIDTH: usize = 80;
    let first = &group[0];
    let start = first.start;
    let end = group[group.len() - 1].end;
    // Count the same line as the runtime before choosing the bounded path.
    // A lone CR is visible text, including when it precedes a long suffix.
    let (before, after) = source.split_at_checked(start).unwrap_or_default();
    let before = before.rsplit('\n').next().unwrap_or_default();
    let before = if after.starts_with('\n') {
        before.strip_suffix('\r').unwrap_or(before)
    } else {
        before
    };
    let after = after.lines().next().unwrap_or_default();
    if group.len() == 1
        && before.len() + after.len() <= WIDTH
        && before
            .bytes()
            .chain(after.bytes())
            .all(|b| b.is_ascii_graphic() || b == b' ')
    {
        eprintln!("{}", first.display_with_source(source));
        return false;
    }
    let (mut prefix, mut prefix_len) = fragment(before, WIDTH, Fragment::Before);
    let (mut rest, mut rest_len) = fragment(after, WIDTH - prefix.width(), Fragment::After);
    let long = prefix_len < before.len() || rest_len < after.len();
    if long {
        (prefix, prefix_len) = fragment(before, 24, Fragment::Before);
        (rest, rest_len) = fragment(after, WIDTH - prefix.width(), Fragment::After);
    }
    let position = first.source_span(source.as_bytes()).start;
    let text = source.get(start..end).unwrap_or_default();
    let heading = if group.len() == 1 {
        if matches!(first.reason, ParseErrorReason::UnexpectedEof) && !first.expected.is_empty() {
            format!(
                "{}, expected one of: {}",
                first.reason,
                first.expected.join(", ")
            )
        } else {
            first.reason.to_string()
        }
    } else {
        // This grammar has no token named "end". It denotes physical EOF.
        let expected = first
            .expected
            .iter()
            .map(|name| match name.as_str() {
                "end" => "end of input",
                other => other,
            })
            .collect::<Vec<_>>()
            .join(" or ");
        let (preview, bytes) = fragment(text, 32, Fragment::Quoted);
        let more = if bytes < text.len() { "…" } else { "" };
        let count = group.len();
        format!("unexpected input \"{preview}{more}\" ({count} characters), expected {expected}")
    };
    eprintln!("{heading} at {position} (bytes {start}..{end})");

    let left = if prefix_len < before.len() { "…" } else { "" };
    let right = if rest_len < after.len() { "…" } else { "" };
    let visible = text.get(..rest_len.min(text.len())).unwrap_or_default();
    let (marked, _) = fragment(visible, WIDTH, Fragment::After);
    let width = marked.width();
    let mut column = left.width() + prefix.width();
    // A combining mark occupies the preceding cell. An EOF insertion
    // has no source text and stays just after the last visible cell.
    if !marked.is_empty() && width == 0 {
        column = column.saturating_sub(1);
    }
    let indent = " ".repeat(column);
    let marker = "^".repeat(width.max(1));
    eprintln!("{left}{prefix}{rest}{right}\n{indent}{marker}");
    long
}

pub(super) fn report(source: &str, errors: &[ParseError]) {
    if errors.is_empty() {
        eprintln!("parser returned failure without a diagnostic");
        return;
    }
    // Keep both ends so a long series of distinct failures cannot crowd out
    // a later setting. Count the native diagnostics, not just the excerpts.
    const EACH_END: usize = 4;
    let mut groups = errors.chunk_by(|a, b| continues_setting(source, a, b));
    let mut shortened = false;
    for group in groups.by_ref().take(EACH_END) {
        shortened |= report_group(source, group);
    }
    let tail: Vec<_> = groups.by_ref().rev().take(EACH_END).collect();
    let omitted: usize = groups.map(<[ParseError]>::len).sum();
    if omitted > 0 {
        let plural = if omitted == 1 { "" } else { "s" };
        eprintln!("… {omitted} diagnostic{plural} omitted …");
    }
    for group in tail.into_iter().rev() {
        shortened |= report_group(source, group);
    }
    if shortened || omitted > 0 {
        let count = errors.len();
        let plural = if count == 1 { "" } else { "s" };
        eprintln!(
            "{count} parser diagnostic{plural} in total. Fix the first highlighted input and rerun adze-config-dsl."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_spans_alone_do_not_establish_a_shared_failure() {
        let source = "abc";
        let error = |start, end, token: &str| ParseError {
            start,
            end,
            reason: ParseErrorReason::UnexpectedToken(token.into()),
            expected: vec!["timeout".into()],
        };
        let first = error(0, 1, "a");
        let mut next = error(1, 2, "b");
        assert!(continues_setting(source, &first, &next));
        next.expected = vec!["number".into()];
        assert!(!continues_setting(source, &first, &next));
        next.expected = first.expected.clone();
        next.reason = ParseErrorReason::ConversionFailed("out of range".into());
        assert!(!continues_setting(source, &first, &next));
        assert!(!continues_setting(source, &first, &error(1, 3, "bc")));
        assert!(!continues_setting(source, &first, &error(1, 1, "")));
        assert!(!continues_setting(source, &first, &error(1, 4, "")));
    }
}
