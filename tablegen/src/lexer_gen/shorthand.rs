//! The meaning of `\d`, `\w` and `\s` in a token pattern.
//!
//! They are ASCII classes, as in Tree-sitter: `[0-9]`, `[0-9A-Za-z_]` and
//! space plus `\t` through `\r`. The `regex` crate reads them as Unicode
//! classes, so a pattern is rewritten before that crate's parser sees it.
//! `\p{Nd}`, `\p{L}` and other `\p` classes stay Unicode.

use regex_syntax::ast::{self, Ast, ClassPerl, ClassPerlKind, ClassSetItem, parse::Parser};
use std::borrow::Cow;

/// Spell out the ASCII classes in `pattern`, or return `None` when it is not
/// a valid regex. Every lexer that reads token patterns must use this.
///
/// Under `(?i)`, a bracketed `[\w]` also matches `ſ` and `K`, because the
/// regex parser folds the case of the whole bracket.
#[doc(hidden)]
#[must_use]
pub fn ascii_shorthand_classes(pattern: &str) -> Option<Cow<'_, str>> {
    let ast = Parser::new().parse(pattern).ok()?;
    let Ok(edits) = ast::visit(&ast, Shorthands::default());
    if edits.is_empty() {
        return Some(Cow::Borrowed(pattern));
    }
    let mut text = String::with_capacity(pattern.len() + 16 * edits.len());
    let mut copied = 0;
    for (start, end, class) in edits {
        text.push_str(pattern.get(copied..start)?);
        text.push_str(class);
        copied = end;
    }
    text.push_str(pattern.get(copied..)?);
    Some(Cow::Owned(text))
}

/// Byte range of each shorthand in source order, with its replacement.
#[derive(Default)]
struct Shorthands(Vec<(usize, usize, &'static str)>);

impl Shorthands {
    fn replace(&mut self, class: &ClassPerl, text: &'static str) {
        let span = class.span;
        self.0.push((span.start.offset, span.end.offset, text));
    }
}

impl ast::Visitor for Shorthands {
    type Output = Vec<(usize, usize, &'static str)>;
    type Err = std::convert::Infallible;

    fn finish(self) -> Result<Self::Output, Self::Err> {
        Ok(self.0)
    }

    fn visit_pre(&mut self, ast: &Ast) -> Result<(), Self::Err> {
        if let Ast::ClassPerl(class) = ast {
            // `(?i)` would otherwise add two non-ASCII letters to `\w`.
            let text = match (&class.kind, class.negated) {
                (ClassPerlKind::Digit, false) => "[0-9]",
                (ClassPerlKind::Digit, true) => "[^0-9]",
                (ClassPerlKind::Space, false) => r"[\t-\r\x20]",
                (ClassPerlKind::Space, true) => r"[^\t-\r\x20]",
                (ClassPerlKind::Word, false) => "(?-i:[0-9A-Za-z_])",
                (ClassPerlKind::Word, true) => "(?-i:[^0-9A-Za-z_])",
            };
            self.replace(class, text);
        }
        Ok(())
    }

    fn visit_class_set_item_pre(&mut self, item: &ClassSetItem) -> Result<(), Self::Err> {
        if let ClassSetItem::Perl(class) = item {
            let text = match (&class.kind, class.negated) {
                (ClassPerlKind::Digit, false) => "[0-9]",
                (ClassPerlKind::Digit, true) => "[^0-9]",
                (ClassPerlKind::Space, false) => r"[\t-\r\x20]",
                (ClassPerlKind::Space, true) => r"[^\t-\r\x20]",
                (ClassPerlKind::Word, false) => "[0-9A-Za-z_]",
                (ClassPerlKind::Word, true) => "[^0-9A-Za-z_]",
            };
            self.replace(class, text);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::ascii_shorthand_classes;

    #[test]
    fn test_shorthands_are_ascii_in_every_position() {
        for (pattern, inside, outside) in [
            (r"\d", "7", "٣"),
            (r"-?\d+", "-12", "-٣"),
            (r"[\d.]+", "1.2", "٣"),
            (r"\D", "٣", "3"),
            (r"[^\d]", "٣", "3"),
            (r"[\D]", "٣", "3"),
            (r"\w+", "a_1", "é"),
            (r"(?i)\w", "k", "\u{212a}"),
            (r"\W", "é", "a"),
            (r"[^\W\d]+", "ab", "1"),
            (r"[\w&&[^\d]]+", "ab", "1"),
            (r"\s", "\u{b}", "\u{a0}"),
            (r"(?x) \s # not \d or [", " ", "\u{a0}"),
            (r"(?x) [\s]", " ", "\u{a0}"),
            (r"\S", "\u{a0}", " "),
            (r"[^\S\n]", "\t", "\u{a0}"),
            (r"\\d", r"\d", "1"),
            (r"é\d", "é1", "é٣"),
            (r"\p{Nd}+", "٣", "a"),
        ] {
            let text = ascii_shorthand_classes(pattern).expect("valid pattern");
            // A newline ends the comment of an extended pattern.
            let end = if pattern.starts_with("(?x)") {
                "\n"
            } else {
                ""
            };
            let regex = regex::Regex::new(&format!(r"\A(?:{text}{end})\z")).expect("valid result");
            assert!(regex.is_match(inside), "{pattern} became {text}");
            assert!(!regex.is_match(outside), "{pattern} became {text}");
        }
    }

    #[test]
    fn test_other_patterns_are_unchanged_and_invalid_ones_refused() {
        for pattern in ["[a-z]+", r"\p{L}\\w", r"(?P<id>a)"] {
            assert_eq!(ascii_shorthand_classes(pattern).as_deref(), Some(pattern));
        }
        for pattern in ["[", r"[\d-z]", r"(a)\1", "(?=a)"] {
            assert_eq!(ascii_shorthand_classes(pattern), None, "{pattern}");
        }
    }
}
