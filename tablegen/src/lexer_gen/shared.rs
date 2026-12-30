//! Tokens and word checks that several lexer modes use, emitted once.

use std::collections::BTreeMap;

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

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
        let name = shared_matcher_name(sym);
        quote! { (#sym, #pri, #is_text, #name) }
    });
    let count = shared.len();
    quote! {
        #(#matchers)*

        type TokenMatcher = unsafe fn(*mut adze::lex::TsLexer) -> Option<usize>;

        /// Symbol, priority, whether it is declared as text, and matcher.
        static SHARED_TOKENS: [(u16, i16, bool, TokenMatcher); #count] = [#(#rows),*];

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
            for &token in tokens {
                let (sym, pri, is_text, matcher) = SHARED_TOKENS[token as usize];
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
