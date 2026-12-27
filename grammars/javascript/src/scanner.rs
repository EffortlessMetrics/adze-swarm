//! Finds missing semicolons, and `async` used as an ordinary name.

use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// The order in which the grammar declares its external tokens.
const AUTOMATIC_SEMICOLON: usize = 0;
const LINE_BREAK: usize = 1;
const ASYNC_NAME: usize = 2;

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
        let next = Next::find(lexer, 0)?;
        let token = if next.after_line_break && is_valid(LINE_BREAK) {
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
    starts_with(lexer, offset, word)
        && !lexer
            .lookahead_n(offset + word.len())
            .is_some_and(continues_name)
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
                    while !matches!(lexer.lookahead_n(next.offset), None | Some(b'\n' | b'\r')) {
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
                            _ => {}
                        }
                        next.offset += 1;
                    }
                    next.offset += 1;
                }
                _ => return Some(next),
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
