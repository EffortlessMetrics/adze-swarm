//! Finds missing semicolons, and decides whether `async`, `static`, `get` and
//! `set` are keywords or names where that depends on a line break.

use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// The order in which the grammar declares its external tokens.
const AUTOMATIC_SEMICOLON: usize = 0;
const LINE_BREAK: usize = 1;
const ASYNC_NAME: usize = 2;
/// Class modifiers with the member that they modify on a later line.
const SPLIT_MODIFIERS: [(usize, &str); 3] = [(3, "static"), (4, "get"), (5, "set")];

/// The first two tokens have no length, so the text stays available to the lexer.
///
/// The language adds a semicolon where the next token does not fit. The
/// scanner cannot see which tokens fit, so it asks whether the next token can
/// continue an expression.
#[derive(Default)]
pub struct LineBreakScanner;

impl ExternalScanner for LineBreakScanner {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid: &[bool]) -> Option<ScanResult> {
        let is_valid = |token: usize| valid.get(token).copied().unwrap_or(false);
        if is_valid(ASYNC_NAME) && is_async_name(lexer) {
            return Some(ScanResult {
                symbol: ASYNC_NAME as u16,
                length: "async".len(),
            });
        }
        for (token, word) in SPLIT_MODIFIERS {
            if is_valid(token) && is_split_modifier(lexer, word) {
                return Some(ScanResult {
                    symbol: token as u16,
                    length: word.len(),
                });
            }
        }
        let next = Next::find(lexer, 0)?;
        // A semicolon on the next line still belongs to the statement.
        let written = lexer.lookahead_n(next.offset) == Some(b';');
        let token = if next.after_line_break && !written && is_valid(LINE_BREAK) {
            LINE_BREAK
        } else if is_valid(AUTOMATIC_SEMICOLON) && next.needs_semicolon(lexer) {
            AUTOMATIC_SEMICOLON
        } else {
            return None;
        };
        Some(ScanResult {
            symbol: token as u16,
            length: 0,
        })
    }

    fn serialize(&self, _buffer: &mut Vec<u8>) {}

    fn deserialize(&mut self, _buffer: &[u8]) {}
}

/// Whether `text` is at `offset`.
fn starts_with(lexer: &dyn Lexer, offset: usize, text: &str) -> bool {
    text.bytes()
        .enumerate()
        .all(|(ahead, byte)| lexer.lookahead_n(offset + ahead) == Some(byte))
}

/// Whether `word` is at `offset` and is not the start of a longer name.
fn is_word(lexer: &dyn Lexer, offset: usize, word: &str) -> bool {
    let end = offset + word.len();
    starts_with(lexer, offset, word)
        && (unicode_space(lexer, end).is_some()
            || !lexer.lookahead_n(end).is_some_and(continues_name))
}

fn continues_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'\\') || !byte.is_ascii()
}

/// Whether the input is at `async` and what follows rules out the keyword.
/// `async (x)` on one line may still become an arrow function, so it does not
/// count as a name.
fn is_async_name(lexer: &dyn Lexer) -> bool {
    if !is_word(lexer, 0, "async") {
        return false;
    }
    let Some(next) = Next::find(lexer, "async".len()) else {
        return false;
    };
    if next.after_line_break {
        return true;
    }
    match lexer.lookahead_n(next.offset) {
        Some(b'(') => false,
        Some(b'=') => !starts_with(lexer, next.offset, "=>"),
        Some(byte) if continues_name(byte) => ["in", "instanceof"]
            .iter()
            .any(|word| is_word(lexer, next.offset, word)),
        _ => true,
    }
}

/// Whether the input is at `word`, a line break and the start of a member that
/// `word` can modify.
fn is_split_modifier(lexer: &dyn Lexer, word: &str) -> bool {
    if !is_word(lexer, 0, word) {
        return false;
    }
    let Some(next) = Next::find(lexer, word.len()) else {
        return false;
    };
    let byte = |ahead| lexer.lookahead_n(next.offset + ahead);
    next.after_line_break
        && match byte(0) {
            Some(b'[' | b'#' | b'"' | b'\'') => true,
            // `static { }` is a block and `static *name() {}` a generator.
            Some(b'{' | b'*') => word == "static",
            Some(b'.') => byte(1).is_some_and(|digit| digit.is_ascii_digit()),
            Some(first) => continues_name(first),
            None => false,
        }
}

/// The length of the space at `offset` that is outside ASCII, and whether it is
/// a line break. This is the `UnicodeWhitespace` token of the grammar.
fn unicode_space(lexer: &dyn Lexer, offset: usize) -> Option<(usize, bool)> {
    let byte = |ahead| lexer.lookahead_n(offset + ahead);
    match (byte(0)?, byte(1)?) {
        (0xc2, 0xa0) => Some((2, false)),
        first_two => match (first_two, byte(2)?) {
            ((0xe2, 0x80), 0xa8 | 0xa9) => Some((3, true)),
            ((0xe2, 0x80), 0x80..=0x8a | 0xaf)
            | ((0xe1, 0x9a), 0x80)
            | ((0xe2, 0x81), 0x9f)
            | ((0xe3, 0x80), 0x80)
            | ((0xef, 0xbb), 0xbf) => Some((3, false)),
            _ => None,
        },
    }
}

/// The position of the next token.
struct Next {
    offset: usize,
    after_line_break: bool,
}

impl Next {
    /// Look past whitespace and comments from `offset` on. `None` if a comment
    /// has no end.
    fn find(lexer: &dyn Lexer, offset: usize) -> Option<Self> {
        let mut next = Self {
            offset,
            after_line_break: false,
        };
        loop {
            let byte = |ahead| lexer.lookahead_n(next.offset + ahead);
            match byte(0) {
                Some(b'\n' | b'\r') => next.after_line_break = true,
                Some(b' ' | b'\t' | 0x0b | 0x0c) => {}
                Some(b'/') if byte(1) == Some(b'/') => {
                    next.offset += 2;
                    while !matches!(lexer.lookahead_n(next.offset), None | Some(b'\n' | b'\r'))
                        && !matches!(unicode_space(lexer, next.offset), Some((_, true)))
                    {
                        next.offset += 1;
                    }
                    continue;
                }
                Some(b'/') if byte(1) == Some(b'*') => {
                    next.offset += 2;
                    loop {
                        match lexer.lookahead_n(next.offset)? {
                            b'*' if lexer.lookahead_n(next.offset + 1) == Some(b'/') => break,
                            b'\n' | b'\r' => next.after_line_break = true,
                            _ => {
                                if let Some((_, true)) = unicode_space(lexer, next.offset) {
                                    next.after_line_break = true;
                                }
                            }
                        }
                        next.offset += 1;
                    }
                    next.offset += 1;
                }
                _ => {
                    let Some((length, line_break)) = unicode_space(lexer, next.offset) else {
                        return Some(next);
                    };
                    next.offset += length;
                    next.after_line_break |= line_break;
                    continue;
                }
            }
            next.offset += 1;
        }
    }

    fn needs_semicolon(&self, lexer: &dyn Lexer) -> bool {
        let byte = |ahead| lexer.lookahead_n(self.offset + ahead);
        let Some(first) = byte(0) else {
            return true;
        };
        if first == b'}' {
            return true;
        }
        if !self.after_line_break {
            return false;
        }
        match first {
            b'`' | b',' | b':' | b';' | b'*' | b'%' | b'>' | b'<' | b'=' | b'[' | b'(' | b')'
            | b']' | b'?' | b'^' | b'|' | b'&' | b'/' => false,
            // `.5` starts a value and `.name` does not.
            b'.' => byte(1).is_some_and(|digit| digit.is_ascii_digit()),
            // `++` after a line break belongs to the next statement.
            b'+' | b'-' => byte(1) == Some(first),
            b'!' => byte(1) != Some(b'='),
            b'i' => !["in", "instanceof"]
                .iter()
                .any(|word| is_word(lexer, self.offset, word)),
            _ => true,
        }
    }
}
