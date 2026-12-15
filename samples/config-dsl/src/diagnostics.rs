//! Human-readable diagnostics for the policy file. Keep the parser's full
//! error list intact so callers can still inspect each original byte range.

use adze::errors::{ParseError, ParseErrorReason};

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
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    (word(a) && (word(b) || matches!(b, '=' | ';'))) || (a == '=' && word(b))
}

pub(super) fn report(source: &str, errors: &[ParseError]) {
    if errors.is_empty() {
        eprintln!("parser returned failure without a diagnostic");
    }
    for group in errors.chunk_by(|a, b| continues_setting(source, a, b)) {
        let first = &group[0];
        if group.len() == 1 {
            eprintln!("{}", first.display_with_source(source));
            continue;
        }
        let start = first.start;
        let end = group[group.len() - 1].end;
        let position = first.source_span(source.as_bytes()).start;
        let text = &source[start..end];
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
        let count = group.len();
        eprintln!(
            "unexpected input {text:?} ({count} characters), expected {expected} at {position} (bytes {start}..{end})"
        );
        let prefix = source[..start]
            .rsplit(['\r', '\n'])
            .next()
            .unwrap_or_default();
        let rest = source[start..]
            .split(['\r', '\n'])
            .next()
            .unwrap_or_default();
        let indent: String = prefix
            .chars()
            .map(|ch| if ch == '\t' { '\t' } else { ' ' })
            .collect();
        eprintln!("{prefix}{rest}\n{indent}{}", "^".repeat(count));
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
