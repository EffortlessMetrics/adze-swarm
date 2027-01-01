//! Plain names for the regular expressions of common tokens.
//!
//! A message lists what could come next. `string` helps the person who wrote
//! the input, and `/"([^"\\\n]|\\.)*"/` does not. A pattern gets a name only
//! if the name says all that the reader needs. A date, a version or a
//! hexadecimal number keeps its pattern.

use std::iter::Peekable;
use std::str::Chars;

/// The name for a token pattern, or `None` to show the pattern itself.
pub(super) fn token_name(pattern: &str) -> Option<&'static str> {
    if let Some(name) = exact_name(pattern) {
        return Some(name);
    }
    let alternatives = top_level_alternatives(pattern)?;
    if alternatives.iter().all(|part| is_quoted(part)) {
        return Some("string");
    }
    if is_identifier(pattern) {
        return Some("identifier");
    }
    let numbers = alternatives
        .iter()
        .map(|part| number_form(part))
        .collect::<Option<Vec<_>>>()?;
    // Text such as `5` must fit a token that is called a number.
    if numbers.iter().all(|form| *form == NumberForm::Prefixed) {
        None
    } else if numbers.iter().all(|form| *form == NumberForm::WithPoint) {
        Some("decimal number")
    } else {
        Some("number")
    }
}

/// Short patterns that have always had a name.
fn exact_name(pattern: &str) -> Option<&'static str> {
    match pattern {
        r"\d+" | r"\d" | "[0-9]+" | "[0-9]" => Some("number"),
        "[a-zA-Z_][a-zA-Z0-9_]+"
        | "[a-z]+"
        | "[a-z_]+"
        | "[a-zA-Z]+"
        | "[A-Za-z]+"
        | "[a-zA-Z_]+"
        | "[A-Za-z_]+" => Some("identifier"),
        r"\s+" | r"\s" => Some("whitespace"),
        r"\n" | r"\n+" | r"\r?\n" | r"(\r?\n)+" | r"\r\n|\n" | r"[\r\n]+" | r"[\r\n]" => {
            Some("newline")
        }
        _ => None,
    }
}

/// Split at each `|` that is outside groups and classes.
fn top_level_alternatives(pattern: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0_usize;
    let mut in_class = false;
    let mut chars = pattern.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next()?;
            }
            '[' => in_class = true,
            ']' => in_class = false,
            _ if in_class => {}
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            '|' if depth == 0 => {
                parts.push(pattern.get(start..at)?);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(pattern.get(start..)?);
    Some(parts)
}

/// Quotes around text of any length.
fn is_quoted(part: &str) -> bool {
    ['"', '\''].into_iter().any(|quote| {
        part.strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
            .is_some_and(|inner| inner.contains(['*', '+']))
    })
}

/// A class with letters of both cases, then one that adds digits. A pattern
/// for capitalized names only keeps its text, because "expected identifier"
/// would puzzle the reader who wrote one.
fn is_identifier(pattern: &str) -> bool {
    let Some((first, rest)) = pattern
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    else {
        return false;
    };
    let rest = match rest.strip_suffix('*') {
        Some(r"\w") => "a-zA-Z0-9_",
        Some(class) => match class.strip_prefix('[').and_then(|c| c.strip_suffix(']')) {
            Some(class) => class,
            None => return false,
        },
        None => return false,
    };
    let has_letters = |class: &str| class.contains("a-z") && class.contains("A-Z");
    let only = |class: &str, ranges: &[&str]| {
        ranges
            .iter()
            .fold(class.to_owned(), |left, range| left.replacen(range, "", 1))
            .chars()
            .all(|c| matches!(c, '_' | '$'))
    };
    has_letters(first)
        && has_letters(rest)
        && only(first, &["a-z", "A-Z"])
        && only(rest, &["a-z", "A-Z", "0-9", r"\d"])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberForm {
    /// Digits, perhaps with an optional fraction or exponent.
    Plain,
    /// The decimal point is required.
    WithPoint,
    /// Starts with `0x`, `0o` or `0b`.
    Prefixed,
}

/// Recognize the patterns that match numbers only.
fn number_form(part: &str) -> Option<NumberForm> {
    let mut chars = part.chars().peekable();
    skip_sign(&mut chars);
    let mut form = NumberForm::Plain;
    let mut depth = 0_usize;
    let mut points = 0_usize;
    let mut previous = None;
    let mut has_digits = false;
    while let Some(c) = chars.next() {
        let item = match c {
            '\\' => match chars.next()? {
                'd' => Item::Digits,
                '.' => Item::Point,
                _ => return None,
            },
            '[' => class_item(&mut chars)?,
            '0'..='9' => Item::Digits,
            '_' => Item::Separator,
            'e' | 'E' => Item::Exponent,
            'x' | 'X' | 'o' | 'O' | 'b' | 'B' => Item::Prefix,
            '(' => {
                depth += 1;
                if chars.next_if_eq(&'?').is_some() {
                    chars.next_if_eq(&':')?;
                }
                continue;
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                // A repeated fraction is a version, not a number.
                if points > 0 && matches!(chars.peek(), Some('*' | '+')) {
                    return None;
                }
                continue;
            }
            '?' | '*' | '+' | '|' => continue,
            _ => return None,
        };
        // `5e` is no number.
        if previous == Some(Item::Exponent) && item != Item::Digits {
            return None;
        }
        match (item, previous) {
            (Item::Digits | Item::Point, _) => {}
            (Item::Separator | Item::Exponent, Some(_)) => {}
            (Item::Prefix, Some(Item::Digits)) if part.starts_with('0') => {
                form = NumberForm::Prefixed;
            }
            (Item::HexDigits, Some(_)) if form == NumberForm::Prefixed => {}
            _ => return None,
        }
        if item == Item::Point {
            points += 1;
            let required = depth == 0 && !matches!(chars.peek(), Some('?' | '*'));
            if required && form == NumberForm::Plain {
                form = NumberForm::WithPoint;
            }
        }
        if item == Item::Exponent {
            skip_sign(&mut chars);
        }
        has_digits |= item == Item::Digits;
        previous = Some(item);
    }
    // `1_`, `1e` and `0x` are the start of a number, not all of it.
    let unfinished = matches!(
        previous,
        Some(Item::Separator | Item::Exponent | Item::Prefix)
    );
    (has_digits && !unfinished && points <= 1).then_some(form)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Digits,
    HexDigits,
    Separator,
    Point,
    Exponent,
    Prefix,
}

/// Skip `-?`, `[+-]?` and their variants.
fn skip_sign(chars: &mut Peekable<Chars<'_>>) {
    let mut ahead = chars.clone();
    let signed = match ahead.next() {
        Some('-') => true,
        Some('[') => {
            let class: String = ahead.by_ref().take_while(|c| *c != ']').collect();
            !class.is_empty() && class.chars().all(|c| matches!(c, '+' | '-' | '\\'))
        }
        _ => false,
    };
    if signed {
        ahead.next_if_eq(&'?');
        *chars = ahead;
    }
}

/// Read the rest of a class after its `[`.
fn class_item(chars: &mut Peekable<Chars<'_>>) -> Option<Item> {
    let mut class = String::new();
    loop {
        match chars.next()? {
            ']' => break,
            c => class.push(c),
        }
    }
    let class = class.replace(r"\d", "0-9");
    if matches!(class.as_str(), "eE" | "Ee") {
        return Some(Item::Exponent);
    }
    if class == "_" {
        return Some(Item::Separator);
    }
    if class.is_empty() {
        None
    } else if class
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '-' | '_'))
    {
        class
            .contains(|c: char| c.is_ascii_digit())
            .then_some(Item::Digits)
    } else if class
        .chars()
        .all(|c| c.is_ascii_hexdigit() || matches!(c, '-' | '_'))
    {
        Some(Item::HexDigits)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::token_name;

    fn check(name: Option<&str>, patterns: &[&str]) {
        for pattern in patterns {
            assert_eq!(token_name(pattern), name, "{pattern}");
        }
    }

    #[test]
    fn test_token_name_quoted_text_string() {
        check(
            Some("string"),
            &[
                r#""([^"\\]|\\.)*""#,
                r#""([^"\\\n]|\\.)*""#,
                r#""[^"]*""#,
                r#"'(?:[^'\\]|\\.)*'"#,
                r#""[^"]*"|'[^']*'"#,
            ],
        );
        check(
            None,
            &[r#""abc""#, r#""[^"]*"|[a-z]+x"#, "'[^']'", r#""[^"]*"x"#],
        );
    }

    #[test]
    fn test_token_name_digits_number() {
        check(
            Some("number"),
            &[
                r"\d+",
                r"-?\d+",
                r"[+-]?[0-9][0-9_]*",
                r"\d+(\.\d+)?",
                r"\d+(?:\.\d+)?(?:[eE][+-]?\d+)?",
                r"0|[1-9][0-9]*",
                r"0x[0-9a-fA-F_]+|\d[\d_]*",
                r"\d+\.?\d*",
                r"\d(?:_?\d)*",
            ],
        );
        check(
            Some("decimal number"),
            &[
                r"\d+\.\d+",
                r"\d+\.\d+([eE][+-]?\d+)?",
                r"\d+\.\d*|\.\d+",
                r"-?[0-9]+\.[0-9]+",
            ],
        );
    }

    #[test]
    fn test_token_name_mixed_case_identifier() {
        check(
            Some("identifier"),
            &[
                "[a-zA-Z_][a-zA-Z0-9_]*",
                "[a-zA-Z_]+",
                "[A-Za-z_][A-Za-z0-9_]*",
                r"[a-zA-Z_]\w*",
                r"[_a-zA-Z$][\da-zA-Z_$]*",
            ],
        );
        check(None, &["[A-Z][a-zA-Z0-9]*", "[a-zA-Z_][a-zA-Z0-9_-]*"]);
    }

    #[test]
    fn test_token_name_special_format_keeps_pattern() {
        check(
            None,
            &[
                "",
                "[",
                "(",
                r"\",
                "[0-9a-f]+",
                "0x[0-9a-f]+",
                r"\d{4}-\d{2}",
                r"\d+-\d+",
                r"\d+\.\d+\.\d+",
                r"\d+(\.\d+)*",
                r"\d+px",
                r"[-+*/]",
                r"\.",
                r"\.?",
                r"\d+e",
                r"\d+e_",
                r"\d+_",
                r"\d+|0x",
                r"-?",
                "_+",
                ".*",
                "é+",
            ],
        );
    }
}
