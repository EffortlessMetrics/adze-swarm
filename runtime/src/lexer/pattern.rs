//! Shared consuming prefix matcher. Token priority belongs to each lexer.
use adze_ir::TokenPattern;
use regex_automata::{Anchored, Input, meta::Regex, util::syntax};

pub(crate) enum CompiledPattern {
    Literal(Vec<u8>),
    AsciiIdentifier,
    Whitespace(Regex),
    Digits(Regex),
    Regex(Regex),
}

impl CompiledPattern {
    pub(crate) fn compile(pattern: &TokenPattern) -> Option<Self> {
        match pattern {
            TokenPattern::String(text) if text.is_empty() => None,
            TokenPattern::String(text) => Some(Self::Literal(text.as_bytes().to_vec())),
            TokenPattern::Regex(pattern) if pattern == r"[a-zA-Z_][a-zA-Z0-9_]*" => {
                Some(Self::AsciiIdentifier)
            }
            TokenPattern::Regex(pattern) => {
                // Match regex::bytes compilation limits. Anchor the search
                // input: wrapping the expression can change extended-mode
                // comments or turn a malformed group into a valid pattern.
                let regex = Regex::builder()
                    .configure(
                        Regex::config()
                            .utf8_empty(false)
                            .nfa_size_limit(Some(10 << 20))
                            .hybrid_cache_capacity(2 << 20),
                    )
                    .syntax(syntax::Config::new().utf8(false))
                    .build(pattern)
                    .ok()?;
                Some(match pattern.as_str() {
                    r"\s+" => Self::Whitespace(regex),
                    r"\d+" => Self::Digits(regex),
                    _ => Self::Regex(regex),
                })
            }
        }
    }

    pub(crate) fn prefix_len(&self, input: &[u8]) -> Option<usize> {
        match self {
            Self::Literal(bytes) => input.starts_with(bytes).then_some(bytes.len()),
            Self::AsciiIdentifier => {
                let first = *input.first()?;
                if !(first.is_ascii_alphabetic() || first == b'_') {
                    return None;
                }
                Some(
                    input
                        .iter()
                        .position(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
                        .unwrap_or(input.len()),
                )
            }
            Self::Whitespace(regex) => {
                ascii_run(input, regex, |b| matches!(b, b' ' | b'\t'..=b'\r'))
            }
            Self::Digits(regex) => ascii_run(input, regex, |b| b.is_ascii_digit()),
            Self::Regex(regex) => regex_prefix(input, regex),
        }
    }
}

fn regex_prefix(input: &[u8], regex: &Regex) -> Option<usize> {
    let matched = regex.find(Input::new(input).anchored(Anchored::Yes))?;
    (!matched.is_empty()).then_some(matched.end())
}

/// Scan ASCII runs directly. A non-ASCII byte may extend a Unicode digit
/// or whitespace class, so defer to the compiled expression at that point.
fn ascii_run(input: &[u8], regex: &Regex, accepts: impl Fn(u8) -> bool) -> Option<usize> {
    let len = input
        .iter()
        .position(|&b| !accepts(b))
        .unwrap_or(input.len());
    if input.get(len).is_some_and(|b| !b.is_ascii()) {
        return regex_prefix(input, regex);
    }
    (len != 0).then_some(len)
}
