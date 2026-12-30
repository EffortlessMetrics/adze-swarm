//! Parse words separated by nested `/* ... */` block comments. A Rust external
//! scanner named in the grammar recognizes the comments. External scanners are
//! Experimental. The sample line has comments at 2..31 and 34..45.
//! Run the five tests with
//! `cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features external-scanner --example external_scanner`.
//! Run from the checkout with
//! `cargo run --manifest-path examples/cookbook/Cargo.toml --example external_scanner`.

use adze::document::{AdzeDocument, ParseOutcome};
use adze::errors::ParseError;
use adze_cookbook::comments;
use std::error::Error;
use std::ops::Range;
use std::process::ExitCode;

/// Byte range of each comment node, in source order.
fn comment_ranges(document: &AdzeDocument) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.kind_name() == Some("Comment") {
            ranges.push(node.byte_range());
        }
        pending.extend((0..node.child_count()).rev().filter_map(|i| node.child(i)));
    }
    ranges
}

fn run(source: &str) -> Result<(), Box<dyn Error>> {
    let describe = |errors: Vec<ParseError>| {
        errors
            .first()
            .map(|error| error.display_with_source(source).to_string())
            .unwrap_or_else(|| "Could not parse the words".to_string())
    };
    let document = comments::parse_document(source).map_err(describe)?;
    if document.outcome() != ParseOutcome::Complete {
        return Err(document
            .diagnostics()
            .first()
            .map(|error| error.display_with_source(source).to_string())
            .unwrap_or_else(|| "Incomplete input".to_string())
            .into());
    }

    let words = document.ast::<comments::Words>().map_err(describe)?.words;
    let words: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    println!("words: {}", words.join(" "));
    for range in comment_ranges(&document) {
        let text = document
            .source_slice(range.clone())
            .ok_or("invalid comment range")?;
        println!("{range:?} {text}");
    }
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

    /// The words and comment ranges of valid input. `parse` must agree.
    fn parsed(source: &str) -> (Vec<String>, Vec<Range<usize>>) {
        let document = comments::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.diagnostics().is_empty());
        let ast = document.ast::<comments::Words>().unwrap();
        assert_eq!(comments::parse(source).unwrap(), ast);
        let words = ast.words.into_iter().map(|word| word.text).collect();
        (words, comment_ranges(&document))
    }

    #[test]
    fn cookbook_external_scanner_finds_nested_comments_and_their_ranges() {
        let source = "a /* one /* two */ still one */ b /* three */";
        let (words, comments) = parsed(source);
        assert_eq!(words, ["a", "b"]);
        // A scan that stopped at the first `*/` would end at byte 18.
        assert_eq!(comments, [2..31, 34..45]);

        // Comments can lead, touch each other and separate two words.
        let (words, comments) = parsed("/**//* x */ab/**/cd");
        assert_eq!(words, ["ab", "cd"]);
        assert_eq!(comments, [0..4, 4..11, 13..17]);
        // Multibyte text and CRLF count as bytes.
        assert_eq!(parsed("a /* é\r\n */ b").1, [2..12]);
        assert!(parsed("a b").1.is_empty());
    }

    #[test]
    fn cookbook_external_scanner_keeps_exact_ranges_on_one_long_line() {
        // Adjacent comments, then words, then a comment after CRLF.
        let count = 10_000;
        let mut source = "/**/".repeat(count);
        source.push_str(&"ab ".repeat(count));
        source.push_str("\r\n/* end */");
        let (words, comments) = parsed(&source);
        assert_eq!(words.len(), count);
        assert_eq!(comments.len(), count + 1);
        assert_eq!(comments.first(), Some(&(0..4)));
        assert_eq!(comments.get(count - 1), Some(&(4 * count - 4..4 * count)));
        let last = comments.last().unwrap().clone();
        assert_eq!(last, source.len() - 9..source.len());
        assert_eq!(source.get(last), Some("/* end */"));
    }

    #[test]
    fn cookbook_external_scanner_reports_an_unterminated_comment() {
        let source = "ok /* open /* closed */";
        assert!(comments::parse(source).is_err());
        let document = comments::parse_document(source).unwrap();
        assert_ne!(document.outcome(), ParseOutcome::Complete);
        assert_eq!(document.diagnostics()[0].byte_span(), 3..5);
        let message = run(source).unwrap_err().to_string();
        assert!(message.contains("bytes 3..5"), "{message}");
        // A comment alone has no word, and `*/` needs an opener.
        for source in ["/* only */", "a */ b", "/*"] {
            assert!(comments::parse(source).is_err(), "{source:?}");
        }
    }

    #[test]
    fn cookbook_external_scanner_continues_after_a_syntax_error() {
        let document = comments::parse_document("a ? /* c /* d */ */ b").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Recovered);
        let errors: Vec<_> = document
            .diagnostics()
            .iter()
            .map(|error| error.byte_span())
            .collect();
        assert_eq!(errors, [2..3]);
        assert_eq!(comment_ranges(&document), [4..19]);
    }

    #[test]
    #[cfg(feature = "external-scanner")]
    fn cookbook_external_scanner_respects_valid_symbols_and_marks_the_token_end() {
        use adze::external_scanner::adapter::TSLexerAdapter;
        use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

        let source = "/* a\r\n */ b";
        let lines = [0, 6];
        let whole: Vec<_> = std::iter::once(0..source.len()).collect();
        let mut scanner = adze_cookbook::NestedComment;

        // The comment is not valid in this parser state. Nothing is consumed.
        let mut lexer = TSLexerAdapter::new(source.as_bytes(), 0, &lines, whole.clone());
        assert_eq!(scanner.scan(&mut lexer, &[false]), None);
        assert_eq!(scanner.scan(&mut lexer, &[]), None);
        assert_eq!(lexer.lookahead(), Some(b'/'));
        assert_eq!(lexer.get_marked_length(), 0);

        // Where it is valid, the reported length matches the marked end.
        let token = scanner.scan(&mut lexer, &[true]).unwrap();
        let expected = ScanResult {
            symbol: 0,
            length: 9,
        };
        assert_eq!(token, expected);
        assert_eq!(lexer.get_marked_length(), 9);
        assert_eq!(lexer.lookahead(), Some(b' '));

        // Ordinary text is not a comment. The lexer stays where it was.
        let mut lexer = TSLexerAdapter::new(source.as_bytes(), 10, &lines, whole);
        assert_eq!(scanner.scan(&mut lexer, &[true]), None);
        assert_eq!(lexer.lookahead(), Some(b'b'));
    }
}
