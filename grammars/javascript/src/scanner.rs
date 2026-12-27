//! Finds the places where JavaScript adds a missing semicolon.

use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// The order in which the grammar declares its external tokens.
const AUTOMATIC_SEMICOLON: usize = 0;
const LINE_BREAK: usize = 1;

/// Both tokens have no length, so the text stays available to the lexer.
///
/// The language adds a semicolon where the next token does not fit. The
/// scanner cannot see which tokens fit, so it asks whether the next token can
/// continue an expression.
#[derive(Default)]
pub struct LineBreakScanner;

impl ExternalScanner for LineBreakScanner {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid: &[bool]) -> Option<ScanResult> {
        let is_valid = |token: usize| valid.get(token).copied().unwrap_or(false);
        let next = Next::find(lexer)?;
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

/// The position of the next token.
struct Next {
    offset: usize,
    after_line_break: bool,
}

impl Next {
    /// Look past whitespace and comments. `None` if a comment has no end.
    fn find(lexer: &dyn Lexer) -> Option<Self> {
        let mut next = Self {
            offset: 0,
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
            b'i' => !["in", "instanceof"].iter().any(|word| {
                word.bytes()
                    .map(Some)
                    .enumerate()
                    .all(|(ahead, letter)| byte(ahead) == letter)
                    && !byte(word.len()).is_some_and(|next| {
                        next.is_ascii_alphanumeric() || matches!(next, b'_' | b'$')
                    })
            }),
            _ => true,
        }
    }
}
