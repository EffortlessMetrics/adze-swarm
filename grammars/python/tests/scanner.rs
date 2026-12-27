//! The scanner's own tokens, without the generated parser.

use adze::external_scanner::{ExternalScanner, Lexer};
use adze_python::scanner::{PythonScanner, TOKEN_COUNT, TokenType};

/// The input that is left at one position of the source.
struct Input<'a> {
    source: &'a [u8],
    at: usize,
}

impl Lexer for Input<'_> {
    fn lookahead(&self) -> Option<u8> {
        self.lookahead_n(0)
    }
    fn lookahead_n(&self, n: usize) -> Option<u8> {
        self.source.get(self.at + n).copied()
    }
    fn advance(&mut self, n: usize) {
        self.at += n;
    }
    fn mark_end(&mut self) {}
    fn column(&self) -> usize {
        let line = self.source[..self.at].iter().rev();
        line.take_while(|&&byte| byte != b'\n').count()
    }
    fn is_eof(&self) -> bool {
        self.lookahead().is_none()
    }
}

fn scan(
    scanner: &mut PythonScanner,
    source: &str,
    at: usize,
    valid: &[TokenType],
) -> Option<(u16, usize)> {
    let mut mask = [false; TOKEN_COUNT];
    for &token in valid {
        mask[token as usize] = true;
    }
    let mut input = Input {
        source: source.as_bytes(),
        at,
    };
    let result = scanner.scan(&mut input, &mask)?;
    Some((result.symbol, result.length))
}

/// Restore the scanner from its saved state, as the parser does.
fn reload(scanner: &PythonScanner) -> PythonScanner {
    let mut state = Vec::new();
    scanner.serialize(&mut state);
    let mut restored = PythonScanner::new();
    restored.deserialize(&state);
    restored
}

use TokenType::{Dedent, FStringEnd, FStringStart, FStringText, Indent, UnexpectedIndentation};

#[test]
fn each_closed_block_gives_one_dedent() {
    let source = "a\n  b\n    c\nd";
    let mut scanner = PythonScanner::new();
    let block = [Indent, Dedent, UnexpectedIndentation];
    let indent = Some((Indent as u16, 0));
    let dedent = Some((Dedent as u16, 0));
    assert_eq!(scan(&mut scanner, source, 2, &block), indent);
    assert_eq!(scan(&mut scanner, source, 6, &block), indent);
    for at in [12, source.len()] {
        let mut scanner = reload(&scanner);
        assert_eq!(scan(&mut scanner, source, at, &block), dedent);
        scanner = reload(&scanner);
        assert_eq!(scan(&mut scanner, source, at, &block), dedent);
        assert_eq!(scan(&mut scanner, source, at, &block), None);
    }
}

#[test]
fn a_line_between_two_blocks_is_unexpected() {
    let source = "a\n    b\n  c";
    let mut scanner = PythonScanner::new();
    let block = [Indent, Dedent, UnexpectedIndentation];
    scan(&mut scanner, source, 2, &block);
    assert_eq!(
        scan(&mut scanner, source, 8, &block),
        Some((UnexpectedIndentation as u16, 0))
    );
}

#[test]
fn a_nested_format_string_keeps_the_outer_quote() {
    let source = r#"f"a{f'b'}c""#;
    let start = |width| Some((FStringStart as u16, width));
    let text = Some((FStringText as u16, 1));
    let end = Some((FStringEnd as u16, 1));
    let body = [FStringText, FStringEnd];
    let mut scanner = PythonScanner::new();
    for (at, valid, expected) in [
        (0, &[FStringStart][..], start(2)),
        (2, &body, text),
        (4, &[FStringStart], start(2)),
        (6, &body, text),
        (7, &body, end),
        (9, &body, text),
        (10, &body, end),
    ] {
        scanner = reload(&scanner);
        assert_eq!(scan(&mut scanner, source, at, valid), expected, "byte {at}");
    }
}
