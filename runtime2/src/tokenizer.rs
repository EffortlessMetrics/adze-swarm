//! Lexical Scanner (Tokenizer) for GLR Parsing (Phase 3.2)
//!
//! Contract: docs/specs/PHASE_3.2_TOKENIZATION_FOREST_CONVERSION.md
//!
//! This module implements a maximal-munch (longest-match) tokenizer that:
//! - Scans input bytes according to grammar patterns
//! - Produces Token sequences with correct positions
//! - Handles whitespace according to configuration
//! - Reports errors for unrecognized characters

use crate::Token;
use adze_glr_core::SymbolId;
use std::fmt;

/// Tokenizer scans input and produces tokens according to grammar
///
/// # Contract
///
/// - Thread-safe (Send + Sync)
/// - Deterministic (same input → same tokens)
/// - Complete coverage (only whitespace can be skipped)
/// - Position tracking (byte offsets)
///
#[derive(Debug)]
pub struct Tokenizer {
    /// Token patterns from grammar (sorted by precedence)
    patterns: Vec<TokenPattern>,
    /// Whitespace handling mode
    whitespace_mode: WhitespaceMode,
}

/// Token pattern from grammar
#[derive(Debug, Clone)]
pub struct TokenPattern {
    /// Symbol ID from grammar
    pub symbol_id: SymbolId,
    /// Pattern matcher (regex or literal string)
    pub matcher: Matcher,
    /// Is this a keyword or identifier?
    pub is_keyword: bool,
}

/// Pattern matching strategy
#[derive(Debug, Clone)]
pub enum Matcher {
    /// Literal string match (exact)
    Literal(String),
    /// Regex pattern match
    Regex(regex::Regex),
}

/// Whitespace handling strategy
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhitespaceMode {
    /// Skip whitespace (most common)
    ///
    /// Skips tokens of symbol 255, and whitespace that no pattern matches.
    Skip,
    /// Preserve whitespace as tokens
    ///
    /// Whitespace that no pattern matches is an error.
    Preserve,
}

/// Tokenizer errors
#[derive(Debug)]
pub enum TokenizerError {
    /// Invalid token at position
    InvalidToken {
        /// Byte offset where the unrecognized character was found
        position: usize,
        /// Short snippet of the unrecognized input (up to 20 bytes)
        snippet: String,
    },
}

impl fmt::Display for TokenizerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenizerError::InvalidToken { position, snippet } => {
                write!(f, "Invalid token at position {}: '{}'", position, snippet)
            }
        }
    }
}

impl std::error::Error for TokenizerError {}

impl Tokenizer {
    /// Create tokenizer with patterns and whitespace mode
    ///
    /// # Contract
    ///
    /// ## Postconditions
    /// - Tokenizer ready to scan input
    /// - Patterns stored as provided (no sorting yet - future optimization)
    ///
    pub fn new(patterns: Vec<TokenPattern>, whitespace_mode: WhitespaceMode) -> Self {
        Self {
            patterns,
            whitespace_mode,
        }
    }

    /// Scan input and produce tokens
    ///
    /// # Contract
    ///
    /// ## Preconditions
    /// - `input` is valid bytes
    ///
    /// ## Postconditions
    /// - All input bytes covered, except for skipped whitespace
    /// - Tokens in order (sorted by start position)
    /// - Last token is EOF with position at input.len()
    ///
    /// ## Invariants
    /// - For all tokens: `token\[i\].end <= token\[i+1\].start` (no overlaps)
    /// - EOF token always present: tokens.last().kind == 0
    ///
    /// ## Errors
    /// - `TokenizerError::InvalidToken`: Unrecognized character sequence
    ///
    /// ## Algorithm
    /// - Maximal munch (longest match)
    /// - Pattern precedence for ties
    ///
    pub fn scan(&self, input: &[u8]) -> Result<Vec<Token>, TokenizerError> {
        self.scan_with(input, || Ok(()), |error| error)
    }

    /// Scan, and call `keep_going` before each token so that it can stop the scan.
    pub(crate) fn scan_with<E>(
        &self,
        input: &[u8],
        mut keep_going: impl FnMut() -> Result<(), E>,
        to_error: impl FnOnce(TokenizerError) -> E,
    ) -> Result<Vec<Token>, E> {
        let mut tokens = Vec::new();
        let mut position: usize = 0;
        // Patterns match text, so they can see up to the first invalid byte.
        let text = match std::str::from_utf8(input) {
            Ok(text) => text,
            Err(error) => {
                let valid = &input[..error.valid_up_to()];
                std::str::from_utf8(valid).unwrap_or_default()
            }
        };

        while position < input.len() {
            keep_going()?;

            // Try all patterns at current position (maximal munch)
            let mut best_match: Option<(SymbolId, usize, bool)> = None; // (symbol, length, is_keyword)
            let rest = text.get(position..).unwrap_or_default();

            for pattern in &self.patterns {
                if let Some(match_len) = pattern.match_start(rest) {
                    // Prefer longer matches (maximal munch)
                    let is_better = match best_match {
                        None => true,
                        Some((_, best_len, best_is_keyword)) => {
                            if match_len > best_len {
                                true // Longer match wins
                            } else if match_len == best_len {
                                // Same length: keywords win over identifiers
                                pattern.is_keyword && !best_is_keyword
                            } else {
                                false
                            }
                        }
                    };

                    if is_better {
                        best_match = Some((pattern.symbol_id, match_len, pattern.is_keyword));
                    }
                }
            }

            // Apply best match or error
            if let Some((symbol_id, length, _)) = best_match {
                // Check if this is whitespace (symbol 255 is whitespace convention)
                let is_whitespace = symbol_id.0 == 255;

                // Skip whitespace if configured
                if is_whitespace && self.whitespace_mode == WhitespaceMode::Skip {
                    position += length;
                    continue;
                }

                // Create token
                let token = Token {
                    kind: symbol_id.0 as u32,
                    start: position as u32,
                    end: (position + length) as u32,
                };
                tokens.push(token);
                position += length;
            } else if let Some(space) = rest.chars().next().filter(|c| c.is_whitespace())
                && self.whitespace_mode == WhitespaceMode::Skip
            {
                // No pattern needs this whitespace.
                position += space.len_utf8();
            } else {
                // No pattern matched - error
                let snippet = String::from_utf8_lossy(
                    &input[position..std::cmp::min(position + 20, input.len())],
                )
                .to_string();
                return Err(to_error(TokenizerError::InvalidToken { position, snippet }));
            }
        }

        // Append EOF token
        tokens.push(Token {
            kind: 0, // EOF
            start: input.len() as u32,
            end: input.len() as u32,
        });

        Ok(tokens)
    }
}

impl TokenPattern {
    /// Return the length of the match at the start of `text`.
    ///
    /// An empty match is not a token: it would never move the scanner forward.
    fn match_start(&self, text: &str) -> Option<usize> {
        let length = match &self.matcher {
            Matcher::Literal(literal) => {
                text.starts_with(literal.as_str()).then_some(literal.len())
            }
            Matcher::Regex(regex) => regex
                .find(text)
                .filter(|found| found.start() == 0)
                .map(|found| found.end()),
        };
        length.filter(|&length| length > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_literal_match() {
        let pattern = TokenPattern {
            symbol_id: SymbolId(1),
            matcher: Matcher::Literal("+".to_string()),
            is_keyword: false,
        };

        assert_eq!(pattern.match_start("+"), Some(1));
        assert_eq!(pattern.match_start("++"), Some(1));
        assert_eq!(pattern.match_start(&"a+"[1..]), Some(1));
        assert_eq!(pattern.match_start("-"), None);
    }

    #[test]
    fn test_regex_match() {
        let pattern = TokenPattern {
            symbol_id: SymbolId(1),
            matcher: Matcher::Regex(regex::Regex::new(r"^\d+").unwrap()),
            is_keyword: false,
        };

        assert_eq!(pattern.match_start("123"), Some(3));
        assert_eq!(pattern.match_start("123abc"), Some(3));
        assert_eq!(pattern.match_start("abc123"), None);
    }

    #[test]
    fn test_empty_input() {
        let tokenizer = Tokenizer::new(vec![], WhitespaceMode::Skip);
        let tokens = tokenizer.scan(b"").unwrap();
        assert_eq!(tokens.len(), 1); // EOF only
        assert_eq!(tokens[0].kind, 0); // EOF
    }

    #[test]
    fn given_keyword_and_identifier_when_lengths_tie_then_keyword_wins() {
        // Given
        let tokenizer = Tokenizer::new(
            vec![
                TokenPattern {
                    symbol_id: SymbolId(1),
                    matcher: Matcher::Literal("if".to_string()),
                    is_keyword: true,
                },
                TokenPattern {
                    symbol_id: SymbolId(2),
                    matcher: Matcher::Regex(regex::Regex::new(r"^[a-z]+").unwrap()),
                    is_keyword: false,
                },
            ],
            WhitespaceMode::Skip,
        );

        // When
        let tokens = tokenizer.scan(b"if").expect("tokenization should succeed");

        // Then
        assert_eq!(tokens[0].kind, 1);
        assert_eq!(tokens[0].start, 0);
        assert_eq!(tokens[0].end, 2);
        assert_eq!(tokens[1].kind, 0);
    }

    #[test]
    fn given_literal_and_regex_overlap_when_regex_is_longer_then_maximal_munch_chooses_regex() {
        // Given
        let tokenizer = Tokenizer::new(
            vec![
                TokenPattern {
                    symbol_id: SymbolId(1),
                    matcher: Matcher::Literal("if".to_string()),
                    is_keyword: true,
                },
                TokenPattern {
                    symbol_id: SymbolId(2),
                    matcher: Matcher::Regex(regex::Regex::new(r"^[a-z]+").unwrap()),
                    is_keyword: false,
                },
            ],
            WhitespaceMode::Skip,
        );

        // When
        let tokens = tokenizer.scan(b"ifx").expect("tokenization should succeed");

        // Then
        assert_eq!(tokens[0].kind, 2);
        assert_eq!(tokens[0].start, 0);
        assert_eq!(tokens[0].end, 3);
    }

    #[test]
    fn given_whitespace_skip_mode_when_scanning_then_whitespace_tokens_are_not_emitted() {
        // Given
        let tokenizer = Tokenizer::new(
            vec![
                TokenPattern {
                    symbol_id: SymbolId(1),
                    matcher: Matcher::Regex(regex::Regex::new(r"^\d+").unwrap()),
                    is_keyword: false,
                },
                TokenPattern {
                    symbol_id: SymbolId(2),
                    matcher: Matcher::Literal("+".to_string()),
                    is_keyword: false,
                },
                TokenPattern {
                    symbol_id: SymbolId(255),
                    matcher: Matcher::Regex(regex::Regex::new(r"^\s+").unwrap()),
                    is_keyword: false,
                },
            ],
            WhitespaceMode::Skip,
        );

        // When
        let tokens = tokenizer
            .scan(b"1 + 2")
            .expect("tokenization should succeed");

        // Then
        assert_eq!(
            tokens.iter().map(|t| t.kind).collect::<Vec<_>>(),
            vec![1, 2, 1, 0]
        );
        assert_eq!(tokens[0].start, 0);
        assert_eq!(tokens[1].start, 2);
        assert_eq!(tokens[2].start, 4);
    }

    #[test]
    fn given_whitespace_preserve_mode_when_scanning_then_whitespace_tokens_are_emitted() {
        // Given
        let tokenizer = Tokenizer::new(
            vec![
                TokenPattern {
                    symbol_id: SymbolId(1),
                    matcher: Matcher::Regex(regex::Regex::new(r"^\d+").unwrap()),
                    is_keyword: false,
                },
                TokenPattern {
                    symbol_id: SymbolId(255),
                    matcher: Matcher::Regex(regex::Regex::new(r"^\s+").unwrap()),
                    is_keyword: false,
                },
            ],
            WhitespaceMode::Preserve,
        );

        // When
        let tokens = tokenizer.scan(b"1 2").expect("tokenization should succeed");

        // Then
        assert_eq!(
            tokens.iter().map(|t| t.kind).collect::<Vec<_>>(),
            vec![1, 255, 1, 0]
        );
    }

    #[test]
    fn given_invalid_character_when_scanning_then_error_reports_position_and_snippet() {
        // Given
        let tokenizer = Tokenizer::new(
            vec![TokenPattern {
                symbol_id: SymbolId(1),
                matcher: Matcher::Literal("+".to_string()),
                is_keyword: false,
            }],
            WhitespaceMode::Skip,
        );

        // When
        let err = tokenizer
            .scan(b"+@")
            .expect_err("invalid input should return tokenization error");

        // Then
        match err {
            TokenizerError::InvalidToken { position, snippet } => {
                assert_eq!(position, 1);
                assert_eq!(snippet, "@");
            }
        }
    }
}
