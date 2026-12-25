use anyhow::{Result, bail};

/// Extracts content until the matching delimiter while respecting strings and regex literals.
pub(super) fn extract_balanced_delim(content: &str, open: char, close: char) -> Result<String> {
    let chars: Vec<char> = content.chars().collect();
    let mut depth = 1;
    let mut pos = 0;

    while pos < chars.len() && depth > 0 {
        let ch = chars[pos];

        if ch == '\'' || ch == '"' || ch == '`' {
            pos = skip_quoted_literal(&chars, pos, ch);
        } else if ch == '/' && pos + 1 < chars.len() && is_regex_literal_start(&chars, pos) {
            pos = skip_regex_literal(&chars, pos);
        } else {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
            }
            pos += 1;
        }
    }

    if depth == 0 {
        // Quote/regex skipping uses character cursors. Resolve the closing
        // character back to the original source's byte boundary before slicing.
        pos.checked_sub(1)
            .and_then(|closing| content.char_indices().nth(closing))
            .and_then(|(byte, _)| content.get(..byte))
            .map(str::to_owned)
            .ok_or_else(|| anyhow::anyhow!("Invalid closing delimiter boundary"))
    } else {
        bail!("Unbalanced {} and {} in content", open, close)
    }
}

/// Splits top-level comma-separated arguments while preserving nested expressions.
pub(super) fn split_args(content: &str, expected: i32) -> Result<Vec<String>> {
    let mut rest = content;
    let mut args = Vec::new();
    while !rest.trim_start().is_empty() {
        let (entry, tail) = super::super::parser_v2::next_entry(rest)?;
        args.push(entry.to_owned());
        rest = tail;
    }
    if expected > 0 && args.len() != expected as usize {
        bail!("Expected {} arguments, got {}", expected, args.len());
    }

    Ok(args)
}

fn skip_quoted_literal(chars: &[char], start: usize, quote: char) -> usize {
    let mut pos = start + 1;

    while pos < chars.len() {
        if chars[pos] == '\\' {
            pos += 2;
        } else if chars[pos] == quote {
            return pos + 1;
        } else {
            pos += 1;
        }
    }

    pos
}

fn is_regex_literal_start(chars: &[char], pos: usize) -> bool {
    pos > 0
        && "[,({:;=\n ".contains(chars[pos - 1])
        && chars[pos + 1] != '/'
        && chars[pos + 1] != '*'
}

fn skip_regex_literal(chars: &[char], start: usize) -> usize {
    let mut pos = start + 1;

    while pos < chars.len() {
        if chars[pos] == '\\' {
            pos += 2;
        } else if chars[pos] == '/' {
            return pos + 1;
        } else {
            pos += 1;
        }
    }

    pos
}

#[cfg(test)]
mod tests {
    use super::{extract_balanced_delim, split_args};

    #[test]
    fn splits_only_top_level_arguments() {
        let args = split_args("$.left, choice(',', seq($.middle, $.right)), $.tail", 3).unwrap();

        assert_eq!(
            args,
            vec!["$.left", "choice(',', seq($.middle, $.right))", "$.tail"]
        );
    }

    #[test]
    fn extracts_balanced_delimiter_content_around_nested_syntax() {
        let content = "seq($.left, choice(')', /a\\)/), $.right))";

        let extracted = extract_balanced_delim(content, '(', ')').unwrap();

        assert_eq!(extracted, "seq($.left, choice(')', /a\\)/), $.right)");
    }
    #[test]
    fn test_extract_unicode_delimiter_content_preserves_byte_boundaries() {
        assert_eq!(extract_balanced_delim("€)", '(', ')').unwrap(), "€");
        let content = "seq('€)', /é\\)/))";
        assert_eq!(
            extract_balanced_delim(content, '(', ')').unwrap(),
            "seq('€)', /é\\)/)"
        );
    }
}
