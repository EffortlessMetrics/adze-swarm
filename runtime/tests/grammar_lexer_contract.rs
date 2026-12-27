//! The grammar lexer consumes exact byte prefixes. Only EOF may be empty.
use adze::lexer::{ErrorRecoveringLexer, ErrorRecoveryMode, GrammarLexer};
use adze_ir::{SymbolId, TokenPattern};

fn regex(pattern: &str) -> TokenPattern {
    TokenPattern::Regex(pattern.to_owned())
}

fn literal(text: &str) -> TokenPattern {
    TokenPattern::String(text.to_owned())
}

#[test]
fn test_checked_tokens_distinguish_a_bad_byte_after_trivia_from_eof() {
    let mut lexer = GrammarLexer::new(&[
        (SymbolId(1), regex(r"\p{L}+"), 0),
        (SymbolId(2), regex(r"[\s\p{Zs}]+"), 0),
    ]);
    lexer.set_skip_symbols(vec![SymbolId(2)]);
    // The first token and skipped non-breaking space are each two bytes.
    let input = b"\xc3\xa9\xc2\xa0\xffz  ";
    let first = lexer.try_next_token(input, 0).unwrap().unwrap();
    assert_eq!(first.text, "é".as_bytes());
    assert_eq!((first.start, first.end), (0, 2));

    let error = lexer.try_next_token(input, first.end).unwrap_err();
    assert_eq!(error.position, 4);
    assert_eq!(input[error.position], 0xff);
    assert_eq!(lexer.try_next_token(input, first.end), Err(error));

    let next = lexer
        .try_next_token(input, error.position + 1)
        .unwrap()
        .unwrap();
    assert_eq!(next.text, b"z");
    assert_eq!((next.start, next.end), (5, 6));
    assert_eq!(lexer.try_next_token(input, next.end), Ok(None));

    // The compatibility API loses the offset on failure and uses a sentinel at EOF.
    assert_eq!(lexer.next_token(input, first.end), None);
    let eof = lexer.next_token(input, next.end).unwrap();
    assert_eq!((eof.symbol, eof.start, eof.end), (SymbolId(0), 8, 8));
}

#[test]
fn test_checked_eof_depends_on_consumption_even_for_symbol_zero() {
    let lexer = GrammarLexer::new(&[(SymbolId(0), literal("a"), 0)]);
    let token = lexer.try_next_token(b"a!", 0).unwrap().unwrap();
    assert_eq!(token.symbol, SymbolId(0));
    assert_eq!(token.text, b"a");
    assert_eq!(
        lexer.try_next_token(b"a!", token.end).unwrap_err().position,
        1
    );
    for position in [2, 3, usize::MAX] {
        assert_eq!(lexer.try_next_token(b"a!", position), Ok(None));
    }
    assert_eq!(lexer.try_next_token(b"", 0), Ok(None));
}

#[test]
fn test_alternation_requires_a_match_at_the_requested_byte() {
    let mut lexer = GrammarLexer::new(&[(SymbolId(1), regex("cat|dog"), 0)]);
    assert!(lexer.next_token(b"xdog", 0).is_none());
    let matched = lexer.next_token(b"xdog", 1).unwrap();
    assert_eq!((matched.start, matched.end), (1, 4));
    assert_eq!(matched.text, b"dog");
}

#[test]
fn test_token_before_an_invalid_byte_keeps_its_utf8_span() {
    let mut lexer = GrammarLexer::new(&[(SymbolId(1), regex(r"\p{L}+"), 0)]);
    let bytes = b"\xc3\xa9\xffz";
    let matched = lexer.next_token(bytes, 0).unwrap();
    assert_eq!(matched.text, "é".as_bytes());
    assert_eq!((matched.start, matched.end), (0, 2));
    assert!(lexer.next_token(bytes, 2).is_none());
    assert_eq!(lexer.next_token(bytes, 3).unwrap().text, b"z");
}

#[test]
fn test_empty_candidates_yield_to_consuming_matches_and_skips_terminate() {
    for empty in [literal(""), regex("a*"), regex("^")] {
        let mut lexer =
            GrammarLexer::new(&[(SymbolId(1), empty, 2), (SymbolId(2), literal("b"), 1)]);
        // Check the consuming alternative before enabling skip mode.
        assert_eq!(lexer.next_token(b"b", 0).unwrap().symbol, SymbolId(2));
        lexer.set_skip_symbols(vec![SymbolId(1)]);
        let token = lexer.next_token(b"b", 0).unwrap();
        assert_eq!((token.symbol, token.end), (SymbolId(2), 1));
        assert_eq!(lexer.next_token(b"b", 1).unwrap().symbol, SymbolId(0));
    }
}

#[test]
fn test_full_priority_range_preserves_order_and_duplicate_symbol_patterns() {
    let mut lexer = GrammarLexer::new(&[
        (SymbolId(5), literal("a"), i32::MIN),
        (SymbolId(6), literal("a"), i32::MIN),
        (SymbolId(5), literal("b"), 0),
        (SymbolId(7), literal("ab"), i32::MAX),
        (SymbolId(9), regex("["), i32::MAX),
    ]);
    for (input, id) in [("a", 5), ("b", 5), ("ab", 7)] {
        assert_eq!(
            lexer.next_token(input.as_bytes(), 0).unwrap().symbol,
            SymbolId(id)
        );
    }
}

#[test]
fn test_skip_past_input_returns_eof_without_slicing_out_of_bounds() {
    let mut lexer = GrammarLexer::new(&[(SymbolId(1), literal(" "), 0)]);
    lexer.set_skip_symbols(vec![SymbolId(1)]);
    let eof = lexer.next_token(b" ", usize::MAX).unwrap();
    assert_eq!(eof.symbol, SymbolId(0));
    assert_eq!(eof.start, eof.end);
    assert!(eof.text.is_empty());
}

#[test]
fn test_recovery_reports_the_unrecognized_byte_after_skipped_trivia() {
    for mode in [ErrorRecoveryMode::SkipChar, ErrorRecoveryMode::SkipToKnown] {
        let mut base = GrammarLexer::new(&[
            (SymbolId(1), literal(" "), 0),
            (SymbolId(2), regex("[0-9]+"), 0),
        ]);
        base.set_skip_symbols(vec![SymbolId(1)]);
        let mut lexer = ErrorRecoveringLexer::new(base, SymbolId(99));
        lexer.set_recovery_mode(mode);
        let token = lexer.next_token(b"  !123", 0).unwrap();
        assert_eq!((token.symbol, token.start, token.end), (SymbolId(99), 2, 3));
        assert_eq!(token.text, b"!");
    }
}

#[test]
fn test_recovery_on_arbitrary_bytes_terminates_with_exact_spans() {
    use proptest::{collection, prelude::*, test_runner::TestRunner};
    use std::cell::RefCell;

    for mode in [ErrorRecoveryMode::SkipChar, ErrorRecoveryMode::SkipToKnown] {
        let mut base = GrammarLexer::new(&[
            (SymbolId(1), regex(r"\s*"), i32::MIN),
            (SymbolId(2), regex(r"\p{L}+|[0-9]+"), 0),
            (SymbolId(3), literal("!"), i32::MAX),
        ]);
        base.set_skip_symbols(vec![SymbolId(1)]);
        let mut lexer = ErrorRecoveringLexer::new(base, SymbolId(99));
        lexer.set_recovery_mode(mode);
        let lexer = RefCell::new(lexer);
        TestRunner::deterministic()
            .run(&collection::vec(any::<u8>(), 0..256), |input| {
                let mut lexer = lexer.borrow_mut();
                let mut position = 0;
                for _ in 0..=input.len() {
                    let token = lexer.next_token(&input, position).unwrap();
                    prop_assert!(position <= token.start);
                    prop_assert!(token.end <= input.len());
                    prop_assert_eq!(&token.text[..], &input[token.start..token.end]);
                    if token.symbol == SymbolId(0) {
                        prop_assert_eq!((token.start, token.end), (input.len(), input.len()));
                        return Ok(());
                    }
                    prop_assert!(token.start < token.end);
                    position = token.end;
                }
                Err(TestCaseError::fail("no EOF within the byte bound"))
            })
            .unwrap();
    }
}

#[test]
fn test_prefix_matching_preserves_extended_mode_trailing_comments() {
    for pattern in [
        "(?x) foo # trailing comment",
        "(?x) foo # trailing comment\n",
    ] {
        let mut lexer = GrammarLexer::new(&[(SymbolId(1), regex(pattern), 0)]);
        assert_eq!(lexer.next_token(b"foo", 0).unwrap().text, b"foo");
        assert!(lexer.next_token(b"xfoo", 0).is_none());
    }
}

#[test]
fn test_unbalanced_regex_does_not_become_valid_inside_anchoring_group() {
    let mut lexer = GrammarLexer::new(&[(SymbolId(1), regex("a)|(?:b"), 0)]);
    assert!(lexer.next_token(b"a", 0).is_none());
    assert!(lexer.next_token(b"b", 0).is_none());
}

#[test]
fn test_fast_paths_match_the_byte_regex_oracle() {
    use adze::simd_lexer::SimdLexer;
    use proptest::{collection, prelude::*, test_runner::TestRunner};

    for source in [
        r"\s+",
        r"\d+",
        r"[a-zA-Z_][a-zA-Z0-9_]*",
        r"cat|dog",
        r"[^x]",
        r"(?-u:\xFF)+",
    ] {
        let oracle = regex::bytes::Regex::new(source).unwrap();
        let candidate = SimdLexer::new(&[(SymbolId(7), regex(source))]);
        TestRunner::deterministic()
            .run(&collection::vec(any::<u8>(), 0..64), |input| {
                for offset in [0, input.len() / 2, input.len()] {
                    let expected = oracle
                        .find(&input[offset..])
                        .filter(|m| m.start() == 0 && !m.is_empty())
                        .map(|m| (offset, offset + m.end(), m.as_bytes()));
                    let actual = candidate.scan(&input, offset);
                    prop_assert_eq!(
                        actual.as_ref().map(|t| (t.start, t.end, t.text.as_slice())),
                        expected,
                        "pattern {:?}, offset {}",
                        source,
                        offset
                    );
                }
                Ok(())
            })
            .unwrap();
    }
}
