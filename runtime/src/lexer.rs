//! Lexer implementation and token processing.

use adze_ir::{SymbolId, TokenPattern};
pub(crate) mod pattern;
use pattern::CompiledPattern;
use std::cmp::Reverse;

/// Token patterns compiled in descending priority and declaration order.
pub struct GrammarLexer {
    patterns: Vec<(SymbolId, CompiledPattern)>,
    /// Indices in the order supplied by `set_skip_symbols`.
    skip: Vec<usize>,
}

/// No token pattern matched at the next byte after skipped symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("no token matched at byte {position}")]
pub struct LexError {
    /// Zero-based byte offset in the original input.
    pub position: usize,
}

/// Borrow-free lookahead for the parser. Only public tokens need owned text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TokenSpan {
    pub symbol: SymbolId,
    pub start: usize,
    pub end: usize,
}

impl TokenSpan {
    fn into_token(self, input: &[u8]) -> Token {
        let text = if self.start == self.end {
            Vec::new()
        } else {
            input[self.start..self.end].to_vec()
        };
        Token {
            symbol: self.symbol,
            text,
            start: self.start,
            end: self.end,
        }
    }
}

impl GrammarLexer {
    /// Compile token patterns once. Invalid regexes are skipped.
    pub fn new(tokens: &[(SymbolId, TokenPattern, i32)]) -> Self {
        let mut sorted = tokens.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|(_, _, priority)| Reverse(*priority));
        let patterns = sorted
            .into_iter()
            .filter_map(|(symbol, pattern, _)| Some((*symbol, CompiledPattern::compile(pattern)?)))
            .collect();
        Self {
            patterns,
            skip: Vec::new(),
        }
    }

    /// Skip symbols in first-requested order, then by pattern priority.
    pub fn set_skip_symbols(&mut self, symbols: Vec<SymbolId>) {
        self.skip.clear();
        if symbols.is_empty() {
            return;
        }
        // Group each matching pattern once, even with repeated symbol IDs
        // in both the grammar and the skip list.
        let mut groups = indexmap::IndexMap::new();
        for symbol in symbols {
            groups.entry(symbol).or_insert_with(Vec::new);
        }
        for (index, (id, _)) in self.patterns.iter().enumerate() {
            if let Some(matches) = groups.get_mut(id) {
                matches.push(index);
            }
        }
        self.skip.extend(groups.into_values().flatten());
    }

    /// Read the next token starting at a byte offset, skipping configured symbols.
    ///
    /// Advance to [`Token::end`] after each `Ok(Some(token))`. At or past the
    /// end of the input, including after trailing skips, this returns `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns [`LexError`] at the first unrecognized byte after any skips.
    ///
    /// # Examples
    ///
    /// ```
    /// use adze::lexer::{GrammarLexer, LexError};
    /// use adze_ir::{SymbolId, TokenPattern};
    ///
    /// let mut lexer = GrammarLexer::new(&[
    ///     (SymbolId(1), TokenPattern::Regex("[0-9]+".into()), 0),
    ///     (SymbolId(2), TokenPattern::String(" ".into()), 0),
    /// ]);
    /// lexer.set_skip_symbols(vec![SymbolId(2)]);
    /// let mut position = 0;
    /// while let Some(token) = lexer.try_next_token(b"12  34", position)? {
    ///     position = token.end;
    /// }
    /// assert_eq!(position, 6);
    /// assert_eq!(lexer.try_next_token(b"12  ?", 2), Err(LexError { position: 4 }));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn try_next_token(&self, input: &[u8], position: usize) -> Result<Option<Token>, LexError> {
        let span = self
            .next_span(input, position)
            .map_err(|position| LexError { position })?;
        // Only EOF is zero-width. A consuming token can also have symbol 0.
        Ok((span.start != span.end).then(|| span.into_token(input)))
    }

    /// Read a token using the original EOF convention.
    ///
    /// At or past EOF, this returns `Some` containing a zero-width token with
    /// symbol 0. A failed match returns `None` and loses the failure offset.
    /// Use [`Self::try_next_token`] to preserve that offset and stop at EOF.
    pub fn next_token(&mut self, input: &[u8], position: usize) -> Option<Token> {
        self.next_span(input, position)
            .ok()
            .map(|span| span.into_token(input))
    }

    /// Return the matched span or the first unrecognized byte after trivia.
    pub(crate) fn next_span(&self, input: &[u8], mut position: usize) -> Result<TokenSpan, usize> {
        while position < input.len() {
            let remaining = &input[position..];
            if let Some(len) = self
                .skip
                .iter()
                .find_map(|&index| self.patterns[index].1.prefix_len(remaining))
            {
                position += len;
                continue;
            }
            for (symbol, pattern) in &self.patterns {
                if let Some(len) = pattern.prefix_len(remaining) {
                    return Ok(TokenSpan {
                        symbol: *symbol,
                        start: position,
                        end: position + len,
                    });
                }
            }
            return Err(position);
        }
        Ok(TokenSpan {
            symbol: SymbolId(0),
            start: position,
            end: position,
        })
    }
}

/// A token produced by the lexer
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Symbol ID for this token
    pub symbol: SymbolId,
    /// Token text
    pub text: Vec<u8>,
    /// Start position in the input
    pub start: usize,
    /// End position in the input
    pub end: usize,
}

/// Error recovery mode for the lexer
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ErrorRecoveryMode {
    /// Skip single character and try again
    SkipChar,
    /// Skip until a known token is found
    SkipToKnown,
    /// Fail immediately
    Fail,
}

/// Lexer with error recovery capabilities
pub struct ErrorRecoveringLexer {
    /// Base lexer
    base: GrammarLexer,
    /// Error recovery mode
    recovery_mode: ErrorRecoveryMode,
    /// Symbol ID for error tokens
    error_symbol: SymbolId,
}

impl ErrorRecoveringLexer {
    /// Create a lexer that delegates to `base` and synthesizes error tokens
    /// tagged with `error_symbol`, starting in [`ErrorRecoveryMode::SkipChar`].
    pub fn new(base: GrammarLexer, error_symbol: SymbolId) -> Self {
        Self {
            base,
            recovery_mode: ErrorRecoveryMode::SkipChar,
            error_symbol,
        }
    }

    /// Switch the recovery strategy used when `base` yields no token.
    pub fn set_recovery_mode(&mut self, mode: ErrorRecoveryMode) {
        self.recovery_mode = mode;
    }

    /// Return the next token at `position`, applying the selected recovery mode.
    ///
    /// Delegates to the base lexer first, including its EOF token (symbol 0).
    /// At end of input, that token is returned unchanged in every recovery mode.
    /// For an unrecognized in-bounds byte, [`ErrorRecoveryMode::SkipChar`]
    /// emits a one-byte error token, [`ErrorRecoveryMode::SkipToKnown`] emits
    /// an error token up to the next recognized token boundary, and
    /// [`ErrorRecoveryMode::Fail`] returns `None`.
    pub fn next_token(&mut self, input: &[u8], position: usize) -> Option<Token> {
        let start = match self.base.next_span(input, position) {
            Ok(span) => return Some(span.into_token(input)),
            Err(offset) => offset,
        };
        // A failed span always points inside the input.
        let mut end = start + 1;
        match self.recovery_mode {
            ErrorRecoveryMode::Fail => return None,
            ErrorRecoveryMode::SkipChar => {}
            ErrorRecoveryMode::SkipToKnown => {
                while end < input.len() {
                    match self.base.next_span(input, end) {
                        Ok(_) => break,
                        Err(offset) => end = offset + 1,
                    }
                }
            }
        }
        Some(
            TokenSpan {
                symbol: self.error_symbol,
                start,
                end,
            }
            .into_token(input),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_literal_pattern() {
        let tokens = vec![
            (SymbolId(1), TokenPattern::String("+".to_string()), 0),
            (SymbolId(2), TokenPattern::String("-".to_string()), 0),
        ];

        let mut lexer = GrammarLexer::new(&tokens);

        let token = lexer.next_token(b"+", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(1));
        assert_eq!(token.text, b"+");

        let token = lexer.next_token(b"-", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(2));
        assert_eq!(token.text, b"-");
    }

    #[test]
    fn test_shorthand_classes_are_ascii_as_in_generated_lexers() {
        let length = |pattern: &str, input: &str| {
            CompiledPattern::compile(&TokenPattern::Regex(pattern.to_string()))
                .expect("valid pattern")
                .prefix_len(input.as_bytes())
        };
        for (pattern, input, expected) in [
            (r"\d+", "12٣", Some(2)),
            (r"\d+", "٣", None),
            (r"-?\d+", "-12٣", Some(3)),
            (r"-?\d+", "٣", None),
            (r"\w+", "aé", Some(1)),
            (r"\s+", " \u{b}\u{a0}", Some(2)),
            (r"\s", "\u{a0}", None),
            (r"\p{Nd}+", "٣", Some(2)),
        ] {
            assert_eq!(length(pattern, input), expected, "{pattern} on {input:?}");
        }
    }

    #[test]
    fn test_regex_pattern() {
        let tokens = vec![
            (SymbolId(1), TokenPattern::Regex(r"\d+".to_string()), 0),
            (
                SymbolId(2),
                TokenPattern::Regex(r"[a-zA-Z_]\w*".to_string()),
                0,
            ),
        ];

        let mut lexer = GrammarLexer::new(&tokens);

        let token = lexer.next_token(b"123", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(1));
        assert_eq!(token.text, b"123");

        let token = lexer.next_token(b"hello", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(2));
        assert_eq!(token.text, b"hello");
    }

    #[test]
    fn test_priority_order() {
        let tokens = vec![
            (SymbolId(1), TokenPattern::Regex(r"\w+".to_string()), 1), // Lower priority
            (SymbolId(2), TokenPattern::String("if".to_string()), 10), // Higher priority
        ];

        let mut lexer = GrammarLexer::new(&tokens);

        // "if" should match as keyword (SymbolId(2)) not identifier (SymbolId(1))
        let token = lexer.next_token(b"if", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(2));
    }

    #[test]
    fn test_repeated_skip_ids_keep_each_pattern_once_in_first_requested_order() {
        let mut lexer = GrammarLexer::new(&[
            (SymbolId(1), TokenPattern::String("a".into()), 3),
            (SymbolId(2), TokenPattern::String("ab".into()), 2),
            (SymbolId(1), TokenPattern::String("x".into()), 1),
            (SymbolId(3), TokenPattern::String("b".into()), 0),
        ]);
        lexer.set_skip_symbols(vec![SymbolId(2), SymbolId(1), SymbolId(2), SymbolId(1)]);
        assert_eq!(lexer.skip, [1, 0, 2]);
        assert_eq!(lexer.next_token(b"xab", 0).unwrap().symbol, SymbolId(0));

        lexer.set_skip_symbols(vec![SymbolId(1), SymbolId(2)]);
        assert_eq!(lexer.next_token(b"xab", 0).unwrap().symbol, SymbolId(3));
        lexer.set_skip_symbols(vec![]);
        assert_eq!(lexer.next_token(b"xab", 0).unwrap().symbol, SymbolId(1));
    }

    #[test]
    fn test_skip_symbols() {
        let tokens = vec![
            (SymbolId(1), TokenPattern::Regex(r"\d+".to_string()), 0),
            (SymbolId(2), TokenPattern::Regex(r"\s+".to_string()), 0),
        ];

        let mut lexer = GrammarLexer::new(&tokens);
        lexer.set_skip_symbols(vec![SymbolId(2)]); // Skip whitespace

        let token = lexer.next_token(b"  123", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(1));
        assert_eq!(token.text, b"123");
        assert_eq!(token.start, 2); // Skipped 2 spaces
    }

    #[test]
    fn test_error_recovery_skip_char() {
        let tokens = vec![(SymbolId(1), TokenPattern::Regex(r"\d+".to_string()), 0)];

        let base = GrammarLexer::new(&tokens);
        let mut lexer = ErrorRecoveringLexer::new(base, SymbolId(999));

        // '@' is not a valid token
        let token = lexer.next_token(b"@123", 0).unwrap();
        assert_eq!(token.symbol, SymbolId(999)); // Error token
        assert_eq!(token.text, b"@");
        assert_eq!(token.end, 1);

        // Next token should be the number
        let token = lexer.next_token(b"@123", 1).unwrap();
        assert_eq!(token.symbol, SymbolId(1));
        assert_eq!(token.text, b"123");
    }
}
