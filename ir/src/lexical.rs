//! Lexical metadata and pattern validation for the 0.10 generated-lexer contract.
//!
//! Compiler-significant lexical facts live here rather than being inferred inside
//! `tablegen::lexer_gen`. Matcher generation consumes this metadata in #926.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::fmt;

use crate::{Grammar, SymbolId, TokenPattern};

/// Per-token lexical metadata preserved through IR normalization and serialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LexicalMetadata {
    /// When true, leading extras (whitespace) are not skipped before matching.
    #[serde(default)]
    pub immediate: bool,
    /// Lexical precedence for maximal-munch tie-breaking. Higher wins.
    #[serde(default)]
    pub lexical_priority: i16,
}

/// Set in the `lex_state` that a runtime passes to a generated lexer when
/// whitespace separates the position from the token before it. The lexer then
/// leaves out tokens whose [`LexicalMetadata::immediate`] is set. Runtimes set
/// it only for languages that have such tokens.
#[doc(hidden)]
pub const AFTER_SEPARATOR: u16 = 1 << 15;

/// The [`LexicalMetadata::lexical_priority`] of whitespace that an imported
/// grammar skips without giving it a name. It yields to every token that matches
/// at the same position, unless the grammar gives that token a lower precedence
/// than zero. Such a token wins only by being longer than the whitespace.
///
/// An extra with this priority is a separator: an external scanner that declined
/// the position in front of it is not asked again behind it, as in Tree-sitter.
#[doc(hidden)]
pub const SEPARATOR_PRIORITY: i16 = -320;

/// Structured error when a token pattern is outside the supported 0.10 subset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexicalPatternError {
    /// Token or rule owner name.
    pub owner: String,
    /// The rejected pattern text.
    pub pattern: String,
    /// Human-readable reason and correction guidance.
    pub message: String,
}

impl fmt::Display for LexicalPatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported lexical pattern for '{}': {} (pattern: {:?})",
            self.owner, self.message, self.pattern
        )
    }
}

impl std::error::Error for LexicalPatternError {}

/// Default lexical priority assigned to `token(...)` wrapped rules in Tree-sitter JSON.
pub const TOKEN_WRAPPER_PRIORITY: i16 = 1;

/// Validate a token pattern against the supported 0.10 lexical subset.
///
/// Unsupported constructs fail generation with structured guidance rather than
/// silently omitting matchers at tablegen time.
#[must_use = "validation result must be checked"]
pub fn validate_token_pattern(
    owner: &str,
    pattern: &TokenPattern,
) -> Result<(), LexicalPatternError> {
    match pattern {
        TokenPattern::String(value) | TokenPattern::Regex(value) if value.is_empty() => {
            Err(LexicalPatternError {
                owner: owner.to_string(),
                pattern: value.clone(),
                message: "zero-width patterns are rejected; use a non-empty literal or regex"
                    .to_string(),
            })
        }
        // Every character of a literal stands for itself.
        TokenPattern::String(_) => Ok(()),
        TokenPattern::Regex(value) => match unsupported_construct(value) {
            Some(construct) => Err(LexicalPatternError {
                owner: owner.to_string(),
                pattern: value.clone(),
                message: format!(
                    "{construct} is not in the supported 0.10 regex subset; simplify the pattern"
                ),
            }),
            None => Ok(()),
        },
    }
}

/// Name the first lookaround group or backreference in `pattern`. Escaped
/// text such as `\(?=`, bracketed text such as `[(?=]` and `(?x)` comments
/// are ordinary. Lexer generation parses the regex in full and refuses other
/// mistakes.
fn unsupported_construct(pattern: &str) -> Option<&'static str> {
    let mut chars = pattern.chars();
    let mut brackets = 0usize;
    // Whether a `-` in the class would continue the last member as a range.
    let mut starts_range = false;
    // Whether `(?x)` applies here, and in each group that is still open.
    let mut verbose = false;
    let mut outer = Vec::new();
    while let Some(ch) = chars.next() {
        let mut rest = chars.as_str();
        match ch {
            '\\' => {
                let escaped = chars.next()?;
                rest = chars.as_str();
                if matches!(escaped, '1'..='9') {
                    return Some("backreferences");
                }
                starts_range = true;
            }
            '#' if verbose => rest = rest.split_once('\n').map_or("", |(_, next)| next),
            '[' => {
                brackets += 1;
                // A `]` that comes first is a member of the class.
                rest = skip_ignored(rest, verbose);
                if let Some(negated) = rest.strip_prefix('^') {
                    rest = skip_ignored(negated, verbose);
                }
                // So are the `-` that come first.
                rest = match rest.strip_prefix(']') {
                    Some(members) => members,
                    None => skip_dashes(rest, verbose),
                };
                starts_range = false;
            }
            ']' => {
                brackets = brackets.saturating_sub(1);
                starts_range = false;
            }
            // The set operators `&&`, `--` and `~~` are no members.
            '&' | '-' | '~' if brackets > 0 && rest.starts_with(ch) => {
                rest = rest.strip_prefix(ch).unwrap_or(rest);
                starts_range = false;
            }
            '-' if brackets > 0 && starts_range => {
                starts_range = false;
                let end = skip_ignored(rest, verbose);
                if !end.starts_with([']', '-']) {
                    // The end of a range is one member, even if it is `[`.
                    let mut member = end.chars();
                    if member.next() == Some('\\') && matches!(member.next()?, '1'..='9') {
                        return Some("backreferences");
                    }
                    rest = member.as_str();
                }
            }
            '(' if brackets == 0 => {
                rest = skip_ignored(rest, verbose);
                for (group, construct) in [
                    ("?<=", "positive lookbehind"),
                    ("?<!", "negative lookbehind"),
                    ("?=", "positive lookahead"),
                    ("?!", "negative lookahead"),
                ] {
                    if rest.starts_with(group) {
                        return Some(construct);
                    }
                }
                outer.push(verbose);
                if let Some((set, body)) = verbose_flag(rest) {
                    verbose = set.unwrap_or(verbose);
                    rest = body;
                    // `(?x)` has no body: it changes the group it stands in.
                    if let Some(next) = rest.strip_prefix(')') {
                        outer.pop();
                        rest = next;
                    }
                }
            }
            ')' if brackets == 0 => verbose = outer.pop().unwrap_or(verbose),
            _ if verbose && ch.is_whitespace() => {}
            _ => starts_range = true,
        }
        chars = rest.chars();
    }
    None
}

/// Skip the whitespace and comments that `(?x)` ignores.
fn skip_ignored(mut rest: &str, verbose: bool) -> &str {
    if !verbose {
        return rest;
    }
    loop {
        rest = rest.trim_start();
        match rest.strip_prefix('#') {
            Some(comment) => rest = comment.split_once('\n').map_or("", |(_, next)| next),
            None => return rest,
        }
    }
}

/// Skip the `-` members at the start of a class.
fn skip_dashes(mut rest: &str, verbose: bool) -> &str {
    while let Some(next) = rest.strip_prefix('-') {
        rest = skip_ignored(next, verbose);
    }
    rest
}

/// Read flags such as `?x:` or `?i-x)` after a `(`: what they set `x` to, if
/// anything, and the text from the `:` or `)` that ends them.
fn verbose_flag(group: &str) -> Option<(Option<bool>, &str)> {
    let flags = group.strip_prefix('?')?;
    let (flags, body) = flags.split_at_checked(flags.find([':', ')'])?)?;
    if !flags
        .chars()
        .all(|flag| flag == '-' || flag.is_ascii_alphabetic())
    {
        return None;
    }
    let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
    let set = if off.contains('x') {
        Some(false)
    } else {
        on.contains('x').then_some(true)
    };
    Some((set, body))
}

impl Grammar {
    /// Returns lexical metadata for a token, or default metadata when unset.
    #[must_use]
    pub fn lexical_metadata_for(&self, symbol: SymbolId) -> LexicalMetadata {
        self.lexical_metadata
            .get(&symbol)
            .cloned()
            .unwrap_or_default()
    }

    /// Set or replace lexical metadata for a token symbol.
    pub fn set_lexical_metadata(&mut self, symbol: SymbolId, metadata: LexicalMetadata) {
        self.lexical_metadata.insert(symbol, metadata);
    }

    /// Mark a token as immediate (no leading extras).
    pub fn mark_token_immediate(&mut self, symbol: SymbolId) {
        let mut meta = self.lexical_metadata_for(symbol);
        meta.immediate = true;
        self.lexical_metadata.insert(symbol, meta);
    }

    /// Apply the default lexical-priority boost used by Tree-sitter `token(...)` wrappers.
    pub fn boost_token_lexical_priority(&mut self, symbol: SymbolId, priority: i16) {
        let mut meta = self.lexical_metadata_for(symbol);
        meta.lexical_priority = meta.lexical_priority.max(priority);
        self.lexical_metadata.insert(symbol, meta);
    }

    /// Resolve the authoritative word-token symbol, if declared.
    #[must_use]
    pub fn word_token_symbol(&self) -> Option<SymbolId> {
        self.word_token
    }

    /// Validate all token patterns in this grammar.
    #[must_use = "validation result must be checked"]
    pub fn validate_lexical_patterns(&self) -> Result<(), Vec<LexicalPatternError>> {
        let mut errors = Vec::new();
        for (symbol_id, token) in &self.tokens {
            if let Err(err) = validate_token_pattern(&token.name, &token.pattern) {
                errors.push(LexicalPatternError {
                    owner: self
                        .rule_names
                        .get(symbol_id)
                        .cloned()
                        .unwrap_or_else(|| token.name.clone()),
                    pattern: err.pattern,
                    message: err.message,
                });
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// Deterministic lexical tie-breaking: higher priority first, then lower symbol id.
#[must_use]
pub fn compare_lexical_priority(
    left: (&SymbolId, &LexicalMetadata),
    right: (&SymbolId, &LexicalMetadata),
) -> std::cmp::Ordering {
    right
        .1
        .lexical_priority
        .cmp(&left.1.lexical_priority)
        .then_with(|| left.0.0.cmp(&right.0.0))
}

/// Collect lexical metadata entries sorted for deterministic iteration.
#[must_use]
pub fn sorted_lexical_metadata(
    metadata: &IndexMap<SymbolId, LexicalMetadata>,
) -> Vec<(SymbolId, LexicalMetadata)> {
    let mut entries: Vec<_> = metadata
        .iter()
        .map(|(id, meta)| (*id, meta.clone()))
        .collect();
    entries.sort_by(|(left_id, left_meta), (right_id, right_meta)| {
        right_meta
            .lexical_priority
            .cmp(&left_meta.lexical_priority)
            .then_with(|| left_id.0.cmp(&right_id.0))
    });
    entries
}
