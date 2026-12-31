//! Lower a complete `token(...)` expression to one regular expression.
//!
//! Tree-sitter compiles everything inside a token to a single automaton. The
//! exact matchers in the parent module cover common shapes. This module
//! translates the rest and lets the lexer generator build the automaton.

use super::{JsRule, LexicalLeaf};
use adze_ir::{LexicalMetadata, TOKEN_WRAPPER_PRIORITY, TokenPattern};
use adze_tablegen::lexer_gen::{
    LEXICAL_PRECEDENCE_STEP, LONGEST_MATCH_PREFIX, unsupported_pattern_reason,
};
use std::borrow::Cow;
use std::sync::LazyLock;

/// Return the single token for `rule`, or `None` if `rule` is not a token
/// expression or no automaton can represent it.
pub(super) fn token_expression(rule: &JsRule) -> Option<(LexicalLeaf, LexicalMetadata)> {
    let (rule, metadata) = unwrap_token(rule, TOKEN_WRAPPER_PRIORITY, Names::Keep)?;
    if metadata == LexicalMetadata::default() {
        return None;
    }
    let pattern = match rule {
        JsRule::String { value } => TokenPattern::String(value.clone()),
        _ => {
            let mut text = LONGEST_MATCH_PREFIX.to_owned();
            let mut parts = Parts::default();
            expression(rule, &mut text, &mut parts)?;
            if parts.named || parts.levels.is_some() {
                return None;
            }
            TokenPattern::Regex(text)
        }
    };
    unsupported_pattern_reason(&pattern, false)
        .is_none()
        .then_some((LexicalLeaf::Single(pattern), metadata))
}

/// What to do with an alias, a field or a dynamic precedence inside a token.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Names {
    /// Stop there, and let the caller decide.
    Keep,
    /// Step over it, as Tree-sitter does. A precedence behind it still counts.
    Skip,
}

/// Read the wrappers around a token expression. A plain `token(...)` adds
/// `wrapper_priority`, which only breaks ties between equal lengths.
fn unwrap_token(
    mut rule: &JsRule,
    wrapper_priority: i16,
    names: Names,
) -> Option<(&JsRule, LexicalMetadata)> {
    let mut metadata = LexicalMetadata::default();
    let mut precedence = 0i32;
    // Of adjacent precedences, the outer one counts. A token wrapper separates
    // them, and then the inner one applies to the characters.
    let mut decided = false;
    let mut wrapped = false;
    loop {
        match rule {
            JsRule::Token { content } => {
                metadata.lexical_priority = wrapper_priority;
                wrapped = true;
                decided = false;
                rule = content;
            }
            JsRule::ImmediateToken { content } => {
                metadata.immediate = true;
                wrapped = true;
                decided = false;
                rule = content;
            }
            // Associativity has no meaning inside a token.
            JsRule::Prec { value, content }
            | JsRule::PrecLeft { value, content }
            | JsRule::PrecRight { value, content }
                if wrapped =>
            {
                if !decided {
                    precedence = *value;
                    decided = true;
                }
                rule = content;
            }
            JsRule::Alias { content, .. }
            | JsRule::Field { content, .. }
            | JsRule::PrecDynamic { content, .. }
                if wrapped && names == Names::Skip =>
            {
                rule = content;
            }
            _ => break,
        }
    }
    let band = precedence.checked_mul(i32::from(LEXICAL_PRECEDENCE_STEP))?;
    let priority = band.checked_add(i32::from(metadata.lexical_priority))?;
    metadata.lexical_priority = i16::try_from(priority).ok()?;
    Some((rule, metadata))
}

/// Return the pattern of one token with Tree-sitter's matching rules.
///
/// Every regular expression takes its longest match, and only an explicit
/// precedence changes the priority. `None` means that `rule` contains
/// something other than text, patterns and their combinations.
///
/// The last value is the highest priority of a part, if that is above the
/// priority of the token. Tree-sitter goes on into such a part where another
/// token of a priority in between has already ended.
pub(crate) fn imported_token(
    rule: &JsRule,
) -> Option<(TokenPattern, LexicalMetadata, Option<i16>)> {
    let (rule, metadata) = unwrap_token(rule, 0, Names::Skip)?;
    let mut parts = Parts::default();
    let pattern = match rule {
        JsRule::String { value } => TokenPattern::String(value.clone()),
        _ => {
            let mut text = LONGEST_MATCH_PREFIX.to_owned();
            expression(rule, &mut text, &mut parts)?;
            TokenPattern::Regex(text)
        }
    };
    let own = i32::from(metadata.lexical_priority);
    let mut above = None;
    if let Some((low, high)) = parts.levels {
        let band = |level: i32| level.checked_mul(i32::from(LEXICAL_PRECEDENCE_STEP));
        // A part below the token would end it early.
        if band(low)? < own {
            return None;
        }
        above = Some(i16::try_from(band(high)?).ok()?).filter(|high| i32::from(*high) > own);
    }
    Some((pattern, metadata, above))
}

/// Append `pattern` with `\d`, `\s` and `\w` limited to ASCII. Tree-sitter
/// makes the same replacement, and `\p{...}` is there for more.
fn push_ascii_classes(pattern: &str, out: &mut String) {
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('d') => out.push_str("[0-9]"),
            Some('D') => out.push_str("[^0-9]"),
            Some('s') => out.push_str(r"[\t-\r ]"),
            Some('S') => out.push_str(r"[^\t-\r ]"),
            Some('w') => out.push_str("[0-9A-Za-z_]"),
            Some('W') => out.push_str("[^0-9A-Za-z_]"),
            escaped => {
                out.push(ch);
                out.extend(escaped);
            }
        }
    }
}

/// What a token expression says about its parts.
#[derive(Default)]
struct Parts {
    /// Lowest and highest precedence of a part.
    levels: Option<(i32, i32)>,
    /// A part has a field, an alias or a dynamic precedence.
    named: bool,
}

/// Append a regex for `rule`. A reference has no meaning inside a token. The
/// caller decides about everything in `parts`.
fn expression(rule: &JsRule, out: &mut String, parts: &mut Parts) -> Option<()> {
    let mut group = |content: &JsRule, suffix: &str, parts: &mut Parts| {
        out.push_str("(?:");
        expression(content, out, parts)?;
        out.push(')');
        out.push_str(suffix);
        Some(())
    };
    match rule {
        JsRule::String { value } => out.push_str(&regex::escape(value)),
        JsRule::Pattern { value } => {
            // The capture tells the lexer generator that this part is an
            // authored pattern, which sets its own word boundaries.
            out.push('(');
            push_ascii_classes(&literal_braces(value), out);
            out.push(')');
        }
        JsRule::Blank => {}
        JsRule::Seq { members } => {
            for member in members {
                expression(member, out, parts)?;
            }
        }
        JsRule::Choice { members } => {
            out.push_str("(?:");
            for (index, member) in members.iter().enumerate() {
                if index > 0 {
                    out.push('|');
                }
                expression(member, out, parts)?;
            }
            out.push(')');
        }
        JsRule::Optional { value } => group(value, "?", parts)?,
        JsRule::Repeat { content } => group(content, "*", parts)?,
        JsRule::Repeat1 { content } => group(content, "+", parts)?,
        JsRule::Token { content } | JsRule::ImmediateToken { content } => {
            group(content, "", parts)?;
        }
        JsRule::Prec { value, content }
        | JsRule::PrecLeft { value, content }
        | JsRule::PrecRight { value, content } => {
            let (low, high) = parts.levels.unwrap_or((*value, *value));
            parts.levels = Some((low.min(*value), high.max(*value)));
            group(content, "", parts)?;
        }
        JsRule::Field { content, .. }
        | JsRule::Alias { content, .. }
        | JsRule::PrecDynamic { content, .. } => {
            parts.named = true;
            group(content, "", parts)?;
        }
        JsRule::Symbol { .. } => return None,
    }
    Some(())
}

/// JavaScript reads a brace that begins no repetition as itself, such as in
/// `u{[0-9a-f]+}`. Rust does not, so this escapes the same braces as the
/// Tree-sitter versions that take such a pattern.
fn literal_braces(pattern: &str) -> Cow<'_, str> {
    static BRACES: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"(^|[^\\pP])\{([^}]*[^0-9A-Fa-f,}][^}]*)\}").ok());
    if !pattern.contains('{') || regex::Regex::new(pattern).is_ok() {
        return Cow::Borrowed(pattern);
    }
    match &*BRACES {
        Some(braces) => braces.replace_all(pattern, r"$1\{$2\}"),
        None => Cow::Borrowed(pattern),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorthand_classes_are_ascii_as_in_tree_sitter() {
        let import = |pattern: &str| {
            let value = pattern.to_owned();
            match imported_token(&JsRule::Pattern { value }) {
                Some((TokenPattern::Regex(text), ..)) => regex::Regex::new(&format!("^{text}$")),
                other => panic!("{pattern}: {other:?}"),
            }
            .unwrap()
        };
        for (pattern, inside, outside) in [
            (r"\d+", "1", "\u{661}"),
            (r"[\d]", "1", "\u{661}"),
            (r"\w", "_", "é"),
            (r"\s", "\u{b}", "\u{a0}"),
            (r"\D", "\u{661}", "1"),
            (r"\W", "é", "a"),
            (r"[^\S]", " ", "\u{a0}"),
            (r"\p{Nd}+", "\u{661}", "a"),
            (r"\\d", r"\d", "1"),
        ] {
            let import = import(pattern);
            assert!(import.is_match(inside), "{pattern}");
            assert!(!import.is_match(outside), "{pattern}");
        }
    }

    fn token(content: JsRule) -> JsRule {
        JsRule::Token {
            content: Box::new(content),
        }
    }

    fn prec(value: i32, content: JsRule) -> JsRule {
        JsRule::Prec {
            value,
            content: Box::new(content),
        }
    }

    fn alias(content: JsRule) -> JsRule {
        JsRule::Alias {
            content: Box::new(content),
            value: "name".into(),
            named: false,
        }
    }

    fn pattern(value: &str) -> JsRule {
        JsRule::Pattern {
            value: value.into(),
        }
    }

    #[test]
    fn test_the_outer_of_adjacent_precedences_counts() {
        let level = |rule: &JsRule| imported_token(rule).unwrap().1.lexical_priority;
        for (rule, expected) in [
            (token(prec(2, prec(0, pattern("a")))), 2),
            (token(prec(0, prec(2, pattern("a")))), 0),
            (token(prec(2, token(prec(1, pattern("a"))))), 1),
            (token(alias(prec(1, pattern("a")))), 1),
            (token(prec(2, alias(prec(1, pattern("a"))))), 2),
        ] {
            assert_eq!(level(&rule), expected * LEXICAL_PRECEDENCE_STEP);
        }
    }

    #[test]
    fn test_a_ranked_pattern_takes_its_longest_match() {
        let rule = token(prec(3, pattern("0|0x[0-9]+")));
        let (LexicalLeaf::Single(TokenPattern::Regex(text)), _) = token_expression(&rule).unwrap()
        else {
            panic!("one regular expression");
        };
        assert!(text.starts_with(LONGEST_MATCH_PREFIX), "{text}");
    }
}
