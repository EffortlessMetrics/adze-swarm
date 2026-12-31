//! Human-readable diagnostics for the policy file. Keep the parser's full
//! error list intact so callers can still inspect each original byte range.

use adze::errors::{ParseError, ParseErrorReason};
use unicode_width::UnicodeWidthStr;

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

fn report_error(source: &str, error: &ParseError) -> bool {
    const WIDTH: usize = 80;
    let (start, end) = (error.start, error.end);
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
    // For unfinished input that ends in a line break, the runtime also shows
    // the last line with text.
    let previous = if start == source.len() && before.trim().is_empty() {
        source.trim_end().rsplit('\n').next().unwrap_or_default()
    } else {
        ""
    };
    if previous.len().max(before.len() + after.len()) <= WIDTH
        && previous
            .bytes()
            .chain(before.bytes())
            .chain(after.bytes())
            .all(|b| b.is_ascii_graphic() || b == b' ')
    {
        eprintln!("{}", error.display_with_source(source));
        return false;
    }
    let (mut prefix, mut prefix_len) = fragment(before, WIDTH, Fragment::Before);
    let (mut rest, mut rest_len) = fragment(after, WIDTH - prefix.width(), Fragment::After);
    let long = prefix_len < before.len() || rest_len < after.len();
    if long {
        (prefix, prefix_len) = fragment(before, 24, Fragment::Before);
        (rest, rest_len) = fragment(after, WIDTH - prefix.width(), Fragment::After);
    }
    let position = error.source_span(source.as_bytes()).start;
    let text = source.get(start..end).unwrap_or_default();
    let reason = match error.reason {
        ParseErrorReason::UnexpectedToken(_) => {
            let (preview, bytes) = fragment(text, 32, Fragment::Quoted);
            let more = if bytes < text.len() { "…" } else { "" };
            format!("unexpected token \"{preview}{more}\"")
        }
        _ => error.reason.to_string(),
    };
    let heading = if error.expected.is_empty() {
        reason
    } else {
        format!("{reason}, expected one of: {}", error.expected.join(", "))
    };
    eprintln!("{heading} at {position} (bytes {start}..{end})");

    if !previous.is_empty() {
        let (shown, bytes) = fragment(previous, WIDTH, Fragment::Before);
        let left = if bytes < previous.len() { "…" } else { "" };
        eprintln!("{left}{shown}");
    }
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
    // a later setting.
    const EACH_END: usize = 4;
    let first = errors.len().min(EACH_END);
    let last = errors.len().saturating_sub(EACH_END).max(first);
    let mut shortened = false;
    for error in &errors[..first] {
        shortened |= report_error(source, error);
    }
    let omitted = last - first;
    if omitted > 0 {
        let plural = if omitted == 1 { "" } else { "s" };
        eprintln!("… {omitted} diagnostic{plural} omitted …");
    }
    for error in &errors[last..] {
        shortened |= report_error(source, error);
    }
    if shortened || omitted > 0 {
        let count = errors.len();
        let plural = if count == 1 { "" } else { "s" };
        eprintln!(
            "{count} parser diagnostic{plural} in total. Fix the first highlighted input and rerun adze-config-dsl."
        );
    }
}
