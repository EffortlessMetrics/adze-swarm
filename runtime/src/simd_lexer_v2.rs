//! Optimized byte tokenization helpers (experimental).
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

use crate::lexer::{Token as LexerToken, pattern::CompiledPattern};
use adze_ir::{SymbolId, TokenPattern};

/// Greedy lexer using stable Rust byte comparisons and anchored regular
/// expressions. Equal-length literals take precedence over regular
/// expressions. Remaining ties retain declaration order.
pub struct SimdLexer {
    literals: Vec<(SymbolId, Vec<u8>)>,
    patterns: Vec<(SymbolId, CompiledPattern)>,
}

impl SimdLexer {
    /// Compile valid token patterns once. Empty matches never emit a token.
    pub fn new(patterns: &[(SymbolId, TokenPattern)]) -> Self {
        let mut lexer = Self {
            patterns: Vec::new(),
            literals: Vec::new(),
        };
        for (symbol, source) in patterns {
            match CompiledPattern::compile(source) {
                Some(CompiledPattern::Literal(bytes)) => lexer.literals.push((*symbol, bytes)),
                Some(pattern) => lexer.patterns.push((*symbol, pattern)),
                None => {}
            }
        }
        lexer
            .literals
            .sort_by_key(|(_, bytes)| std::cmp::Reverse(bytes.len()));
        lexer
    }

    /// Return the longest consuming prefix at this byte offset.
    pub fn scan(&self, input: &[u8], start: usize) -> Option<LexerToken> {
        let remaining = input.get(start..)?;
        if remaining.is_empty() {
            return None;
        }

        // Compare bytes in place. Allocate text only for the winner.
        let mut best = self
            .literals
            .iter()
            .find(|(_, bytes)| remaining.starts_with(bytes))
            .map(|(id, bytes)| (*id, bytes.len()));
        for (id, pattern) in &self.patterns {
            if best.is_some_and(|(_, len)| len == remaining.len()) {
                break;
            }
            if let Some(len) = pattern.prefix_len(remaining)
                && best.is_none_or(|(_, prior)| len > prior)
            {
                best = Some((*id, len));
            }
        }
        let (symbol, len) = best?;
        Some(LexerToken {
            symbol,
            start,
            end: start + len,
            text: remaining[..len].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fast_whitespace() {
        let patterns = vec![(SymbolId(1), TokenPattern::Regex(r"\s+".to_string()))];
        let lexer = SimdLexer::new(&patterns);

        let input = b"    \t\n  hello";
        let token = lexer.scan(input, 0).unwrap();
        assert_eq!(token.symbol, SymbolId(1));
        assert_eq!(token.end, 8);
    }

    #[test]
    fn test_fast_digits() {
        let patterns = vec![(SymbolId(2), TokenPattern::Regex(r"\d+".to_string()))];
        let lexer = SimdLexer::new(&patterns);

        let input = b"12345abc";
        let token = lexer.scan(input, 0).unwrap();
        assert_eq!(token.symbol, SymbolId(2));
        assert_eq!(token.end, 5);
    }

    #[test]
    fn test_fast_identifier() {
        let patterns = vec![(
            SymbolId(3),
            TokenPattern::Regex(r"[a-zA-Z_][a-zA-Z0-9_]*".to_string()),
        )];
        let lexer = SimdLexer::new(&patterns);

        let input = b"hello_world123 ";
        let token = lexer.scan(input, 0).unwrap();
        assert_eq!(token.symbol, SymbolId(3));
        assert_eq!(token.end, 14);
    }

    #[test]
    fn test_fast_literals() {
        let patterns = vec![
            (SymbolId(4), TokenPattern::String("function".to_string())),
            (SymbolId(5), TokenPattern::String("func".to_string())),
            (SymbolId(6), TokenPattern::String("fn".to_string())),
        ];
        let lexer = SimdLexer::new(&patterns);

        let input = b"function";
        let token = lexer.scan(input, 0).unwrap();
        assert_eq!(token.symbol, SymbolId(4));
        assert_eq!(token.end, 8);
    }

    #[test]
    fn test_char_class() {
        let patterns = vec![(SymbolId(7), TokenPattern::Regex(r"[a-f0-9]+".to_string()))];
        let lexer = SimdLexer::new(&patterns);

        let input = b"abc123xyz";
        let token = lexer.scan(input, 0).unwrap();
        assert_eq!(token.symbol, SymbolId(7));
        assert_eq!(token.end, 6); // "abc123"
    }
}
