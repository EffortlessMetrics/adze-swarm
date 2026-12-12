//! Exact spellings whose generated matcher needs only the bounded input
//! view. A match returns a byte length and never moves the shared cursor.

use proc_macro2::TokenStream;
use quote::quote;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BytePattern {
    LowerIdentifier,
    LowerWord,
    Alphanumeric,
    PlainQuoted,
    // Empty markers require a nonempty line. Otherwise the first byte
    // must be one of the given comment markers and the rest can be empty.
    Line(&'static [u8]),
}

impl BytePattern {
    pub(super) fn from_regex(regex: &str) -> Option<Self> {
        match regex {
            r"[a-z][a-z0-9]*" => Some(Self::LowerIdentifier),
            r"[a-z_]+" => Some(Self::LowerWord),
            r"[a-zA-Z0-9]" => Some(Self::Alphanumeric),
            r#""[^"]*""# => Some(Self::PlainQuoted),
            r"#[^\r\n]*" | r"#[^\n\r]*" => Some(Self::Line(b"#")),
            r"[#;][^\n\r]*" | r"[#;][^\r\n]*" => Some(Self::Line(b"#;")),
            r"[^\n\r]+" | r"[^\r\n]+" => Some(Self::Line(b"")),
            _ => None,
        }
    }

    pub(super) fn max_length(self) -> usize {
        match self {
            Self::Alphanumeric => 1,
            _ => usize::MAX,
        }
    }

    pub(super) fn generate(self) -> TokenStream {
        match self {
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
                }
            },
            // No backslash escapes in "[^"]*". The escaped string matcher
            // would consume part of the next token for a trailing backslash.
            Self::PlainQuoted => quote! {
                if lexer_byte_at_rel(lexer, 0) != u32::from(b'"') {
                    return None;
                }
                let remaining = (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer));
                for pos in 1..remaining {
                    if lexer_byte_at_rel(lexer, pos) == u32::from(b'"') {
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
                    }
                    (len > 0).then_some(len)
                }
            }
        }
    }
}
