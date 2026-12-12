use adze::external_scanner::{ExternalScanner, Lexer};
use adze_python::scanner::{PythonScanner, TokenType};

struct MockLexer<'a> {
    input: &'a [u8],
    pos: usize,
    col: usize,
}
impl<'a> MockLexer<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            input,
            pos: 0,
            col: 0,
        }
    }
}
impl Lexer for MockLexer<'_> {
    fn lookahead(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }
    fn lookahead_n(&self, n: usize) -> Option<u8> {
        self.input.get(self.pos + n).copied()
    }
    fn advance(&mut self, n: usize) {
        for _ in 0..n {
            match self.input.get(self.pos) {
                Some(b'\n') => {
                    self.pos += 1;
                    self.col = 0;
                }
                Some(_) => {
                    self.pos += 1;
                    self.col += 1;
                }
                None => break,
            }
        }
    }
    fn mark_end(&mut self) {}
    fn column(&self) -> usize {
        self.col
    }
    fn is_eof(&self) -> bool {
        self.pos >= self.input.len()
    }
}

const INDENT_ONLY: [bool; 9] = [false, true, false, false, false, false, false, false, false];
const DEDENT_ONLY: [bool; 9] = [false, false, true, false, false, false, false, false, false];

fn push_indent(scanner: &mut PythonScanner, line: &[u8]) {
    let mut lexer = MockLexer::new(line);
    let result = scanner.scan(&mut lexer, &INDENT_ONLY);
    assert_eq!(result.map(|r| r.symbol), Some(TokenType::Indent as u16));
}

fn dedent_symbols(scanner: &mut PythonScanner, line: &[u8]) -> Vec<u16> {
    let mut lexer = MockLexer::new(line);
    let mut out = Vec::new();
    for _ in 0..8 {
        match scanner.scan(&mut lexer, &DEDENT_ONLY) {
            Some(r) => out.push(r.symbol),
            None => break,
        }
    }
    out
}

#[test]
fn test_multilevel_dedent_emits_one_dedent_per_level() {
    let mut scanner = PythonScanner::new();
    push_indent(&mut scanner, b"    x");
    push_indent(&mut scanner, b"        y");
    // Returning to column 0 must emit two Dedents (8 -> 4 -> 0), not one
    // Dedent that silently discards both stack levels.
    assert_eq!(
        dedent_symbols(&mut scanner, b"z"),
        vec![TokenType::Dedent as u16, TokenType::Dedent as u16]
    );
}

#[test]
fn test_eof_emits_pending_dedents_then_none() {
    let mut scanner = PythonScanner::new();
    push_indent(&mut scanner, b"    x");
    push_indent(&mut scanner, b"        y");
    assert_eq!(
        dedent_symbols(&mut scanner, b""),
        vec![TokenType::Dedent as u16, TokenType::Dedent as u16]
    );
}

#[test]
fn test_partial_dedent_emits_exactly_one_dedent() {
    let mut scanner = PythonScanner::new();
    push_indent(&mut scanner, b"    x");
    push_indent(&mut scanner, b"        y");
    // Dedenting 8 -> 4 is exactly one level.
    assert_eq!(
        dedent_symbols(&mut scanner, b"    z"),
        vec![TokenType::Dedent as u16]
    );
}

#[test]
fn test_pending_dedent_survives_serialize_roundtrip() {
    let mut scanner = PythonScanner::new();
    push_indent(&mut scanner, b"    x");
    push_indent(&mut scanner, b"        y");
    let mut lexer = MockLexer::new(b"z");
    assert_eq!(
        scanner.scan(&mut lexer, &DEDENT_ONLY).map(|r| r.symbol),
        Some(TokenType::Dedent as u16)
    );
    let mut buf = Vec::new();
    scanner.serialize(&mut buf);
    let mut restored = PythonScanner::new();
    restored.deserialize(&buf);
    assert_eq!(
        dedent_symbols(&mut restored, b"z"),
        vec![TokenType::Dedent as u16]
    );
}

#[test]
fn test_dedent_state_survives_serialize_roundtrip() {
    let mut scanner = PythonScanner::new();
    push_indent(&mut scanner, b"    x");
    push_indent(&mut scanner, b"        y");
    let mut buf = Vec::new();
    scanner.serialize(&mut buf);
    let mut restored = PythonScanner::new();
    restored.deserialize(&buf);
    assert_eq!(
        dedent_symbols(&mut restored, b""),
        vec![TokenType::Dedent as u16, TokenType::Dedent as u16]
    );
}
