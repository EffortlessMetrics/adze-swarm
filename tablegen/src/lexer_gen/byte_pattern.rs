//! Token patterns whose generated matcher needs only the bounded input
//! view. A match returns a byte length and never moves the shared cursor.

use proc_macro2::TokenStream;
use quote::quote;
use regex_syntax::hir::{Class, HirKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BytePattern {
    AsciiClass { mask: u128, repeated: bool },
    Fraction { required: bool },
    LowerIdentifier,
    LowerWord,
    Alphanumeric,
    PlainQuoted,
    EitherPlainQuote,
    BlockComment,
    // Empty markers require a nonempty line. Otherwise the first byte
    // must be one of the given comment markers and the rest can be empty.
    Line(&'static [u8]),
}

impl BytePattern {
    pub(super) fn from_regex(regex: &str) -> Option<Self> {
        match regex {
            r"/\*[^*]*\*+(?:[^/*][^*]*\*+)*/" => Some(Self::BlockComment),
            r"[0-9]+(\.[0-9]+)?" | r"\d+(\.\d+)?" | r"\d+(?:\.\d+)?" => {
                Some(Self::Fraction { required: false })
            }
            r"[0-9]+\.[0-9]+" | r"\d+\.\d+" => Some(Self::Fraction { required: true }),
            r"[a-z][a-z0-9]*" => Some(Self::LowerIdentifier),
            r"[a-z_]+" => Some(Self::LowerWord),
            r"[a-zA-Z0-9]" => Some(Self::Alphanumeric),
            r#""[^"]*""# => Some(Self::PlainQuoted),
            r#""[^"]*"|'[^']*'"# => Some(Self::EitherPlainQuote),
            r"#[^\r\n]*" | r"#[^\n\r]*" => Some(Self::Line(b"#")),
            r"[#;][^\n\r]*" | r"[#;][^\r\n]*" => Some(Self::Line(b"#;")),
            r"[^\n\r]+" | r"[^\r\n]+" => Some(Self::Line(b"")),
            _ => None,
        }
    }

    /// Lower a single ASCII class or a greedy run at generation time.
    /// Let regex-syntax resolve ranges, escapes and set operations. Inspect
    /// the entire expression so a compound pattern cannot become a prefix.
    pub(super) fn ascii_class(regex: &str) -> Option<Self> {
        if !regex.starts_with('[') || !(regex.ends_with(']') || regex.ends_with("]+")) {
            return None;
        }
        let hir = regex_syntax::Parser::new().parse(regex).ok()?;
        let (kind, repeated) = match hir.kind() {
            HirKind::Repetition(rep) if rep.min == 1 && rep.max.is_none() && rep.greedy => {
                (rep.sub.kind(), true)
            }
            kind => (kind, false),
        };
        let mut mask = 0u128;
        match kind {
            // The parser simplifies singleton classes to literal bytes.
            HirKind::Literal(lit) if lit.0.len() == 1 && lit.0[0].is_ascii() => {
                mask = 1u128 << lit.0[0];
            }
            HirKind::Class(Class::Unicode(class)) => {
                for range in class.iter() {
                    if !range.end().is_ascii() {
                        return None;
                    }
                    for byte in range.start() as u8..=range.end() as u8 {
                        mask |= 1u128 << byte;
                    }
                }
            }
            _ => return None,
        }
        (mask != 0).then_some(Self::AsciiClass { mask, repeated })
    }

    pub(super) fn max_length(self) -> usize {
        match self {
            Self::Alphanumeric
            | Self::AsciiClass {
                repeated: false, ..
            } => 1,
            _ => usize::MAX,
        }
    }

    pub(super) fn generate(self, stop: Option<&TokenStream>) -> TokenStream {
        match self {
            Self::AsciiClass { mask, repeated } => {
                // A class may contain NUL, which is also the byte reader's
                // EOF sentinel. Check the actual input bound before reading.
                let limit = if repeated {
                    quote! { remaining }
                } else {
                    quote! { remaining.min(1) }
                };
                quote! {
                    let remaining = (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer));
                    let mut len = 0usize;
                    while len < #limit {
                        let byte = lexer_byte_at_rel(lexer, len);
                        if byte >= 128 || (#mask & (1u128 << byte)) == 0 {
                            break;
                        }
                        len += 1;
                        #stop
                    }
                    (len > 0).then_some(len)
                }
            }
            Self::Fraction { required } => {
                // An optional fraction already accepts the integer prefix.
                // A required fraction needs the dot and at least one digit
                // before a longer match can rule out a literal.
                let integer_stop = if required { None } else { stop };
                let integer = if required {
                    quote! { None }
                } else {
                    quote! { Some(len) }
                };
                quote! {
                    let mut len = 0usize;
                    while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_digit() {
                        len += 1;
                        #integer_stop
                    }
                    if len == 0 { return None; }
                    if lexer_byte_at_rel(lexer, len) != u32::from(b'.')
                        || !(lexer_byte_at_rel(lexer, len + 1) as u8).is_ascii_digit() {
                        return #integer;
                    }
                    len += 2;
                    #stop
                    while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_digit() {
                        len += 1;
                        #stop
                    }
                    Some(len)
                }
            }
            Self::Alphanumeric => quote! {
                (lexer_byte_at_rel(lexer, 0) as u8).is_ascii_alphanumeric().then_some(1usize)
            },
            Self::LowerWord => quote! {
                let mut len = 0usize;
                loop {
                    let byte = lexer_byte_at_rel(lexer, len) as u8;
                    if !byte.is_ascii_lowercase() && byte != b'_' {
                        return (len > 0).then_some(len);
                    }
                    len += 1;
                    #stop
                }
            },
            Self::LowerIdentifier => quote! {
                if !(lexer_byte_at_rel(lexer, 0) as u8).is_ascii_lowercase() {
                    return None;
                }
                let mut len = 1usize;
                loop {
                    let next = lexer_byte_at_rel(lexer, len) as u8;
                    if !(next.is_ascii_lowercase() || next.is_ascii_digit()) {
                        return Some(len);
                    }
                    len += 1;
                    #stop
                }
            },
            // No backslash escapes in "[^"]*". The escaped string matcher
            // would consume part of the next token for a trailing backslash.
            Self::PlainQuoted | Self::EitherPlainQuote => {
                // Do not interpolate the bool into the condition: a literal
                // `true &&` / `false &&` trips clippy::nonminimal_bool in
                // every generated parser that compiles this matcher.
                let delimiter_check = if matches!(self, Self::EitherPlainQuote) {
                    quote! { delimiter != u32::from(b'"') && delimiter != u32::from(b'\'') }
                } else {
                    quote! { delimiter != u32::from(b'"') }
                };
                quote! {
                    let delimiter = lexer_byte_at_rel(lexer, 0);
                    if #delimiter_check {
                        return None;
                    }
                    let remaining = (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer));
                    for pos in 1..remaining {
                        if lexer_byte_at_rel(lexer, pos) == delimiter {
                            return Some(pos + 1);
                        }
                    }
                    None
                }
            }
            // This spelling excludes */ from the body. Consume the
            // first terminator, including the final two bytes of **/.
            Self::BlockComment => quote! {
                if lexer_byte_at_rel(lexer, 0) != u32::from(b'/')
                    || lexer_byte_at_rel(lexer, 1) != u32::from(b'*')
                    || !lexer_has(lexer, 4) {
                    return None;
                }
                let remaining = (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer));
                for pos in 3..remaining {
                    // Read `pos` first, so that an unclosed comment is known
                    // to depend on the whole rest of the input.
                    if lexer_byte_at_rel(lexer, pos) == u32::from(b'/')
                        && lexer_byte_at_rel(lexer, pos - 1) == u32::from(b'*') {
                        return Some(pos + 1);
                    }
                }
                None
            },
            Self::Line(markers) => {
                let check_marker = if markers.is_empty() {
                    quote! {}
                } else {
                    let markers = markers.iter().map(|byte| u32::from(*byte));
                    quote! {
                        if !matches!(lexer_byte_at_rel(lexer, 0), #(#markers)|*) {
                            return None;
                        }
                    }
                };
                quote! {
                    #check_marker
                    let mut len = 0usize;
                    let remaining = (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer));
                    while len < remaining {
                        let byte = lexer_byte_at_rel(lexer, len);
                        if byte == u32::from(b'\r') || byte == u32::from(b'\n') {
                            break;
                        }
                        len += 1;
                        #stop
                    }
                    (len > 0).then_some(len)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ascii_classes_lower_exact_sets_and_lengths() {
        for (regex, expected, repeated) in [
            (r"[A-Z]+", b"ABCDEFGHIJKLMNOPQRSTUVWXYZ".as_slice(), true),
            (r"[a-cX-Z]", b"abcXYZ", false),
            (r"[-a-c_]+", b"-abc_", true),
            (r"[\]\-\\]", b"]-\\", false),
            (r"[[a-f]&&[c-z]]+", b"cdef", true),
            (r"[\x00-\x02\x7f]", b"\0\x01\x02\x7f", false),
            (r"[x]", b"x", false),
            (r"[0-9a-f]+", b"0123456789abcdef", true),
        ] {
            let mask = expected.iter().fold(0u128, |mask, b| mask | 1u128 << b);
            let class = BytePattern::ascii_class(regex).unwrap();
            assert_eq!(class, BytePattern::AsciiClass { mask, repeated }, "{regex}");
            assert_eq!(class.max_length(), if repeated { usize::MAX } else { 1 });
        }
    }

    #[test]
    fn test_quoted_matchers_do_not_emit_literal_bool_conditions() {
        // Generated parsers are compiled with -D warnings by consumers;
        // a literal `true &&` / `false &&` fails clippy::nonminimal_bool.
        for pattern in [BytePattern::PlainQuoted, BytePattern::EitherPlainQuote] {
            let generated = pattern.generate(None).to_string();
            assert!(!generated.contains("true &&"), "{generated}");
            assert!(!generated.contains("false &&"), "{generated}");
        }
        let either = BytePattern::EitherPlainQuote.generate(None).to_string();
        assert!(
            either.contains("delimiter != u32 :: from (b'\"')"),
            "{either}"
        );
    }

    #[test]
    fn test_ascii_classes_reject_non_ascii_nullable_and_compound_patterns() {
        for regex in [
            r"[^\n]",
            r"[A-Za-zé]",
            r"[\d]+",
            r"[\x80]",
            r"[X]*",
            r"[a]?",
            r"[a-z]{1,3}",
            r"[ab]+?",
            r"[a][b]",
            r"[a]|[b]+",
            r"[a-z]+[0-9]+",
            r"[z-a]",
            r"[a&&b]",
            r"[]",
            r"[",
            r"",
            r"\w+",
        ] {
            assert_eq!(BytePattern::ascii_class(regex), None, "{regex}");
        }
    }
}
