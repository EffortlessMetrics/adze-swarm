//! Tokens and word checks that several lexer modes use, emitted once.

use std::collections::BTreeMap;

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

use super::dfa::DfaPattern;
use super::{CandidatePattern, LexCandidate, ModeCandidates, generate_match_expr};

fn shared_matcher_name(symbol_index: u16) -> Ident {
    format_ident!("match_token_{}", symbol_index)
}

/// Tokens that several lexer modes accept, with their place in the table that
/// the generated lexer keeps of them.
pub(super) fn shared_tokens(
    modes: &BTreeMap<u16, ModeCandidates>,
) -> BTreeMap<u16, (u16, &LexCandidate)> {
    let mut uses: BTreeMap<u16, (usize, &LexCandidate)> = BTreeMap::new();
    for candidate in modes.values().flat_map(|mode| &mode.eligible) {
        uses.entry(candidate.symbol_index)
            .or_insert((0, candidate))
            .0 += 1;
    }
    uses.into_iter()
        .filter(|(_, (count, _))| *count > 1)
        .zip(0u16..)
        .map(|((symbol_index, (_, candidate)), place)| (symbol_index, (place, candidate)))
        .collect()
}

/// Emit each shared token once: its matcher, its row in `SHARED_TOKENS`, and
/// one loop for all modes. A call or a matcher per token and mode would make
/// the generated source, and the time to compile it, grow with their product.
pub(super) fn generate_shared_tokens(shared: &BTreeMap<u16, (u16, &LexCandidate)>) -> TokenStream {
    if shared.is_empty() {
        return quote! {};
    }
    let matchers = shared.values().map(|(_, candidate)| {
        let name = shared_matcher_name(candidate.symbol_index);
        generate_matcher_fn(&name, &generate_match_expr(&candidate.pattern, None))
    });
    let rows = shared.values().map(|(_, candidate)| {
        let sym = candidate.symbol_index;
        let pri = candidate.metadata.lexical_priority;
        let is_text = candidate.text_len.is_some();
        let first = first_bytes(&candidate.pattern);
        let name = shared_matcher_name(sym);
        quote! { (#sym, #pri, #is_text, [#(#first),*], #name) }
    });
    let count = shared.len();
    quote! {
        #(#matchers)*

        type TokenMatcher = unsafe fn(*mut adze::lex::TsLexer) -> Option<usize>;

        /// Symbol, priority, whether it is declared as text, a bit for each
        /// byte that it can begin with, and matcher.
        static SHARED_TOKENS: [(u16, i16, bool, [u64; 4], TokenMatcher); #count] = [#(#rows),*];

        /// Find the best match among the rows `tokens` of `SHARED_TOKENS`, as
        /// `(symbol, length, priority)`. Text that a longer `word` begins with
        /// does not match. The word is matched once, after a text matched.
        ///
        /// SAFETY: `lexer` is the copy made by `lexer_fn`, whose data is a `LexerReads`.
        unsafe fn match_shared_tokens(
            lexer: *mut adze::lex::TsLexer,
            tokens: &[u16],
            word: Option<TokenMatcher>,
        ) -> (Option<u16>, usize, i16) {
            let mut best_sym: Option<u16> = None;
            let mut best_len: usize = 0;
            let mut best_pri: i16 = i16::MIN;
            let word_len = ::std::cell::LazyCell::new(|| {
                word.and_then(|matcher| unsafe { matcher(lexer) })
            });
            // Most tokens cannot begin with the next byte. Don't call their
            // matchers. The end of the input reads as zero.
            let first = unsafe { lexer_byte_at_rel(lexer, 0) } as usize;
            for &token in tokens {
                let &(sym, pri, is_text, ref begins, matcher) = &SHARED_TOKENS[token as usize];
                if (begins[first / 64] >> (first % 64)) & 1 == 0 {
                    continue;
                }
                let Some(len) = (unsafe { matcher(lexer) }) else {
                    continue;
                };
                if len == 0 || (is_text && word_len.is_some_and(|word| word > len)) {
                    continue;
                }
                if best_sym.is_none_or(|old| better_match(sym, len, pri, old, best_len, best_pri)) {
                    best_sym = Some(sym);
                    best_len = len;
                    best_pri = pri;
                }
            }
            (best_sym, best_len, best_pri)
        }
    }
}

/// A bit for each byte that the pattern can begin with. A pattern whose first
/// byte is not worked out here has every bit.
fn first_bytes(pattern: &CandidatePattern) -> [u64; 4] {
    let begins = |byte: u8| match pattern {
        CandidatePattern::Literal(text) => text.first() == Some(&byte),
        CandidatePattern::Dfa(dfa) => !DfaPattern::is_dead(dfa.next(dfa.start(), byte)),
        CandidatePattern::QuotedString(quote) => byte == *quote,
        _ => true,
    };
    let word = |bytes: std::ops::RangeInclusive<u8>| {
        bytes
            .rev()
            .fold(0, |bits, byte| (bits << 1) | u64::from(begins(byte)))
    };
    [
        word(0..=63),
        word(64..=127),
        word(128..=191),
        word(192..=255),
    ]
}

pub(super) fn word_matcher_name(longest: usize) -> Ident {
    format_ident!("match_word_{}", longest)
}

/// Emit the word matcher once for each length that some mode stops it at.
pub(super) fn generate_word_matchers(modes: &BTreeMap<u16, ModeCandidates>) -> Vec<TokenStream> {
    // A grammar declares at most one word token.
    let words: BTreeMap<usize, &CandidatePattern> = modes
        .values()
        .filter_map(|mode| mode.word_boundary.as_ref())
        .map(|(word, longest)| (*longest, word))
        .collect();
    words
        .into_iter()
        .map(|(longest, word)| {
            // A rejected word may be retried at each subsequent byte during
            // recovery. For greedy runs, one scalar past the longest literal
            // settles every boundary in a mode without scanning the tail. A
            // keyword pattern without a longest match needs the whole word.
            let limit = (longest != usize::MAX).then_some(longest);
            generate_matcher_fn(
                &word_matcher_name(longest),
                &generate_match_expr(word, limit),
            )
        })
        .collect()
}

fn generate_matcher_fn(name: &Ident, match_expr: &TokenStream) -> TokenStream {
    quote! {
        // SAFETY: `lexer` is the copy made by `lexer_fn`, whose data is a `LexerReads`.
        // Patterns fill in constants, so a comparison can be redundant.
        #[allow(
            clippy::bool_comparison,
            clippy::nonminimal_bool,
            clippy::overly_complex_bool_expr
        )]
        unsafe fn #name(lexer: *mut adze::lex::TsLexer) -> Option<usize> {
            unsafe { #match_expr }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_first_bytes_keep_every_byte_that_a_match_begins_with() {
        let begins = |pattern: &CandidatePattern| -> Vec<u8> {
            let words = first_bytes(pattern);
            (0..=u8::MAX)
                .filter(|byte| (words[usize::from(byte / 64)] >> (byte % 64)) & 1 == 1)
                .collect()
        };
        let dfa = |text: &str| {
            CandidatePattern::Dfa(std::sync::Arc::new(DfaPattern::lower(text).expect(text)))
        };
        assert_eq!(begins(&CandidatePattern::Literal(b"end".to_vec())), b"e");
        assert_eq!(begins(&CandidatePattern::QuotedString(b'"')), b"\"");
        assert_eq!(begins(&dfa("[eE][nN][dD]|\\?")), b"?Ee");
        // The two bytes of U+00FF and the end of the byte range.
        assert_eq!(begins(&dfa("\u{ff}|\0")), [0, 0xC3]);
        // Not worked out, so nothing is skipped.
        assert_eq!(begins(&CandidatePattern::Identifier).len(), 256);
    }
}
