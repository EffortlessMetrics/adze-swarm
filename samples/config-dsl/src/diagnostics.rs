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
    let part = |ch: char| !ch.is_whitespace() && !matches!(ch, '=' | ';' | ',' | '[' | ']');
    (part(a) && (part(b) || matches!(b, '=' | ';'))) || (a == '=' && part(b))
}

// Work in Unicode scalar values for display and keep the parser's original
// byte offsets in every heading.
fn clip(text: &str, limit: usize) -> (&str, &'static str) {
    match text.char_indices().nth(limit) {
        Some((cut, _)) => (&text[..cut], "…"),
        None => (text, ""),
    }
}

fn report_group(source: &str, group: &[ParseError]) -> bool {
    const WIDTH: usize = 80;
    let first = &group[0];
    let start = first.start;
    let end = group[group.len() - 1].end;
    let before = source
        .get(..start)
        .and_then(|s| s.rsplit(['\r', '\n']).next())
        .unwrap_or_default();
    let after = source
        .get(start..)
        .and_then(|s| s.split(['\r', '\n']).next())
        .unwrap_or_default();
    let long = before.chars().chain(after.chars()).nth(WIDTH).is_some();
    if group.len() == 1 && !long {
        eprintln!("{}", first.display_with_source(source));
        return false;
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
        let (preview, more) = clip(text, 32);
        let preview = format!("{preview}{more}");
        let count = group.len();
        format!("unexpected input {preview:?} ({count} characters), expected {expected}")
    };
    let (heading, more) = clip(&heading, 120);
    eprintln!("{heading}{more} at {position} (bytes {start}..{end})");

    let (left, prefix) = match before.char_indices().rev().nth(24) {
        Some((i, c)) if long => ("…", &before[i + c.len_utf8()..]),
        _ => ("", before),
    };
    let (rest, right) = clip(after, WIDTH - prefix.chars().count());
    let indent: String = prefix
        .chars()
        .map(|ch| if ch == '\t' { '\t' } else { ' ' })
        .collect();
    let pad = if left.is_empty() { "" } else { " " };
    let count = text.chars().take(rest.chars().count()).count().max(1);
    eprintln!(
        "{left}{prefix}{rest}{right}\n{pad}{indent}{}",
        "^".repeat(count)
    );
    long || !more.is_empty()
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
