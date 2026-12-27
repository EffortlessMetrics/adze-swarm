//! Shared consuming prefix matcher. Token priority belongs to each lexer.
use adze_ir::TokenPattern;
use adze_tablegen::lexer_gen::ascii_shorthand_classes;
use regex_automata::{Anchored, Input, meta::Regex, util::syntax};

pub(crate) enum CompiledPattern {
    Literal(Vec<u8>),
    AsciiIdentifier,
    Whitespace,
    Digits,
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
            TokenPattern::Regex(pattern) if pattern == r"\s+" => Some(Self::Whitespace),
            TokenPattern::Regex(pattern) if pattern == r"\d+" => Some(Self::Digits),
            TokenPattern::Regex(pattern) => {
                // Generated lexers read `\d`, `\w` and `\s` as ASCII too.
                let pattern = ascii_shorthand_classes(pattern)?;
                // Match regex::bytes compilation limits. Anchor the search
                // input: wrapping the expression can change extended-mode
                // comments or turn a malformed group into a valid pattern.
                Regex::builder()
                    .configure(
                        Regex::config()
                            .utf8_empty(false)
                            .nfa_size_limit(Some(10 << 20))
                            .hybrid_cache_capacity(2 << 20),
                    )
                    .syntax(syntax::Config::new().utf8(false))
                    .build(&pattern)
                    .ok()
                    .map(Self::Regex)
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
            Self::Whitespace => ascii_run(input, |b| matches!(b, b' ' | b'\t'..=b'\r')),
            Self::Digits => ascii_run(input, |b| b.is_ascii_digit()),
            Self::Regex(regex) => regex_prefix(input, regex),
        }
    }
}

fn regex_prefix(input: &[u8], regex: &Regex) -> Option<usize> {
    let matched = regex.find(Input::new(input).anchored(Anchored::Yes))?;
    (!matched.is_empty()).then_some(matched.end())
}

/// Length of the leading run of accepted bytes, if there is one.
fn ascii_run(input: &[u8], accepts: impl Fn(u8) -> bool) -> Option<usize> {
    let len = input
        .iter()
        .position(|&b| !accepts(b))
        .unwrap_or(input.len());
    (len != 0).then_some(len)
}
