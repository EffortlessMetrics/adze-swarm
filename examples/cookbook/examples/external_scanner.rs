//! Find nested `/* ... */` block comments with a Rust external scanner and
//! report their UTF-8 byte ranges. External scanners are Experimental. This
//! example drives the scanner through the scanner registry and the lexer
//! adapter. It does not connect the scanner to a generated grammar.
//! The sample line has comments at 2..31 and 34..45.
//! Run the four tests with
//! `cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features external-scanner --example external_scanner`.
//! Run from the checkout with
//! `cargo run --manifest-path examples/cookbook/Cargo.toml --features external-scanner --example external_scanner`.

use adze::external_scanner::adapter::TSLexerAdapter;
use adze::scanner_registry::ScannerRegistry;
use std::ops::Range;
use std::process::ExitCode;

// ANCHOR: scanner
use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// Position of the block comment in the grammar's list of external tokens.
const BLOCK_COMMENT: u16 = 0;

#[derive(Default)]
struct NestedComment;

impl ExternalScanner for NestedComment {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid_symbols: &[bool]) -> Option<ScanResult> {
        // The parser lists which external tokens it can accept here.
        if valid_symbols.get(usize::from(BLOCK_COMMENT)) != Some(&true) {
            return None;
        }
        let mut depth = 0_usize;
        let mut length = 0_usize;
        loop {
            // End of input inside a comment returns `None`: no token.
            let width = match (lexer.lookahead_n(0)?, lexer.lookahead_n(1)) {
                (b'/', Some(b'*')) => {
                    depth += 1;
                    2
                }
                (b'*', Some(b'/')) if depth > 0 => {
                    depth -= 1;
                    2
                }
                // Look before advancing. Nothing is consumed on a mismatch.
                _ if depth == 0 => return None,
                // One step over CRLF consumes both bytes.
                (b'\r', Some(b'\n')) => 2,
                _ => 1,
            };
            lexer.advance(width);
            length += width;
            if depth == 0 {
                lexer.mark_end();
                return Some(ScanResult {
                    symbol: BLOCK_COMMENT,
                    length,
                });
            }
        }
    }

    // The depth never outlives one token, so there is no state to save.
    fn serialize(&self, _buffer: &mut Vec<u8>) {}

    fn deserialize(&mut self, _buffer: &[u8]) {}
}
// ANCHOR_END: scanner

/// The grammar name that a parser would use to look up the scanner.
const LANGUAGE: &str = "cookbook_comments";

fn line_starts(source: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(source.match_indices('\n').map(|(newline, _)| newline + 1))
        .collect()
}

// ANCHOR: drive
fn block_comments(source: &str) -> Result<Vec<Range<usize>>, String> {
    let mut registry = ScannerRegistry::new();
    registry.register_rust_scanner::<NestedComment>(LANGUAGE);
    let mut scanner = registry
        .create_scanner(LANGUAGE)
        .ok_or("no scanner registered for this grammar")?;

    let bytes = source.as_bytes();
    let lines = line_starts(source);
    let mut comments = Vec::new();
    // One lexer serves the whole input, so its line and column tracking
    // never recounts text it has already passed.
    let whole_source = std::iter::once(0..bytes.len()).collect();
    let mut lexer = TSLexerAdapter::new(bytes, 0, &lines, whole_source);
    let mut at = 0;
    // Only a `/*` can start this token, so jump to the next one.
    while let Some(offset) = source.get(at..).and_then(|rest| rest.find("/*")) {
        // Skip the text before the opener and start a new token there.
        lexer.skip_bytes(offset);
        at += offset;
        let Some(token) = scanner.scan(&mut lexer, &[true]) else {
            return Err(format!(
                "unterminated block comment at bytes {at}..{}",
                bytes.len()
            ));
        };
        comments.push(at..at + token.length);
        at += token.length;
    }
    Ok(comments)
}
// ANCHOR_END: drive

fn run(source: &str) -> Result<(), String> {
    let comments = block_comments(source)?;
    for range in &comments {
        let text = source.get(range.clone()).ok_or("invalid comment range")?;
        println!("{range:?} {text}");
    }
    println!("{} comments", comments.len());
    Ok(())
}

fn main() -> ExitCode {
    let source = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "a /* one /* two */ still one */ b /* three */".to_string());
    match run(&source) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookbook_external_scanner_finds_nested_comments_and_their_ranges() {
        let source = "a /* one /* two */ still one */ b /* three */";
        assert_eq!(block_comments(source).unwrap(), [2..31, 34..45]);
        assert_eq!(source.get(2..31), Some("/* one /* two */ still one */"));
        // A scan that stopped at the first `*/` would end at byte 18.
        assert_eq!(source.get(2..18), Some("/* one /* two */"));

        assert!(block_comments("no comments / * here").unwrap().is_empty());
        assert_eq!(block_comments("/**/").unwrap(), [0..4]);
        // A stray closing delimiter is left for the grammar's own tokens.
        assert_eq!(block_comments("*/ /* x */").unwrap(), [3..10]);
        // Multibyte text and CRLF count as bytes.
        assert_eq!(block_comments("λ /* é\r\n */").unwrap(), [3..13]);
    }

    #[test]
    fn cookbook_external_scanner_keeps_exact_ranges_on_one_long_line() {
        // Adjacent comments, then plain text, then a comment after CRLF.
        let count = 50_000;
        let mut source = "/**/".repeat(count);
        source.push_str(&"é ".repeat(count));
        source.push_str("\r\n/* end */");
        let comments = block_comments(&source).unwrap();
        assert_eq!(comments.len(), count + 1);
        assert_eq!(comments.first(), Some(&(0..4)));
        assert_eq!(comments.get(count - 1), Some(&(4 * count - 4..4 * count)));
        let last = comments.last().unwrap().clone();
        assert_eq!(last, source.len() - 9..source.len());
        assert_eq!(source.get(last), Some("/* end */"));
    }

    #[test]
    fn cookbook_external_scanner_reports_an_unterminated_comment() {
        let message = block_comments("ok /* open /* closed */").unwrap_err();
        assert_eq!(message, "unterminated block comment at bytes 3..23");
        assert!(run("/*").is_err());
    }

    #[test]
    fn cookbook_external_scanner_respects_valid_symbols_and_marks_the_token_end() {
        let source = "/* a\r\n */ b";
        let lines = line_starts(source);
        let whole: Vec<_> = std::iter::once(0..source.len()).collect();
        let mut scanner = NestedComment;

        // The comment is not valid in this parser state. Nothing is consumed.
        let mut lexer = TSLexerAdapter::new(source.as_bytes(), 0, &lines, whole.clone());
        assert_eq!(scanner.scan(&mut lexer, &[false]), None);
        assert_eq!(scanner.scan(&mut lexer, &[]), None);
        assert_eq!(lexer.lookahead(), Some(b'/'));
        assert_eq!(lexer.get_marked_length(), 0);

        // Where it is valid, the reported length matches the marked end.
        let token = scanner.scan(&mut lexer, &[true]).unwrap();
        assert_eq!(
            token,
            ScanResult {
                symbol: BLOCK_COMMENT,
                length: 9
            }
        );
        assert_eq!(lexer.get_marked_length(), 9);
        assert_eq!(lexer.lookahead(), Some(b' '));

        // Ordinary text is not a comment. The lexer stays where it was.
        let mut lexer = TSLexerAdapter::new(source.as_bytes(), 10, &lines, whole);
        assert_eq!(scanner.scan(&mut lexer, &[true]), None);
        assert_eq!(lexer.lookahead(), Some(b'b'));
    }
}
