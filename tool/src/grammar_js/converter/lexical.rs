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

/// Return the single token for `rule`, or `None` if `rule` is not a token
/// expression or no automaton can represent it.
pub(super) fn token_expression(rule: &JsRule) -> Option<(LexicalLeaf, LexicalMetadata)> {
    let (rule, metadata) = unwrap_token(rule, TOKEN_WRAPPER_PRIORITY)?;
    if metadata == LexicalMetadata::default() {
        return None;
    }
    let pattern = match rule {
        JsRule::String { value } => TokenPattern::String(value.clone()),
        _ => {
            let mut text = LONGEST_MATCH_PREFIX.to_owned();
            expression(rule, &mut text)?;
            TokenPattern::Regex(text)
        }
    };
    unsupported_pattern_reason(&pattern, false)
        .is_none()
        .then_some((LexicalLeaf::Single(pattern), metadata))
}

/// Read the wrappers around a token expression. A plain `token(...)` adds
/// `wrapper_priority`, which only breaks ties between equal lengths.
fn unwrap_token(mut rule: &JsRule, wrapper_priority: i16) -> Option<(&JsRule, LexicalMetadata)> {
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
pub(crate) fn imported_token(rule: &JsRule) -> Option<(TokenPattern, LexicalMetadata)> {
    let (rule, metadata) = unwrap_token(rule, 0)?;
    let pattern = match rule {
        JsRule::String { value } => TokenPattern::String(value.clone()),
        _ => {
            let mut text = LONGEST_MATCH_PREFIX.to_owned();
            expression(rule, &mut text)?;
            TokenPattern::Regex(text)
        }
    };
    Some((pattern, metadata))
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

/// Append a regex for `rule`. A reference, field or alias has no meaning
/// inside a token, and precedence between its parts is not representable.
fn expression(rule: &JsRule, out: &mut String) -> Option<()> {
    let mut group = |content: &JsRule, suffix: &str| {
        out.push_str("(?:");
        expression(content, out)?;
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
            push_ascii_classes(value, out);
            out.push(')');
        }
        JsRule::Blank => {}
        JsRule::Seq { members } => {
            for member in members {
                expression(member, out)?;
            }
        }
        JsRule::Choice { members } => {
            out.push_str("(?:");
            for (index, member) in members.iter().enumerate() {
                if index > 0 {
                    out.push('|');
                }
                expression(member, out)?;
            }
            out.push(')');
        }
        JsRule::Optional { value } => group(value, "?")?,
        JsRule::Repeat { content } => group(content, "*")?,
        JsRule::Repeat1 { content } => group(content, "+")?,
        JsRule::Token { content } | JsRule::ImmediateToken { content } => {
            group(content, "")?;
        }
        JsRule::Symbol { .. }
        | JsRule::Field { .. }
        | JsRule::Alias { .. }
        | JsRule::Prec { .. }
        | JsRule::PrecLeft { .. }
        | JsRule::PrecRight { .. }
        | JsRule::PrecDynamic { .. } => return None,
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorthand_classes_are_ascii_as_in_tree_sitter() {
        let import = |pattern: &str| {
            let value = pattern.to_owned();
            match imported_token(&JsRule::Pattern { value }) {
                Some((TokenPattern::Regex(text), _)) => regex::Regex::new(&format!("^{text}$")),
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
