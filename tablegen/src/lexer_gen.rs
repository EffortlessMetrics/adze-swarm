// Lexer generation for pure-Rust parser (#926).
//
// Generates a mode-aware, non-destructive maximal-munch lexer. Failed candidates
// never mutate the shared cursor; lexical priority and length break ties.
//
// NOTE: Generated code contains `unsafe` blocks that dereference `*mut TsLexer`.
// The runtime guarantees the pointer is valid for the duration of `lexer_fn`.

mod blanks;
mod byte_pattern;
mod continuations;
mod dfa;
mod interference;
mod keywords;
mod shadowed;
mod shared;
mod shorthand;
mod simple;

use adze_glr_core::{Action, ParseTable};
use adze_ir::{
    AFTER_SEPARATOR, Grammar, LexicalMetadata, SEPARATOR_PRIORITY, SymbolId, Token, TokenPattern,
};
use byte_pattern::BytePattern;
use proc_macro2::TokenStream;
use quote::quote;
use regex_syntax::ast::{Ast, ClassSet, ClassSetItem, Flag, Flags, Literal};
use shared::{generate_shared_tokens, generate_word_matchers, shared_tokens, word_matcher_name};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

#[doc(hidden)]
pub use continuations::invalid_continuations;
use interference::spaced_tokens;
pub use interference::{begins_apart, keywords, lexical_interference, share_a_match};
#[doc(hidden)]
pub use keywords::keyword_rivals;
#[doc(hidden)]
pub use shadowed::shadowed_literals;
#[doc(hidden)]
pub use shorthand::ascii_shorthand_classes;

/// Distance between the priorities of consecutive explicit lexical precedences.
///
/// `token(prec(1, ...))` wins over a longer match of precedence zero, whereas
/// the priority of an ordinary `token(...)` only breaks a tie in length. A
/// producer stores an explicit precedence `n` as `n * LEXICAL_PRECEDENCE_STEP`
/// plus the tie-breaking part, which must stay below half a step.
pub const LEXICAL_PRECEDENCE_STEP: i16 = 256;

/// Pattern prefix that selects the longest match among all alternatives.
///
/// A regex normally prefers its first matching alternative, so `0|0x[0-9]+`
/// stops after the zero of `0x1`. Tree-sitter tokens instead consume as much
/// as any alternative allows. The prefix is a no-op flag group in regex
/// syntax. Lazy repetition has no effect under it.
pub const LONGEST_MATCH_PREFIX: &str = "(?-U)";

/// A word that cannot be shifted in this mode can still delimit a keyword.
/// It must never be registered as an eligible candidate in that mode.
#[derive(Debug)]
struct ModeCandidates {
    eligible: Vec<LexCandidate>,
    word_boundary: Option<(CandidatePattern, usize)>,
}

/// Prepared lexer candidate at tablegen time.
#[derive(Debug, Clone)]
struct LexCandidate {
    symbol_index: u16,
    // Set for a token that stands for fixed words, see `fixed_text_len` and
    // `keywords`. Only these take part in the boundary check against an
    // ineligible word. A regex can also lower to a byte literal.
    text_len: Option<usize>,
    is_word: bool,
    pattern: CandidatePattern,
    metadata: LexicalMetadata,
}

#[derive(Debug, Clone)]
enum CandidatePattern {
    Literal(Vec<u8>),
    DigitPlus,
    WordPlus,
    LowerPlus,
    Identifier,
    /// Unicode-aware identifier: first char [`is_unicode_ident_start`], rest
    /// [`is_unicode_ident_continue`], decoded as validated UTF-8. ASCII inputs
    /// match exactly like [`CandidatePattern::Identifier`]; invalid UTF-8 at
    /// the cursor fails closed (`None`, cursor never advances).
    UnicodeIdentifier,
    CharClass(&'static [u8]),
    ByteClassPlus(&'static [u8]),
    Byte(BytePattern),
    Simple(simple::SimplePattern),
    /// Any other regex, compiled to an anchored byte DFA.
    /// Shared so that copying a pattern into each lexer mode copies a
    /// pointer and not the tables.
    Dfa(std::sync::Arc<dfa::DfaPattern>),
    Whitespace,
    /// Identifier whose start/continue classes also admit `$`
    /// (`[a-zA-Z_$][a-zA-Z0-9_$]*`, e.g. JavaScript identifiers).
    DollarIdentifier,
    /// Decimal number with optional fraction and exponent
    /// (`(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?`).
    /// Exactly one whitespace char (`\s`): unlike [`Whitespace`](Self::Whitespace),
    /// never consumes a run, so a newline+indent stays separate tokens.
    WhitespaceSingle,
    DecimalNumber,
    /// Single- or double-quoted string with backslash escapes; the byte is
    /// the quote character (`'([^'\\]|\\.)*'` / `"([^"\\]|\\.)*"`).
    /// Unterminated strings fail closed, and `\.` never escapes a newline
    /// (regex `.` excludes `\n`).
    QuotedString(u8),
}

/// Generate a mode-aware lexer function for the grammar.
/// Emits a compile error for unsupported patterns. Use [`validate_lexer`]
/// for a structured diagnostic before writing any files.
pub fn generate_lexer(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
) -> TokenStream {
    generate_lexer_with_table(grammar, symbol_to_index, None)
}

/// Generate a mode-aware lexer with optional parse-table mode eligibility.
/// Unsupported declarations yield a compile error instead of a partial lexer.
pub fn generate_lexer_with_table(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
    parse_table: Option<&ParseTable>,
) -> TokenStream {
    let lexer = try_generate_lexer_with_table(grammar, symbol_to_index, parse_table, None);
    lexer.unwrap_or_else(|error| {
        // Preserve the TokenStream API without emitting a partial lexer.
        let message = error.to_string();
        quote! { compile_error!(#message); }
    })
}

/// By lexer mode, the tokens that it reads although no state of the mode has an
/// action for them.
pub(crate) type ReservedWords = BTreeMap<u16, BTreeSet<SymbolId>>;

pub(crate) fn try_generate_lexer_with_table(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
    parse_table: Option<&ParseTable>,
    reserved: Option<&ReservedWords>,
) -> crate::Result<TokenStream> {
    let word_token = word_terminal(grammar);
    let mode_candidates =
        build_mode_candidates(grammar, symbol_to_index, parse_table, word_token, reserved)?;
    let helper_needs = helper_needs_for(&mode_candidates);

    let shared = shared_tokens(&mode_candidates);
    let spaced = spaced_tokens(grammar);
    let blanks = blanks::Blanks::new(grammar, symbol_to_index, &mode_candidates);
    // Where a token can end among separators, the search goes by position.
    let by_position = !spaced.is_empty() || !blanks.is_empty();
    let shared_token_items = generate_shared_tokens(&shared);
    let word_matcher_fns = generate_word_matchers(&mode_candidates);
    let mode_match_arms = mode_candidates
        .iter()
        .map(|(lex_state, candidates)| {
            generate_mode_arm(*lex_state, candidates, &shared, by_position)
        })
        .collect::<Vec<_>>();

    let immediate_tokens = mode_candidates
        .values()
        .flat_map(|mode| &mode.eligible)
        .any(|candidate| candidate.metadata.immediate);
    let (separation, lex_state) = if immediate_tokens {
        let flag = AFTER_SEPARATOR;
        if mode_candidates.keys().any(|mode| mode & flag != 0) {
            return Err(crate::TableGenError::InvalidInput(
                "too many lexer modes for a grammar with immediate tokens",
            ));
        }
        (
            quote! { let after_separator = lex_mode.lex_state & #flag != 0; },
            quote! { lex_mode.lex_state & !#flag },
        )
    } else {
        (quote! {}, quote! { lex_mode.lex_state })
    };

    let unknown_mode_arm = if by_position {
        quote! { _ => (None, 0, i16::MIN), }
    } else {
        quote! { _ => false, }
    };
    let match_mode = quote! {
        match #lex_state {
            #(#mode_match_arms)*
            #unknown_mode_arm
        }
    };
    let (mode_matcher_fns, matched) = if !by_position {
        (quote! {}, match_mode)
    } else {
        let index = |id: &SymbolId| symbol_to_index.get(id).and_then(|&i| u16::try_from(i).ok());
        let spaced = spaced.iter().filter_map(index).collect::<Vec<_>>();
        let separators = mode_candidates
            .values()
            .flat_map(|mode| &mode.eligible)
            .filter(|candidate| candidate.metadata.lexical_priority == SEPARATOR_PRIORITY)
            .map(|candidate| (candidate.symbol_index, &candidate.pattern))
            .collect::<BTreeMap<_, _>>();
        // The grammar has one, or no token could be found by position.
        let separator = separators.keys().next().copied().unwrap_or_default();
        let separators = separators
            .values()
            .map(|pattern| generate_match_expr(pattern, None));
        let separation = if immediate_tokens {
            quote! {
                #separation
                let after_separator = after_separator || separated;
            }
        } else {
            quote! { let _ = separated; }
        };
        let behind_separators = (!spaced.is_empty()).then(|| {
            quote! {
            /// Length of the longest separator here, or zero.
            ///
            /// SAFETY: as for `match_mode`.
            #[allow(clippy::redundant_closure_call, clippy::nonminimal_bool)]
            unsafe fn match_separator(lexer: *mut adze::lex::TsLexer) -> usize {
                let mut longest = 0;
                #(longest = longest.max((|| unsafe { #separators })().unwrap_or(0));)*
                longest
            }

            /// Some tokens below precedence zero can begin with a separator.
            /// Where one of them matched, a token of higher precedence behind
            /// the separators replaces it and includes them, as in Tree-sitter.
            /// Separators that cannot be part of the first token are skipped
            /// together with it.
            ///
            /// SAFETY: as for `match_mode`.
            unsafe fn match_behind_separators(
                lexer: *mut adze::lex::TsLexer,
                lex_mode: adze::pure_parser::TSLexState,
            ) -> (Option<u16>, usize, i16) {
                let first = unsafe { match_mode(lexer, lex_mode, false) };
                if !matches!(first.0, Some(#(#spaced)|*)) {
                    return first;
                }
                let start = unsafe { lexer_pos(lexer) };
                let mut skipped = 0;
                let mut found = first;
                // Where the separators go on after the first match, they end it.
                let mut cut = None;
                loop {
                    let separator = unsafe { match_separator(lexer) };
                    if separator == 0 {
                        break;
                    }
                    skipped += separator;
                    if skipped > first.1 {
                        cut.get_or_insert(skipped);
                    }
                    unsafe { lexer_set_pos(lexer, start + skipped) };
                    let next = unsafe { match_mode(lexer, lex_mode, true) };
                    if next.0.is_none() || next.2 == #SEPARATOR_PRIORITY {
                        continue;
                    }
                    if let Some(cut) = cut {
                        found = (Some(#separator), cut, #SEPARATOR_PRIORITY);
                        break;
                    }
                    if lexical_band(next.2) > lexical_band(first.2) {
                        found = (next.0, skipped + next.1, next.2);
                        break;
                    }
                }
                unsafe { lexer_set_pos(lexer, start) };
                found
            }
            }
        });
        let match_first = if spaced.is_empty() {
            quote! { match_mode(lexer, lex_mode, false) }
        } else {
            quote! { match_behind_separators(lexer, lex_mode) }
        };
        let blank_functions = (!blanks.is_empty()).then(|| {
            let tables = blanks.generate();
            let separated = if immediate_tokens {
                let flag = AFTER_SEPARATOR;
                quote! { lex_mode.lex_state & #flag != 0 }
            } else {
                quote! { false }
            };
            quote! {
                #tables

                /// A token that is complete among separators ends the search,
                /// or a token behind them can still be longer. It then includes
                /// the separators, as in Tree-sitter.
                ///
                /// SAFETY: as for `match_mode`.
                unsafe fn match_among_separators(
                    lexer: *mut adze::lex::TsLexer,
                    lex_mode: adze::pure_parser::TSLexState,
                ) -> (Option<u16>, usize, i16) {
                    let blanks = unsafe { read_blanks(lexer, #lex_state, #separated) };
                    // What only separates is skipped first, as a separator.
                    let skip = (Some(#separator), blanks.start, #SEPARATOR_PRIORITY);
                    if blanks.symbol.is_some() {
                        return if blanks.start > 0 {
                            skip
                        } else {
                            (blanks.symbol, blanks.end, 0)
                        };
                    }
                    let first = unsafe { #match_first };
                    let read = blanks.behind;
                    if read == 0 {
                        return first;
                    }
                    // Skipping one separator at a time would read all the
                    // others again each time.
                    let only_separators = blanks.start.min(read);
                    let first = if first.2 == #SEPARATOR_PRIORITY && only_separators > first.1 {
                        (first.0, only_separators, first.2)
                    } else {
                        first
                    };
                    let start = unsafe { lexer_pos(lexer) };
                    unsafe { lexer_set_pos(lexer, start + read) };
                    let next = unsafe { match_mode(lexer, lex_mode, true) };
                    unsafe { lexer_set_pos(lexer, start) };
                    let end = read + next.1;
                    if next.0.is_some()
                        && next.2 != #SEPARATOR_PRIORITY
                        && match lexical_band(next.2).cmp(&lexical_band(first.2)) {
                            core::cmp::Ordering::Less => false,
                            core::cmp::Ordering::Equal => {
                                first.1 <= read
                                    || end > first.1
                                    || (end == first.1
                                        && (next.2 > first.2
                                            || (next.2 == first.2 && next.0 < first.0)))
                            }
                            // A higher precedence ends the longer token.
                            core::cmp::Ordering::Greater => true,
                        }
                    {
                        if blanks.start > 0 { skip } else { (next.0, end, next.2) }
                    } else {
                        first
                    }
                }
            }
        });
        let functions = quote! {
            /// The best match at the current position, as `(symbol, length, priority)`.
            ///
            /// SAFETY: `lexer` is the copy made by `lexer_fn`, whose data is a `LexerReads`.
            #[allow(
                clippy::redundant_closure_call,
                clippy::bool_comparison,
                clippy::nonminimal_bool,
                clippy::overly_complex_bool_expr
            )]
            unsafe fn match_mode(
                lexer: *mut adze::lex::TsLexer,
                lex_mode: adze::pure_parser::TSLexState,
                separated: bool,
            ) -> (Option<u16>, usize, i16) {
                #separation
                #match_mode
            }

            #behind_separators
            #blank_functions
        };
        let search = if blanks.is_empty() {
            match_first
        } else {
            quote! { match_among_separators(lexer, lex_mode) }
        };
        let matched = quote! {
            {
                let (best_sym, best_len, _) = unsafe { #search };
                unsafe { accept_match(outer, best_sym, best_len) }
            }
        };
        (functions, matched)
    };
    let lexer_separation = (!by_position).then_some(&separation);
    let step = i32::from(LEXICAL_PRECEDENCE_STEP);
    let half_step = step / 2;

    let is_word_char_fn = if helper_needs.word_char {
        quote! {
            #[inline]
            fn is_word_char(byte: u32) -> bool {
                byte != 0 && ((byte as u8).is_ascii_alphanumeric() || byte == b'_' as u32)
            }
        }
    } else {
        quote! {}
    };

    let is_unicode_ident_fns = if helper_needs.unicode_ident {
        quote! {
            /// Byte width of the UTF-8 sequence starting with `first`, or `0`
            /// for bytes that can never start a character (continuation bytes
            /// `0x80..=0xBF`, overlong leads `0xC0..=0xC1`, `0xF5..=0xFF`).
            #[inline]
            fn utf8_char_width(first: u32) -> usize {
                match first {
                    0x01..=0x7F => 1,
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    0xF0..=0xF4 => 4,
                    _ => 0,
                }
            }

            /// SAFETY: `lexer` is valid and its backing view matches `LexerBackingView`.
            /// Decodes the UTF-8 character `rel` bytes past the cursor as
            /// `(byte_len, code_point)`. Returns `(0, 0)` at EOF or on invalid
            /// UTF-8 (bad continuation bytes, overlong forms, surrogates,
            /// `> U+10FFFF`, truncated sequences): callers stop the match
            /// without consuming bytes (fail closed). A NUL byte reads as EOF,
            /// consistent with `lexer_byte_at_rel`.
            unsafe fn lexer_utf8_char_at_rel(
                lexer: *mut adze::lex::TsLexer,
                rel: usize,
            ) -> (usize, u32) {
                unsafe {
                    let b0 = lexer_byte_at_rel(lexer, rel);
                    if b0 < 0x80 {
                        // Covers EOF: `0` reads as end of input everywhere in this lexer.
                        return ((b0 != 0) as usize, b0);
                    }
                    let width = utf8_char_width(b0);
                    if width < 2 {
                        return (0, 0);
                    }
                    let b1 = lexer_byte_at_rel(lexer, rel + 1);
                    if !(0x80..=0xBF).contains(&b1) {
                        return (0, 0);
                    }
                    if width == 2 {
                        return (2, ((b0 & 0x1F) << 6) | (b1 & 0x3F));
                    }
                    let b2 = lexer_byte_at_rel(lexer, rel + 2);
                    if !(0x80..=0xBF).contains(&b2) {
                        return (0, 0);
                    }
                    if width == 3 {
                        let cp = ((b0 & 0x0F) << 12) | ((b1 & 0x3F) << 6) | (b2 & 0x3F);
                        if cp < 0x800 || (0xD800..=0xDFFF).contains(&cp) {
                            return (0, 0);
                        }
                        return (3, cp);
                    }
                    let b3 = lexer_byte_at_rel(lexer, rel + 3);
                    if !(0x80..=0xBF).contains(&b3) {
                        return (0, 0);
                    }
                    let cp =
                        ((b0 & 0x07) << 18) | ((b1 & 0x3F) << 12) | ((b2 & 0x3F) << 6) | (b3 & 0x3F);
                    if !(0x10000..=0x10FFFF).contains(&cp) {
                        return (0, 0);
                    }
                    (4, cp)
                }
            }

            /// Unicode identifier-start predicate (XID_Start approximation).
            /// ASCII fast path is exact (`A-Z`, `a-z`, `_`); non-ASCII defers
            /// to `char::is_alphabetic`. Documented deviation: Alphabetic
            /// admits a handful of marks excluded from XID_Start; the
            /// combining-mark table below only widens Continue, never Start.
            #[inline]
            fn is_unicode_ident_start(cp: u32) -> bool {
                matches!(cp, 0x41..=0x5A | 0x61..=0x7A | 0x5F)
                    || (cp >= 0x80 && char::from_u32(cp).is_some_and(|c| c.is_alphabetic()))
            }

            /// Unicode identifier-continue predicate (XID_Continue approximation).
            /// Start characters and ASCII digits are exact; non-ASCII defers to
            /// `char::is_alphanumeric` plus the Mn/Mc combining-mark ranges
            /// `char` cannot query. Documented deviation: `is_alphanumeric`
            /// also admits Nl/No (e.g. superscripts) which XID_Continue excludes.
            #[inline]
            fn is_unicode_ident_continue(cp: u32) -> bool {
                if is_unicode_ident_start(cp) || matches!(cp, 0x30..=0x39) {
                    return true;
                }
                if cp < 0x80 {
                    return false;
                }
                char::from_u32(cp).is_some_and(|c| c.is_alphanumeric())
                    || matches!(
                        cp,
                        0x0300..=0x036F
                            | 0x1AB0..=0x1AFF
                            | 0x1DC0..=0x1DFF
                            | 0x20D0..=0x20FF
                            | 0xFE20..=0xFE2F
                    )
            }
        }
    } else {
        quote! {}
    };

    let regex_token_fns = helper_needs.regex_tokens.values();

    let is_identifier_start_fn = if helper_needs.identifier_start {
        quote! {
            #[inline]
            fn is_identifier_start(byte: u32) -> bool {
                byte != 0 && ((byte as u8).is_ascii_alphabetic() || byte == b'_' as u32)
            }
        }
    } else {
        quote! {}
    };

    Ok(quote! {
        /// SAFETY: Runtime adapters store `TsLexer.data` as a pointer to a backing
        /// struct whose first fields are `(input: &[u8], pos: usize, ...)`.
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct LexerBackingView {
            input_ptr: *const u8,
            input_len: usize,
            pos: usize,
        }

        /// The view that matchers read through. It lives in `lexer_fn`, so
        /// adapters need not know about the extra field.
        #[repr(C)]
        struct LexerReads {
            view: LexerBackingView,
            /// One past the furthest index any matcher asked for.
            furthest: usize,
        }

        /// SAFETY: `lexer` is a valid `TsLexer` for the duration of the call.
        unsafe fn lexer_view(lexer: *mut adze::lex::TsLexer) -> *mut LexerBackingView {
            unsafe { (*lexer).data as *mut LexerBackingView }
        }

        /// SAFETY: `lexer` is valid and its backing view matches `LexerBackingView`.
        /// Every read is noted, so an incremental parse knows which later
        /// edits can change this token. Matchers must read bytes only here.
        unsafe fn lexer_byte_at_rel(lexer: *mut adze::lex::TsLexer, rel: usize) -> u32 {
            unsafe {
                let reads = &mut *((*lexer).data as *mut LexerReads);
                let view = &reads.view;
                let idx = view.pos.saturating_add(rel);
                reads.furthest = reads.furthest.max(idx.saturating_add(1));
                if idx < view.input_len {
                    *view.input_ptr.add(idx) as u32
                } else {
                    0
                }
            }
        }

        /// SAFETY: `lexer` is valid and its backing view matches `LexerBackingView`.
        /// Whether `len` bytes remain. A short input is itself something a
        /// later edit can change, although no byte was read.
        #[allow(dead_code)]
        unsafe fn lexer_has(lexer: *mut adze::lex::TsLexer, len: usize) -> bool {
            unsafe {
                let reads = &mut *((*lexer).data as *mut LexerReads);
                let view = &reads.view;
                let enough = view.input_len.saturating_sub(view.pos) >= len;
                if !enough {
                    reads.furthest = view.input_len.saturating_add(1);
                }
                enough
            }
        }

        /// SAFETY: `lexer` is valid and its backing view matches `LexerBackingView`.
        unsafe fn lexer_pos(lexer: *mut adze::lex::TsLexer) -> usize {
            unsafe { (*lexer_view(lexer)).pos }
        }

        /// SAFETY: `lexer` is valid and its backing view matches `LexerBackingView`.
        unsafe fn lexer_set_pos(lexer: *mut adze::lex::TsLexer, pos: usize) {
            unsafe {
                (*lexer_view(lexer)).pos = pos;
            }
        }

        #is_word_char_fn

        #is_identifier_start_fn

        #is_unicode_ident_fns

        #(#regex_token_fns)*

        #[inline]
        fn lexical_band(priority: i16) -> i32 {
            (i32::from(priority) + #half_step).div_euclid(#step)
        }

        #[inline]
        fn better_match(
            new_sym: u16,
            new_len: usize,
            new_pri: i16,
            old_sym: u16,
            old_len: usize,
            old_pri: i16,
        ) -> bool {
            // An explicit lexical precedence outranks length. The priority
            // of a plain `token(...)` stays inside one band and breaks ties.
            let (new_band, old_band) = (lexical_band(new_pri), lexical_band(old_pri));
            if new_band != old_band {
                return new_band > old_band;
            }
            if new_len != old_len {
                return new_len > old_len;
            }
            if new_pri != old_pri {
                return new_pri > old_pri;
            }
            new_sym < old_sym
        }

        /// SAFETY: `lexer` is the caller's lexer, not the copy that matchers read.
        unsafe fn accept_match(
            lexer: *mut adze::lex::TsLexer,
            symbol: Option<u16>,
            len: usize,
        ) -> bool {
            let Some(symbol) = symbol else {
                return false;
            };
            unsafe {
                let start = lexer_pos(lexer);
                lexer_set_pos(lexer, start + len);
                (*lexer).result_symbol = symbol;
                ((*lexer).mark_end)(lexer);
            }
            true
        }

        #(#word_matcher_fns)*
        #shared_token_items
        #mode_matcher_fns

        // SAFETY: Called by the GLR runtime which guarantees `state_ptr` is a valid
        // `*mut TsLexer` for the duration of the call.
        // Candidate matchers run in an immediately-called closure so their
        // `return None` exits only the matcher, not `lexer_fn`.
        #[allow(
            clippy::redundant_closure_call,
            clippy::bool_comparison,
            clippy::nonminimal_bool,
            clippy::overly_complex_bool_expr
        )]
        unsafe extern "C" fn lexer_fn(
            state_ptr: *mut ::std::ffi::c_void,
            lex_mode: adze::pure_parser::TSLexState,
        ) -> bool {
            if state_ptr.is_null() {
                return false;
            }

            #lexer_separation
            let outer = state_ptr as *mut adze::lex::TsLexer;
            // SAFETY: `outer` is live and its fields are plain values. The
            // copy reads through `reads`, and only `outer` is ever committed.
            let mut reads = LexerReads { view: unsafe { *lexer_view(outer) }, furthest: 0 };
            let mut inner = unsafe { ::std::ptr::read(outer) };
            inner.data = &mut reads as *mut LexerReads as *mut ::std::ffi::c_void;
            let lexer = &mut inner as *mut adze::lex::TsLexer;
            let matched = #matched;
            adze::lex::report_lookahead(reads.furthest);
            matched
        }
    })
}

#[derive(Debug, Default)]
struct HelperNeeds {
    word_char: bool,
    identifier_start: bool,
    unicode_ident: bool,
    /// One shared matcher per distinct regex token, in name order.
    regex_tokens: BTreeMap<String, TokenStream>,
}

fn helper_needs_for(mode_candidates: &BTreeMap<u16, ModeCandidates>) -> HelperNeeds {
    let mut needs = HelperNeeds::default();
    for candidates in mode_candidates.values() {
        let boundary = candidates.word_boundary.iter().map(|(word, _)| word);
        for pattern in candidates
            .eligible
            .iter()
            .map(|c| &c.pattern)
            .chain(boundary)
        {
            match pattern {
                CandidatePattern::WordPlus => needs.word_char = true,
                CandidatePattern::Identifier => {
                    needs.word_char = true;
                    needs.identifier_start = true;
                }
                CandidatePattern::UnicodeIdentifier => needs.unicode_ident = true,
                CandidatePattern::Dfa(pattern) => {
                    needs
                        .regex_tokens
                        .entry(pattern.name().to_string())
                        .or_insert_with(|| pattern.helper());
                }
                CandidatePattern::Literal(_)
                | CandidatePattern::DigitPlus
                | CandidatePattern::LowerPlus
                | CandidatePattern::CharClass(_)
                | CandidatePattern::ByteClassPlus(_)
                | CandidatePattern::Simple(_)
                | CandidatePattern::Byte(_)
                | CandidatePattern::DollarIdentifier
                | CandidatePattern::QuotedString(_)
                | CandidatePattern::Whitespace
                | CandidatePattern::WhitespaceSingle => {}
                // Even a decimal-only mode checks the following scalar.
                CandidatePattern::DecimalNumber => needs.unicode_ident = true,
            }
        }
    }
    needs
}

/// Rust word leaves name a wrapper in the IR. Resolve its declared terminal
/// by identity, never by the spelling of the rule or its regex.
fn word_terminal(grammar: &Grammar) -> Option<SymbolId> {
    let word = grammar.word_token_symbol()?;
    if grammar.tokens.contains_key(&word) {
        return Some(word);
    }
    if let Some(token) = grammar.wrapper_token_for(word) {
        return Some(token);
    }
    // A word-marked struct can also directly wrap a single token.
    let [rule] = grammar.rules.get(&word)?.as_slice() else {
        return None;
    };
    let [adze_ir::Symbol::Terminal(token)] = rule.rhs.as_slice() else {
        return None;
    };
    Some(*token)
}

fn build_mode_candidates(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
    parse_table: Option<&ParseTable>,
    word_token: Option<SymbolId>,
    reserved: Option<&ReservedWords>,
) -> crate::Result<BTreeMap<u16, ModeCandidates>> {
    let mut all_candidates = collect_candidates(grammar, symbol_to_index, word_token)?;
    let prefer = |left: &LexCandidate, right: &LexCandidate| {
        right
            .metadata
            .lexical_priority
            .cmp(&left.metadata.lexical_priority)
            .then_with(|| right.pattern.max_length().cmp(&left.pattern.max_length()))
            .then_with(|| left.symbol_index.cmp(&right.symbol_index))
    };

    let eligibility = parse_table
        .map(build_lex_state_eligibility)
        .unwrap_or_default();
    if eligibility.is_empty() {
        mark_keywords(grammar, symbol_to_index, &eligibility, &mut all_candidates);
        all_candidates.sort_by(prefer);
        let unfiltered = ModeCandidates {
            eligible: all_candidates,
            word_boundary: None,
        };
        return Ok(BTreeMap::from([(0, unfiltered)]));
    }

    // The automaton has a self-shift on the declared extra. When the
    // declaration is a nonterminal wrapper, the lexer emits its leaves.
    let extras: Vec<_> = crate::lexical_abi::extra_tokens(grammar)?
        .into_iter()
        .filter_map(|id| symbol_to_index.get(&id).copied())
        .collect();
    let mut eligibility = eligibility;
    for columns in eligibility.values_mut() {
        columns.extend(&extras);
    }
    for (mode, tokens) in reserved.into_iter().flatten() {
        if let Some(columns) = eligibility.get_mut(mode) {
            columns.extend(tokens.iter().filter_map(|id| symbol_to_index.get(id)));
        }
    }
    mark_keywords(grammar, symbol_to_index, &eligibility, &mut all_candidates);
    all_candidates.sort_by(prefer);
    let word = all_candidates.iter().find(|candidate| candidate.is_word);
    let mut modes = BTreeMap::new();
    for (lex_state, columns) in eligibility {
        let mode_candidates = all_candidates
            .iter()
            .filter(|candidate| columns.contains(&(candidate.symbol_index as usize)))
            .cloned()
            .collect::<Vec<_>>();
        // Eligible words already compete via maximal munch. Otherwise only
        // test the declared word as a boundary on a matching literal (#1500).
        let word_boundary = word
            .filter(|word| !columns.contains(&usize::from(word.symbol_index)))
            .and_then(|word| {
                let longest = mode_candidates
                    .iter()
                    .filter_map(|candidate| candidate.text_len)
                    .max()?;
                Some((word.pattern.clone(), longest))
            });
        modes.insert(
            lex_state,
            ModeCandidates {
                eligible: mode_candidates,
                word_boundary,
            },
        );
    }

    Ok(modes)
}

/// Rank the keywords of an imported grammar like its word token, and give
/// those that are patterns the boundary of a text. A word that is not a keyword
/// has none: Vim's option `t_Co` is `t_` and a name.
fn mark_keywords(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
    eligibility: &BTreeMap<u16, BTreeSet<usize>>,
    candidates: &mut [LexCandidate],
) {
    let Some(keywords) = keywords::Keywords::new(grammar) else {
        return;
    };
    let modes: Vec<BTreeSet<SymbolId>> = eligibility
        .values()
        .map(|columns| {
            let tokens = grammar.tokens.keys().copied();
            let offered = |id: &SymbolId| {
                let column = symbol_to_index.get(id);
                column.is_some_and(|column| columns.contains(column))
            };
            tokens.filter(offered).collect()
        })
        .collect();
    let selected = keywords.select(modes.iter());
    let ranks = keywords::ranks(grammar, keywords.word(), &selected);
    for (id, rank) in ranks {
        let column = symbol_to_index.get(&id).copied();
        let mut own = candidates.iter_mut();
        let own = own.find(|candidate| Some(usize::from(candidate.symbol_index)) == column);
        if let Some(candidate) = own {
            candidate.metadata.lexical_priority = rank;
            if selected.contains(&id) {
                candidate.text_len = keywords.longest(id).or(candidate.text_len);
            } else if keywords.is_candidate(id) {
                candidate.text_len = None;
            }
        }
    }
}

fn collect_candidates(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
    word_token: Option<SymbolId>,
) -> crate::Result<Vec<LexCandidate>> {
    let mut candidates = Vec::new();
    for (symbol_id, token) in &grammar.tokens {
        let is_word = word_token == Some(*symbol_id);
        let pattern = match matched_pattern(grammar, *symbol_id, token) {
            Cow::Owned(pattern) => pattern_to_candidate(&pattern, is_word),
            Cow::Borrowed(_) => None,
        };
        let pattern = match pattern {
            Some(pattern) => pattern,
            None => checked_candidate(grammar, token, is_word)?,
        };
        let Some(&idx) = symbol_to_index.get(symbol_id) else {
            continue;
        };
        candidates.push(LexCandidate {
            symbol_index: idx as u16,
            text_len: match &token.pattern {
                TokenPattern::String(text) => begins_word(text.as_bytes()).then_some(text.len()),
                TokenPattern::Regex(text) => fixed_text_len(text),
            },
            is_word,
            pattern,
            metadata: grammar.lexical_metadata_for(*symbol_id),
        });
    }
    Ok(candidates)
}

/// Preflight every declared terminal, including extras and word tokens.
/// Crate builders can check all modules before replacing the first output.
/// Actual emission uses the same lowering and repeats the check on final IR.
pub fn validate_lexer(grammar: &Grammar) -> crate::Result<()> {
    validated_extras(grammar).map(|_| ())
}

/// Prepare the grammar before constructing a native automaton. External
/// scanner masks are derived from shifts, which the automaton adds only for
/// explicit extras. Keep the wrapper and also register each external leaf.
#[doc(hidden)]
pub fn prepare_native_lexer(grammar: &mut Grammar) -> crate::Result<()> {
    let extras = validated_extras(grammar)?;
    for external in &grammar.externals {
        let id = external.symbol_id;
        if extras.contains(&id) && !grammar.extras.contains(&id) {
            grammar.extras.push(id);
        }
    }
    Ok(())
}

fn validated_extras(
    grammar: &Grammar,
) -> crate::Result<std::collections::BTreeSet<adze_ir::SymbolId>> {
    crate::lexical_abi::check_scanner_slots(grammar)?;
    let extras = crate::lexical_abi::extra_tokens(grammar)?;
    let word = word_terminal(grammar);
    for (id, token) in &grammar.tokens {
        checked_candidate(grammar, token, word == Some(*id))?;
    }
    Ok(extras)
}

/// Whether `text` can be a keyword. An operator cannot, even if the word token
/// also matches it. A shell reads `=` in front of a value that way.
fn begins_word(text: &[u8]) -> bool {
    text.first()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || !byte.is_ascii())
}

/// Longest text of a pattern that stands for fixed words. Like a text leaf,
/// such a token obeys the word boundary.
///
/// An imported token qualifies when it is built from literals, such as
/// `true: $ => 'true'` or `token(choice('if', 'for'))`. The importer captures
/// authored patterns, and [`keywords`] decides about those. In a grammar
/// written in Rust, a pattern qualifies when it stands for words in any letter
/// case, such as `(?i)select` or `[Ii][Nn]`. No text leaf can express those.
/// A pattern with one exact spelling, such as `a`, stays without a boundary,
/// and so does a text that does not begin like a word.
fn fixed_text_len(pattern: &str) -> Option<usize> {
    let (text, imported) = match pattern.strip_prefix(LONGEST_MATCH_PREFIX) {
        Some(text) => (text, true),
        None => (pattern, false),
    };
    let ast = regex_syntax::ast::parse::Parser::new().parse(text).ok()?;
    let any_case = fixed_text_in_any_case(&ast)?;
    let hir = regex_syntax::Parser::new().parse(text).ok()?;
    let texts = regex_syntax::hir::literal::Extractor::new().extract(&hir);
    let words = texts
        .literals()
        .is_none_or(|texts| texts.iter().all(|text| begins_word(text.as_bytes())));
    let properties = hir.properties();
    let qualifies = if imported {
        !any_case && properties.explicit_captures_len() == 0
    } else {
        any_case
    };
    (words && qualifies)
        .then(|| properties.maximum_len())
        .flatten()
}

/// Whether some part of a fixed text is open in its letter case, or `None`
/// when `ast` holds anything other than fixed text.
fn fixed_text_in_any_case(ast: &Ast) -> Option<bool> {
    let ignores_case = |flags: &Flags| flags.flag_state(Flag::CaseInsensitive) == Some(true);
    // Look at every part, since a later one may not be fixed.
    let any = |parts: &[Ast]| {
        parts.iter().try_fold(false, |found, part| {
            Some(fixed_text_in_any_case(part)? || found)
        })
    };
    match ast {
        Ast::Empty(_) | Ast::Literal(_) => Some(false),
        Ast::Flags(set) => Some(ignores_case(&set.flags)),
        Ast::ClassBracketed(class) if !class.negated && is_one_letter(&class.kind) => Some(true),
        Ast::Repetition(repeated) => fixed_text_in_any_case(&repeated.ast),
        Ast::Group(group) => {
            let inner = fixed_text_in_any_case(&group.ast)?;
            Some(inner || group.flags().is_some_and(ignores_case))
        }
        Ast::Alternation(members) => any(&members.asts),
        Ast::Concat(parts) => any(&parts.asts),
        _ => None,
    }
}

/// Whether a class lists the cases of one letter, such as `[Ii]`.
fn is_one_letter(class: &ClassSet) -> bool {
    let lower = |literal: &Literal| literal.c.to_lowercase().collect::<String>();
    match class {
        ClassSet::Item(ClassSetItem::Union(union)) => {
            let mut letters = union.items.iter().map(|item| match item {
                ClassSetItem::Literal(literal) => Some(lower(literal)),
                _ => None,
            });
            letters
                .next()
                .flatten()
                .is_some_and(|first| letters.all(|letter| letter.as_ref() == Some(&first)))
        }
        _ => false,
    }
}

/// The pattern that the lexer matches for a token.
///
/// Tree-sitter skips separators inside the automaton of the next token. A
/// fixed text that starts with one, such as the `'\n'` that ends a C
/// directive, therefore also takes repetitions of that character before it.
fn matched_pattern<'a>(grammar: &Grammar, id: SymbolId, token: &'a Token) -> Cow<'a, TokenPattern> {
    let pattern = Cow::Borrowed(&token.pattern);
    let TokenPattern::String(text) = &token.pattern else {
        return pattern;
    };
    let Some(first) = text.chars().next().filter(|first| first.is_whitespace()) else {
        return pattern;
    };
    let separates = grammar
        .lexical_metadata
        .iter()
        .any(|(separator, metadata)| {
            metadata.lexical_priority == SEPARATOR_PRIORITY
                && matches!(
                    grammar.tokens.get(separator).map(|token| &token.pattern),
                    Some(TokenPattern::Regex(regex)) if matches_character(regex, first)
                )
        });
    if !separates || grammar.lexical_metadata_for(id).immediate {
        return pattern;
    }
    let first = regex_syntax::escape(&first.to_string());
    let text = regex_syntax::escape(text);
    Cow::Owned(TokenPattern::Regex(format!(
        "{LONGEST_MATCH_PREFIX}(?:{first})*{text}"
    )))
}

fn matches_character(regex: &str, character: char) -> bool {
    let mut bytes = [0; 4];
    let text = character.encode_utf8(&mut bytes);
    ascii_shorthand_classes(regex)
        .and_then(|regex| dfa::DfaPattern::lower(&regex))
        .is_some_and(|automaton| {
            let end = text
                .bytes()
                .fold(automaton.start(), |state, byte| automaton.next(state, byte));
            automaton.matches(end)
        })
}

fn checked_candidate(
    grammar: &Grammar,
    token: &adze_ir::Token,
    word: bool,
) -> crate::Result<CandidatePattern> {
    pattern_to_candidate(&token.pattern, word).ok_or_else(|| {
        let source = pattern_error(&token.name, &token.pattern);
        crate::TableGenError::UnsupportedLexerPattern {
            grammar: grammar.name.clone(),
            source,
        }
    })
}

fn pattern_to_candidate(pattern: &TokenPattern, _is_word_token: bool) -> Option<CandidatePattern> {
    match pattern {
        TokenPattern::String(value) => {
            (!value.is_empty()).then(|| CandidatePattern::Literal(value.as_bytes().to_vec()))
        }
        TokenPattern::Regex(regex) => {
            // Word metadata determines keyword handling, never a pattern fallback.
            // Canonical spellings (XID_Start/XID_Continue exclude `_`, so the
            // underscore stays explicit in both classes):
            //   [\p{XID_Start}_][\p{XID_Continue}_]*  |  \p{XID_Start}\p{XID_Continue}*
            if matches!(
                regex.as_str(),
                r"[\p{XID_Start}_][\p{XID_Continue}_]*" | r"\p{XID_Start}\p{XID_Continue}*"
            ) {
                return Some(CandidatePattern::UnicodeIdentifier);
            }
            if let Some(pattern) = BytePattern::from_regex(regex) {
                return Some(CandidatePattern::Byte(pattern));
            }
            // As for WordPlus, the native lexer uses ASCII word characters.
            if matches!(regex.as_str(), r"[a-zA-Z_][a-zA-Z0-9_]*" | r"[a-zA-Z_]\w*") {
                return Some(CandidatePattern::Identifier);
            }
            if regex.len() == 1 && !regex_syntax::is_meta_character(regex.as_bytes()[0] as char) {
                return Some(CandidatePattern::Literal(regex.as_bytes().to_vec()));
            }
            match regex.as_str() {
                r"\n" => Some(CandidatePattern::Literal(vec![b'\n'])),
                r"\r" => Some(CandidatePattern::Literal(vec![b'\r'])),
                r"\t" => Some(CandidatePattern::Literal(vec![b'\t'])),
                r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?" => Some(CandidatePattern::DecimalNumber),
                r"\d+" | r"[0-9]+" => Some(CandidatePattern::DigitPlus),
                r"\w+" => Some(CandidatePattern::WordPlus),
                r"[a-z]" => Some(CandidatePattern::CharClass(b"abcdefghijklmnopqrstuvwxyz")),
                r"[a-z]+" => Some(CandidatePattern::LowerPlus),
                r"[-+*/]" => Some(CandidatePattern::CharClass(b"-+*/")),
                // `\s` is exactly one whitespace char; a run matcher would
                // swallow a following newline+indent as one extra token.
                r"\s" => Some(CandidatePattern::WhitespaceSingle),
                r"\s+" => Some(CandidatePattern::Whitespace),
                r"[ \t]+" => Some(CandidatePattern::ByteClassPlus(b" \t")),
                r"[ \t\r\n]+" => Some(CandidatePattern::ByteClassPlus(b" \t\r\n")),
                r"[a-zA-Z_$][a-zA-Z0-9_$]*" => Some(CandidatePattern::DollarIdentifier),
                r"'([^'\\]|\\.)*'" => Some(CandidatePattern::QuotedString(b'\'')),
                r#""([^"\\]|\\.)*""# => Some(CandidatePattern::QuotedString(b'"')),
                // Word metadata does not widen a declared character class.
                _ => {
                    let regex = &*shorthand::ascii_shorthand_classes(regex)?;
                    BytePattern::ascii_class(regex)
                        .map(CandidatePattern::Byte)
                        .or_else(|| {
                            simple::SimplePattern::lower(regex).map(CandidatePattern::Simple)
                        })
                        .or_else(|| {
                            dfa::DfaPattern::lower(regex)
                                .map(|pattern| CandidatePattern::Dfa(std::sync::Arc::new(pattern)))
                        })
                }
            }
        }
    }
}

/// Whether the pattern uses the shared matcher for Unicode identifiers.
pub(crate) fn is_unicode_identifier(pattern: &TokenPattern) -> bool {
    matches!(
        pattern_to_candidate(pattern, false),
        Some(CandidatePattern::UnicodeIdentifier)
    )
}

/// Explain why the emitter cannot represent this exact pattern.
/// Word metadata does not make arbitrary expressions identifiers.
pub fn unsupported_pattern_reason(pattern: &TokenPattern, is_word_token: bool) -> Option<String> {
    if pattern_to_candidate(pattern, is_word_token).is_some() {
        return None;
    }
    Some(pattern_error("token", pattern).to_string())
}

/// Return the error for a pattern that the emitter cannot represent.
/// `owner` names the token or rule in the message.
pub fn unsupported_pattern(
    owner: &str,
    pattern: &TokenPattern,
) -> Option<adze_ir::LexicalPatternError> {
    pattern_to_candidate(pattern, false)
        .is_none()
        .then(|| pattern_error(owner, pattern))
}

fn pattern_error(owner: &str, pattern: &TokenPattern) -> adze_ir::LexicalPatternError {
    if let Err(error) = adze_ir::validate_token_pattern(owner, pattern) {
        return error;
    }
    let (text, message) = match pattern {
        TokenPattern::Regex(text) => {
            let message = match regex_syntax::Parser::new().parse(text) {
                Err(error) => format!("invalid regex: {error}"),
                Ok(hir) if hir.properties().minimum_len() == Some(0) =>
                    "zero-width token: use a pattern that consumes input".to_string(),
                Ok(hir) if !hir.properties().look_set().is_empty() =>
                    "a token cannot use anchors or word boundaries: remove `^`, `$` or `\\b` and express the boundary in grammar rules".to_string(),
                Ok(_) => "the pattern needs a larger automaton than the pure-Rust lexer emits. Simplify it or split the pattern into grammar rules".to_string(),
            };
            (text, message)
        }
        TokenPattern::String(text) => (text, "use a nonempty literal".to_string()),
    };
    adze_ir::LexicalPatternError {
        owner: owner.to_string(),
        pattern: text.clone(),
        message,
    }
}

/// Byte width of the UTF-8 sequence starting with `first`, or `None` for bytes
/// that can never start a character (continuation bytes, overlong leads
/// `0xC0..=0xC1`, `0xF5..=0xFF`). Tablegen-side oracle for the generated
/// `utf8_char_width` helper; the two must agree.
#[cfg(test)]
fn utf8_sequence_width(first: u8) -> Option<usize> {
    match first {
        0x00..=0x7F => Some(1),
        0xC2..=0xDF => Some(2),
        0xE0..=0xEF => Some(3),
        0xF0..=0xF4 => Some(4),
        _ => None,
    }
}

/// Decode the character at `input[pos]` with full validation (continuation
/// bytes, overlong forms, surrogates, `> U+10FFFF`, truncation). Returns
/// `(code_point, byte_len)`; `None` fails closed. Oracle for the generated
/// `lexer_utf8_char_at_rel`; the two must agree.
#[cfg(test)]
fn decode_utf8_at(input: &[u8], pos: usize) -> Option<(u32, usize)> {
    let b0 = *input.get(pos)?;
    if b0 < 0x80 {
        return Some((u32::from(b0), 1));
    }
    let width = utf8_sequence_width(b0)?;
    if width < 2 {
        return None;
    }
    let b1 = *input.get(pos + 1)?;
    if !(0x80..=0xBF).contains(&b1) {
        return None;
    }
    if width == 2 {
        return Some((((u32::from(b0) & 0x1F) << 6) | (u32::from(b1) & 0x3F), 2));
    }
    let b2 = *input.get(pos + 2)?;
    if !(0x80..=0xBF).contains(&b2) {
        return None;
    }
    if width == 3 {
        let cp =
            ((u32::from(b0) & 0x0F) << 12) | ((u32::from(b1) & 0x3F) << 6) | (u32::from(b2) & 0x3F);
        if cp < 0x800 || matches!(cp, 0xD800..=0xDFFF) {
            return None;
        }
        return Some((cp, 3));
    }
    let b3 = *input.get(pos + 3)?;
    if !matches!(b3, 0x80..=0xBF) {
        return None;
    }
    let cp = ((u32::from(b0) & 0x07) << 18)
        | ((u32::from(b1) & 0x3F) << 12)
        | ((u32::from(b2) & 0x3F) << 6)
        | (u32::from(b3) & 0x3F);
    if !(0x10000..=0x10FFFF).contains(&cp) {
        return None;
    }
    Some((cp, 4))
}

/// Unicode identifier-start predicate (XID_Start approximation). ASCII fast
/// path is exact (`A-Z`, `a-z`, `_`); non-ASCII defers to
/// `char::is_alphabetic`. See the generated `is_unicode_ident_start` for the
/// documented deviation; the two must agree.
#[cfg(test)]
fn is_unicode_ident_start(cp: u32) -> bool {
    matches!(cp, 0x41..=0x5A | 0x61..=0x7A | 0x5F)
        || (cp >= 0x80 && char::from_u32(cp).is_some_and(|c| c.is_alphabetic()))
}

/// Mn/Mc combining-mark ranges admitted as identifier-continue beyond what
/// `char::is_alphanumeric` covers. Partial table (not full Mn/Mc): grammars
/// needing wider scripts own their candidate spelling.
#[cfg(test)]
fn is_combining_mark(cp: u32) -> bool {
    matches!(
        cp,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

/// Unicode identifier-continue predicate (XID_Continue approximation). Oracle
/// for the generated `is_unicode_ident_continue`; the two must agree.
#[cfg(test)]
fn is_unicode_ident_continue(cp: u32) -> bool {
    if is_unicode_ident_start(cp) || matches!(cp, 0x30..=0x39) {
        return true;
    }
    if cp < 0x80 {
        return false;
    }
    char::from_u32(cp).is_some_and(|c| c.is_alphanumeric()) || is_combining_mark(cp)
}

/// Match a unicode identifier at the start of `input`, returning its byte
/// length, or `None` when no valid identifier starts here. Invalid UTF-8 at
/// the cursor fails closed (`None`, cursor never advances). Multi-byte
/// characters are consumed whole: boundaries always fall on char boundaries.
#[cfg(test)]
pub(crate) fn unicode_ident_match_len(input: &[u8]) -> Option<usize> {
    let (cp, width) = decode_utf8_at(input, 0)?;
    if !is_unicode_ident_start(cp) {
        return None;
    }
    let mut len = width;
    while let Some((cp, width)) = decode_utf8_at(input, len) {
        if !is_unicode_ident_continue(cp) {
            break;
        }
        len += width;
    }
    Some(len)
}

/// Decimal-number oracle for `(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?`. Mirrors
/// the generated `DecimalNumber` match expression; the two must agree.
#[cfg(test)]
fn decimal_match_len(input: &[u8]) -> Option<usize> {
    let digit_at = |i: usize| input.get(i).is_some_and(u8::is_ascii_digit);
    let mut len;
    let mut int_digits = 0;
    while digit_at(int_digits) {
        int_digits += 1;
    }
    if int_digits > 0 {
        len = int_digits;
        if input.get(len) == Some(&b'.') {
            len += 1;
            while digit_at(len) {
                len += 1;
            }
        }
    } else if input.first() == Some(&b'.') && digit_at(1) {
        len = 1;
        while digit_at(len) {
            len += 1;
        }
    } else {
        return None;
    }
    if matches!(input.get(len), Some(b'e' | b'E')) {
        let mut exp_len = len + 1;
        if matches!(input.get(exp_len), Some(b'+' | b'-')) {
            exp_len += 1;
        }
        let exp_start = exp_len;
        while digit_at(exp_len) {
            exp_len += 1;
        }
        if exp_len > exp_start {
            len = exp_len;
        }
    }
    // A number may not be glued to a following number or identifier:
    // `1.5.5` would otherwise lex as `1.5` + `.5` and `1abc` as `1` + `abc`,
    // letting a parser split them into separate statements. A `.` followed
    // by a non-digit (member access, `1.5.toString`) stays allowed.
    match input.get(len) {
        Some(b'.') if digit_at(len + 1) => return None,
        Some(&next) if next.is_ascii_alphabetic() || next == b'_' || next == b'$' => return None,
        Some(&next) if next >= 0x80 => {
            let (cp, _) = decode_utf8_at(input, len)?;
            if is_unicode_ident_continue(cp) {
                return None;
            }
        }
        _ => {}
    }
    Some(len)
}

fn build_lex_state_eligibility(parse_table: &ParseTable) -> BTreeMap<u16, BTreeSet<usize>> {
    let mut map: BTreeMap<u16, BTreeSet<usize>> = BTreeMap::new();
    for (state_idx, row) in parse_table.action_table.iter().enumerate() {
        let lex_state = parse_table
            .lex_modes
            .get(state_idx)
            .map(|mode| mode.lex_state)
            .unwrap_or(0);
        let entry = map.entry(lex_state).or_default();
        for (col_idx, cell) in row.iter().enumerate() {
            // Lexing precedes reduction: a real lookahead may first drive a
            // Reduce action before it becomes shiftable (#1174).
            if cell.iter().any(Action::uses_lookahead) {
                entry.insert(col_idx);
            }
        }
    }
    map
}

impl CandidatePattern {
    fn max_length(&self) -> usize {
        match self {
            CandidatePattern::Literal(bytes) => bytes.len(),
            CandidatePattern::DigitPlus
            | CandidatePattern::WordPlus
            | CandidatePattern::LowerPlus
            | CandidatePattern::Identifier
            | CandidatePattern::UnicodeIdentifier
            | CandidatePattern::ByteClassPlus(_)
            | CandidatePattern::DollarIdentifier
            | CandidatePattern::DecimalNumber
            | CandidatePattern::QuotedString(_)
            | CandidatePattern::Whitespace => usize::MAX,
            CandidatePattern::CharClass(_) | CandidatePattern::WhitespaceSingle => 1,
            CandidatePattern::Byte(pattern) => pattern.max_length(),
            CandidatePattern::Simple(pattern) => pattern.max_length,
            CandidatePattern::Dfa(pattern) => pattern.max_length,
        }
    }
}

fn generate_mode_arm(
    lex_state: u16,
    mode: &ModeCandidates,
    shared: &BTreeMap<u16, (u16, &LexCandidate)>,
    returns_match: bool,
) -> TokenStream {
    if mode.eligible.is_empty() {
        return if returns_match {
            quote! { #lex_state => (None, 0, i16::MIN), }
        } else {
            quote! { #lex_state => false, }
        };
    }
    let word = mode
        .word_boundary
        .as_ref()
        .map(|(_, longest)| word_matcher_name(*longest));
    // Immediate tokens allow no whitespace in front. They come last, so that
    // the tokens allowed after whitespace are the start of the same list.
    let (after_space, immediate): (Vec<_>, Vec<_>) = mode
        .eligible
        .iter()
        .filter_map(|candidate| shared.get(&candidate.symbol_index))
        .partition(|(_, candidate)| !candidate.metadata.immediate);
    let tokens = after_space
        .iter()
        .chain(&immediate)
        .map(|(place, _)| place)
        .collect::<Vec<_>>();
    let own = mode
        .eligible
        .iter()
        .filter(|candidate| !shared.contains_key(&candidate.symbol_index))
        .collect::<Vec<_>>();

    let mutable = (!own.is_empty()).then(|| quote! { mut });
    let best_shared = if tokens.is_empty() {
        quote! { (None, 0, i16::MIN) }
    } else {
        let word = match &word {
            Some(word) => quote! { Some(#word) },
            None => quote! { None },
        };
        let list = quote! { &[#(#tokens),*] };
        let list = if immediate.is_empty() {
            list
        } else {
            let allowed = after_space.len();
            quote! { if after_separator { &(#list)[..#allowed] } else { #list } }
        };
        quote! { unsafe { match_shared_tokens(lexer, #list, #word) } }
    };
    let boundary = word
        .filter(|_| own.iter().any(|candidate| candidate.text_len.is_some()))
        .map(|word| {
            quote! { let word_len = ::std::cell::LazyCell::new(|| unsafe { #word(lexer) }); }
        });
    let candidate_blocks = own.iter().map(|candidate| {
        let block = generate_candidate_block(candidate, boundary.is_some());
        if candidate.metadata.immediate {
            quote! { if !after_separator { #block } }
        } else {
            block
        }
    });

    let result = if returns_match {
        quote! { (best_sym, best_len, best_pri) }
    } else {
        quote! {
            let _ = best_pri;
            unsafe { accept_match(outer, best_sym, best_len) }
        }
    };

    quote! {
        #lex_state => {
            let (#mutable best_sym, #mutable best_len, #mutable best_pri): (Option<u16>, usize, i16) = #best_shared;

            #boundary
            #(#candidate_blocks)*

            #result
        }
    }
}

fn generate_candidate_block(candidate: &LexCandidate, check_word: bool) -> TokenStream {
    let sym = candidate.symbol_index;
    let pri = candidate.metadata.lexical_priority;
    let match_expr = generate_match_expr(&candidate.pattern, None);
    let boundary = (check_word && candidate.text_len.is_some())
        .then(|| quote! { && word_len.is_none_or(|word| word <= len) });

    quote! {
        match (|| unsafe { #match_expr })() {
            Some(len) if len > 0 #boundary => {
                let replace = match best_sym {
                    None => true,
                    Some(old_sym) => better_match(#sym, len, #pri, old_sym, best_len, best_pri),
                };
                if replace {
                    best_sym = Some(#sym);
                    best_len = len;
                    best_pri = #pri;
                }
            }
            _ => {}
        }
    }
}

fn generate_match_expr(pattern: &CandidatePattern, literal_limit: Option<usize>) -> TokenStream {
    // Only monotone runs may stop early. Matchers with required suffixes or
    // trailing exclusions (e.g. quoted strings and decimals) must finish.
    let stop = literal_limit.map(|limit| quote! { if len > #limit { return Some(len); } });
    match pattern {
        CandidatePattern::Literal(bytes) => {
            let byte_checks = bytes.iter().enumerate().map(|(idx, byte)| {
                let b = *byte as u32;
                let offset = idx;
                quote! {
                    if lexer_byte_at_rel(lexer, #offset) != #b {
                        return None;
                    }
                }
            });
            let len = bytes.len();
            quote! {
                if !lexer_has(lexer, #len) {
                    return None;
                }
                #(#byte_checks)*
                Some(#len)
            }
        }
        CandidatePattern::DigitPlus => quote! {
            if !((lexer_byte_at_rel(lexer, 0) as u8).is_ascii_digit()) {
                return None;
            }
            let mut len = 1usize;
            while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_digit() {
                len += 1;
                #stop
            }
            Some(len)
        },
        CandidatePattern::WordPlus => quote! {
            if !is_word_char(lexer_byte_at_rel(lexer, 0)) {
                return None;
            }
            let mut len = 1usize;
            while is_word_char(lexer_byte_at_rel(lexer, len)) {
                len += 1;
                #stop
            }
            Some(len)
        },
        CandidatePattern::LowerPlus => quote! {
            if !(lexer_byte_at_rel(lexer, 0) as u8).is_ascii_lowercase() {
                return None;
            }
            let mut len = 1usize;
            while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_lowercase() {
                len += 1;
                #stop
            }
            Some(len)
        },
        CandidatePattern::Byte(pattern) => pattern.generate(stop.as_ref()),
        CandidatePattern::Simple(pattern) => pattern.generate(literal_limit),
        // A DFA may need its whole match to settle a boundary, so it never
        // stops early at the literal limit.
        CandidatePattern::Dfa(pattern) => pattern.generate(),
        CandidatePattern::Identifier => quote! {
            if !is_identifier_start(lexer_byte_at_rel(lexer, 0)) {
                return None;
            }
            let mut len = 1usize;
            while is_word_char(lexer_byte_at_rel(lexer, len)) {
                len += 1;
                #stop
            }
            Some(len)
        },
        CandidatePattern::UnicodeIdentifier => quote! {
            {
                let (mut len, first_cp) = lexer_utf8_char_at_rel(lexer, 0);
                if len == 0 || !is_unicode_ident_start(first_cp) {
                    return None;
                }
                loop {
                    let (width, cp) = lexer_utf8_char_at_rel(lexer, len);
                    if width == 0 || !is_unicode_ident_continue(cp) {
                        break;
                    }
                    len += width;
                    #stop
                }
                Some(len)
            }
        },
        CandidatePattern::CharClass(chars) => {
            let checks = chars.iter().map(|ch| {
                let c = *ch as u32;
                quote! { first == #c }
            });
            quote! {
                let first = lexer_byte_at_rel(lexer, 0);
                if first == 0 {
                    return None;
                }
                if #(#checks)||* {
                    Some(1)
                } else {
                    None
                }
            }
        }
        CandidatePattern::ByteClassPlus(chars) => {
            let checks = chars.iter().map(|ch| {
                let byte = *ch as u32;
                quote! { byte == #byte }
            });
            quote! {
                let mut len = 0usize;
                loop {
                    let byte = lexer_byte_at_rel(lexer, len);
                    if !(#(#checks)||*) {
                        break;
                    }
                    len += 1;
                    #stop
                }
                if len == 0 {
                    return None;
                }
                Some(len)
            }
        }
        CandidatePattern::DollarIdentifier => quote! {
            let first = lexer_byte_at_rel(lexer, 0) as u8;
            if !(first.is_ascii_alphabetic() || first == b'_' || first == b'$') {
                return None;
            }
            let mut len = 1usize;
            loop {
                let byte = lexer_byte_at_rel(lexer, len) as u8;
                if !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$') {
                    break;
                }
                len += 1;
                #stop
            }
            Some(len)
        },
        CandidatePattern::DecimalNumber => quote! {
            let first = lexer_byte_at_rel(lexer, 0) as u8;
            let mut len = 0usize;
            if first.is_ascii_digit() {
                while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_digit() {
                    len += 1;
                }
                if lexer_byte_at_rel(lexer, len) == b'.' as u32 {
                    len += 1;
                    while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_digit() {
                        len += 1;
                    }
                }
            } else if first == b'.' {
                if !(lexer_byte_at_rel(lexer, 1) as u8).is_ascii_digit() {
                    return None;
                }
                len = 1;
                while (lexer_byte_at_rel(lexer, len) as u8).is_ascii_digit() {
                    len += 1;
                }
            } else {
                return None;
            }
            let exp_marker = lexer_byte_at_rel(lexer, len) as u8;
            if exp_marker == b'e' || exp_marker == b'E' {
                let mut exp_len = len + 1;
                let sign = lexer_byte_at_rel(lexer, exp_len) as u8;
                if sign == b'+' || sign == b'-' {
                    exp_len += 1;
                }
                if (lexer_byte_at_rel(lexer, exp_len) as u8).is_ascii_digit() {
                    while (lexer_byte_at_rel(lexer, exp_len) as u8).is_ascii_digit() {
                        exp_len += 1;
                    }
                    len = exp_len;
                }
            }
            // Mirror of `decimal_match_len` boundary: fail closed when a
            // number is glued to a following number/identifier (`1.5.5`,
            // `1abc`); `.` + non-digit (member access) stays allowed.
            let next = lexer_byte_at_rel(lexer, len) as u8;
            if next == b'.' {
                if (lexer_byte_at_rel(lexer, len + 1) as u8).is_ascii_digit() {
                    return None;
                }
            } else if next.is_ascii_alphabetic() || next == b'_' || next == b'$' {
                return None;
            } else if next >= 0x80 {
                // Use the identifier matcher's scalar boundary. Leave a
                // punctuation mark or other non-identifier for the next
                // token or its diagnostic. Invalid UTF-8 stays refused.
                let (width, cp) = lexer_utf8_char_at_rel(lexer, len);
                if width == 0 || is_unicode_ident_continue(cp) {
                    return None;
                }
            }
            Some(len)
        },
        // Mirror of `quoted_string_match_len`; the two must agree.
        CandidatePattern::QuotedString(quote_byte) => {
            let quote = *quote_byte as u32;
            quote! {
                if lexer_byte_at_rel(lexer, 0) != #quote {
                    return None;
                }
                let mut len = 1usize;
                loop {
                    let byte = lexer_byte_at_rel(lexer, len);
                    if byte == 0 {
                        return None;
                    }
                    if byte == 92u32 {
                        // `\.` requires a following byte and `.` excludes `\n`.
                        let next = lexer_byte_at_rel(lexer, len + 1);
                        if next == 0 || next == b'\n' as u32 {
                            return None;
                        }
                        len += 2;
                        continue;
                    }
                    if byte == #quote {
                        return Some(len + 1);
                    }
                    len += 1;
                }
            }
        }
        CandidatePattern::Whitespace => quote! {
            let mut len = 0usize;
            loop {
                // `is_ascii_whitespace` omits the vertical tab.
                let byte = lexer_byte_at_rel(lexer, len) as u8;
                if !(byte.is_ascii_whitespace() || byte == 0x0b) {
                    break;
                }
                len += 1;
                #stop
            }
            if len == 0 {
                return None;
            }
            Some(len)
        },
        // `\s` is one char (incl. vertical tab, which `is_ascii_whitespace`
        // omits); a run matcher would swallow newline+indent as one token.
        CandidatePattern::WhitespaceSingle => quote! {
            let first = lexer_byte_at_rel(lexer, 0) as u8;
            if first.is_ascii_whitespace() || first == 0x0b {
                Some(1)
            } else {
                None
            }
        },
    }
}

/// Quoted-string oracle for `'([^'\\]|\\.)*'` / `"([^"\\]|\\.)*"`.
/// Mirrors the generated `QuotedString` match expression; the two must agree.
/// An escaped char (`\\.`) is consumed as a pair, except a newline, which
/// regex `.` excludes; unterminated input fails closed.
#[cfg(test)]
fn quoted_string_match_len(input: &[u8], quote: u8) -> Option<usize> {
    if input.first() != Some(&quote) {
        return None;
    }
    let mut len = 1;
    loop {
        match input.get(len) {
            None => return None,
            Some(&b) if b == quote => return Some(len + 1),
            Some(b'\\') => match input.get(len + 1) {
                Some(b'\n') | None => return None,
                Some(_) => len += 2,
            },
            Some(_) => len += 1,
        }
    }
}

#[cfg(test)]
mod unicode_candidate_tests {
    use super::*;
    use adze_ir::Token;

    fn regex_candidate(pattern: &str) -> Option<CandidatePattern> {
        pattern_to_candidate(&TokenPattern::Regex(pattern.to_string()), false)
    }

    fn discriminant_name(pattern: &CandidatePattern) -> &'static str {
        match pattern {
            CandidatePattern::Literal(_) => "Literal",
            CandidatePattern::DigitPlus => "DigitPlus",
            CandidatePattern::WordPlus => "WordPlus",
            CandidatePattern::LowerPlus => "LowerPlus",
            CandidatePattern::Identifier => "Identifier",
            CandidatePattern::UnicodeIdentifier => "UnicodeIdentifier",
            CandidatePattern::CharClass(_) => "CharClass",
            CandidatePattern::ByteClassPlus(_) => "ByteClassPlus",
            CandidatePattern::Byte(_) => "Byte",
            CandidatePattern::Simple(_) => "Simple",
            CandidatePattern::Dfa(_) => "Dfa",
            CandidatePattern::Whitespace => "Whitespace",
            CandidatePattern::DollarIdentifier => "DollarIdentifier",
            CandidatePattern::WhitespaceSingle => "WhitespaceSingle",
            CandidatePattern::DecimalNumber => "DecimalNumber",
            CandidatePattern::QuotedString(_) => "QuotedString",
        }
    }

    #[test]
    fn javascript_token_spellings_have_candidates() {
        let cases = [
            (r"[a-zA-Z_$][a-zA-Z0-9_$]*", "DollarIdentifier"),
            (r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?", "DecimalNumber"),
            (r"'([^'\\]|\\.)*'", "QuotedString"),
            (r#""([^"\\]|\\.)*""#, "QuotedString"),
        ];
        for (spelling, expected) in cases {
            let candidate = regex_candidate(spelling);
            assert_eq!(
                candidate.as_ref().map(discriminant_name),
                Some(expected),
                "{spelling} must have a lexer candidate"
            );
            assert!(
                unsupported_pattern_reason(&TokenPattern::Regex(spelling.to_string()), false)
                    .is_none(),
                "{spelling} must not be reported unsupported"
            );
        }
        // Generated matchers must contain the distinguishing checks.
        let ident = generate_match_expr(&CandidatePattern::DollarIdentifier, None).to_string();
        assert!(ident.contains("36u8") || ident.contains("b'$'") || ident.contains("$"));
        let quoted = generate_match_expr(&CandidatePattern::QuotedString(b'\''), None).to_string();
        assert!(
            quoted.contains("92u32"),
            "quoted matcher must handle escapes: {quoted}"
        );
    }

    #[test]
    fn quoted_string_spellings_have_candidates() {
        assert!(matches!(
            regex_candidate(r"'([^'\\]|\\.)*'"),
            Some(CandidatePattern::QuotedString(b'\''))
        ));
        assert!(matches!(
            regex_candidate(r#""([^"\\]|\\.)*""#),
            Some(CandidatePattern::QuotedString(b'"'))
        ));
        for spelling in [r"'([^'\\]|\\.)*'", r#""([^"\\]|\\.)*""#] {
            assert!(
                unsupported_pattern_reason(&TokenPattern::Regex(spelling.to_string()), false)
                    .is_none(),
                "{spelling} must not be reported unsupported"
            );
        }
        assert_eq!(quoted_string_match_len(b"\"hi\"", b'"'), Some(4));
        assert_eq!(quoted_string_match_len(b"'hi'", b'\''), Some(4));
        assert_eq!(quoted_string_match_len(b"\"\"", b'"'), Some(2));
        assert_eq!(quoted_string_match_len(b"\"hi\" +", b'"'), Some(4));
        assert_eq!(quoted_string_match_len(br#""a\"b""#, b'"'), Some(6));
        assert_eq!(quoted_string_match_len(br"'a\'b'", b'\''), Some(6));
        assert_eq!(quoted_string_match_len(b"\"it's\"", b'"'), Some(6));
        // Bare newline is content (`[^"\\]` includes it); only `\.` excludes it.
        assert_eq!(quoted_string_match_len(b"\"a\nb\"", b'"'), Some(5));
        // Unterminated, escaped closing quote, wrong opener fail closed.
        assert_eq!(quoted_string_match_len(b"\"hi", b'"'), None);
        assert_eq!(quoted_string_match_len(br#""hi\"#, b'"'), None);
        assert_eq!(quoted_string_match_len(b"x\"hi\"", b'"'), None);
        assert_eq!(quoted_string_match_len(b"", b'"'), None);
        // Review repair: `\.` must not escape a newline (regex `.` excludes `\n`);
        // the prior matcher consumed `\<LF>` as an escape pair.
        assert_eq!(quoted_string_match_len(b"\"a\\\nb\"", b'"'), None);
        assert_eq!(quoted_string_match_len(b"'a\\\nb'", b'\''), None);
    }

    #[test]
    fn unicode_identifier_spellings_yield_unicode_identifier() {
        for spelling in [
            r"[\p{XID_Start}_][\p{XID_Continue}_]*",
            r"\p{XID_Start}\p{XID_Continue}*",
        ] {
            let candidate = regex_candidate(spelling);
            assert!(
                matches!(candidate, Some(CandidatePattern::UnicodeIdentifier)),
                "{spelling} must lower to UnicodeIdentifier, got {candidate:?}",
            );
            // Word-token or not, the spelling keeps its candidate.
            assert!(matches!(
                pattern_to_candidate(&TokenPattern::Regex(spelling.to_string()), true),
                Some(CandidatePattern::UnicodeIdentifier)
            ));
        }
    }

    #[test]
    fn test_generated_byte_patterns_and_support_report_agree() {
        for (spelling, expected) in [
            (r"[a-z][a-z0-9]*", BytePattern::LowerIdentifier),
            (r"[a-z_]+", BytePattern::LowerWord),
            (r"[a-zA-Z0-9]", BytePattern::Alphanumeric),
            (r#""[^"]*""#, BytePattern::PlainQuoted),
            (r#""[^"]*"|'[^']*'"#, BytePattern::EitherPlainQuote),
            (r"\d+(?:\.\d+)?", BytePattern::Fraction { required: false }),
            (r"#[^\r\n]*", BytePattern::Line(b"#")),
            (r"[#;][^\n\r]*", BytePattern::Line(b"#;")),
            (r"[^\n\r]+", BytePattern::Line(b"")),
        ] {
            let token = TokenPattern::Regex(spelling.into());
            for word in [false, true] {
                assert_eq!(unsupported_pattern_reason(&token, word), None);
                let Some(CandidatePattern::Byte(actual)) = pattern_to_candidate(&token, word)
                else {
                    panic!("missing {spelling} with word={word}");
                };
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn ascii_lowerings_unchanged() {
        let cases = [
            (r"[a-zA-Z_][a-zA-Z0-9_]*", "Identifier"),
            (r"\d+", "DigitPlus"),
            (r"[0-9]+", "DigitPlus"),
            (r"\w+", "WordPlus"),
            (r"[a-z]+", "LowerPlus"),
            (r"[-+*/]", "CharClass"),
            (r"\s", "WhitespaceSingle"),
            (r"\s+", "Whitespace"),
            (r"[ \t\r\n]+", "ByteClassPlus"),
            (r"#[^\r\n]*", "Byte"),
            ("x", "Literal"),
        ];
        for (spelling, expected) in cases {
            let candidate = regex_candidate(spelling);
            assert_eq!(
                candidate.as_ref().map(discriminant_name),
                Some(expected),
                "{spelling} lowering changed",
            );
        }
        // ASCII identifier still lowers even as the word token.
        assert!(matches!(
            pattern_to_candidate(
                &TokenPattern::Regex(r"[a-zA-Z_][a-zA-Z0-9_]*".to_string()),
                true
            ),
            Some(CandidatePattern::Identifier)
        ));
        // Bare string literals still lower to Literal.
        assert!(matches!(
            pattern_to_candidate(&TokenPattern::String("if".to_string()), false),
            Some(CandidatePattern::Literal(_))
        ));
    }

    /// Mode-eligibility witness for the JS declarator rejection: with a parse
    /// table, candidates are filtered per lex state, so the identifier token
    /// must survive in the state after `let` (whose only lookaheads are the
    /// identifier and whitespace), not just exist as a pattern candidate.
    /// Before the DollarIdentifier candidate existed, that state produced no
    /// token at the declarator byte (`found: 0`, `expected: [14, 34]` in the
    /// real grammar, whose token indices are 14 and 34 respectively).
    #[test]
    fn declarator_lex_state_keeps_dollar_identifier_candidate() {
        use adze_glr_core::{Action, LexMode};
        use adze_ir::StateId;

        let mut grammar = Grammar::default();
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "let".to_string(),
                pattern: TokenPattern::String("let".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "identifier".to_string(),
                pattern: TokenPattern::Regex(r"[a-zA-Z_$][a-zA-Z0-9_$]*".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(3),
            Token {
                name: "whitespace".to_string(),
                pattern: TokenPattern::Regex(r"\s+".to_string()),
                fragile: false,
            },
        );
        // Columns: 0 unused, 1 `let`, 2 identifier, 3 whitespace, 4 EOF, 5 start.
        let symbol_to_index = BTreeMap::from([
            (SymbolId(1), 1usize),
            (SymbolId(2), 2usize),
            (SymbolId(3), 3usize),
        ]);
        let shift = vec![Action::Shift(StateId(1))];
        let mut actions = vec![vec![Vec::new(); 6]; 2];
        actions[0][1] = shift.clone();
        actions[0][2] = shift.clone();
        // Declarator state: identifier (shift) and whitespace (reduce-lookahead).
        actions[1][2] = shift;
        actions[1][3] = vec![Action::Reduce(adze_ir::RuleId(0))];
        let mut parse_table = crate::test_helpers::test::make_minimal_table(
            actions,
            vec![vec![crate::test_helpers::test::INVALID; 6]; 2],
            vec![],
            SymbolId(5),
            SymbolId(4),
            0,
        );
        parse_table.lex_modes = vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            },
            LexMode {
                lex_state: 7,
                external_lex_state: 0,
            },
        ];

        let tokens =
            generate_lexer_with_table(&grammar, &symbol_to_index, Some(&parse_table)).to_string();
        let arm_start = tokens
            .find("7u16 =>")
            .expect("declarator lex state arm must be generated");
        // Bound the slice to this arm only (up to the unknown-mode arm), so
        // candidates offered by other lex states cannot satisfy these
        // assertions if states are added or reordered.
        let arm_end = tokens[arm_start..]
            .find("_ => false")
            .map(|idx| arm_start + idx)
            .unwrap_or(tokens.len());
        let arm = &tokens[arm_start..arm_end];
        assert!(
            !arm.starts_with("7u16 => false"),
            "declarator lex state must not reject every token: {arm}"
        );
        assert!(
            arm.contains("match_shared_tokens (lexer , & [0u16]"),
            "declarator mode must offer the identifier token: {arm}"
        );
        // Both lex states offer the identifier, so it is their shared token.
        assert!(
            tokens.contains("1usize] = [(2u16 , 0i16 , false , [")
                && tokens.contains("] , match_token_2)]"),
            "{tokens}"
        );
        let matcher = tokens
            .split("unsafe fn match_token_2")
            .nth(1)
            .and_then(|rest| rest.split("unsafe extern").next())
            .expect("the shared identifier matcher must be generated");
        assert!(
            matcher.contains("$"),
            "declarator mode identifier matcher must admit `$`: {matcher}"
        );
    }

    #[test]
    fn escaped_char_and_decimal_spellings_have_candidates() {
        for (spelling, byte) in [(r"\n", b'\n'), (r"\r", b'\r'), (r"\t", b'\t')] {
            assert!(
                matches!(regex_candidate(spelling), Some(CandidatePattern::Literal(ref b)) if b == &[byte]),
                "{spelling} must lower to its single-byte literal"
            );
            assert!(
                unsupported_pattern_reason(&TokenPattern::Regex(spelling.to_string()), false)
                    .is_none()
            );
        }
        assert!(matches!(
            regex_candidate(r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?"),
            Some(CandidatePattern::DecimalNumber)
        ));
        assert_eq!(decimal_match_len(b"1"), Some(1));
        assert_eq!(decimal_match_len(b"12.5 +"), Some(4));
        assert_eq!(decimal_match_len(b".5"), Some(2));
        assert_eq!(decimal_match_len(b"1."), Some(2));
        assert_eq!(decimal_match_len(b"1e10"), Some(4));
        assert_eq!(decimal_match_len(b"1.5e-3x"), None);
        // Exponent without digits leaves `e` glued to the number, so the
        // whole match fails closed; bare dot is not a number.
        assert_eq!(decimal_match_len(b"1e+"), None);
        // Glued numbers/identifiers fail closed instead of splitting into
        // two tokens a parser could read as separate statements.
        assert_eq!(decimal_match_len(b"1.5.5"), None);
        assert_eq!(decimal_match_len(b"1abc"), None);
        assert_eq!(decimal_match_len(b".5x"), None);
        // Member access after a number is not a glued number.
        assert_eq!(decimal_match_len(b"1.5.toString"), Some(3));
        assert_eq!(decimal_match_len(b"1..toString"), Some(2));
        assert_eq!(decimal_match_len(b"."), None);
        assert_eq!(decimal_match_len(b"e5"), None);
        assert_eq!(decimal_match_len(b""), None);
    }

    #[test]
    fn decimal_boundary_checks_the_next_scalar_without_consuming_it() {
        for (decimal, suffix) in [("50", "😀"), (".5", "，"), ("1.5e-3", "§"), ("2.", "\0")] {
            let source = format!("{decimal}{suffix}");
            assert_eq!(
                decimal_match_len(source.as_bytes()),
                Some(decimal.len()),
                "{source:?}"
            );
        }
        for suffix in ["π", "中", "\u{301}", "٥", "a", "_", "$"] {
            assert_eq!(decimal_match_len(format!("50{suffix}").as_bytes()), None);
        }
        for malformed in [
            b"50\xFF".as_slice(),
            b"50\xC2",
            b"50\xED\xA0\x80",
            b"50\xF0\x9F",
        ] {
            assert_eq!(decimal_match_len(malformed), None);
        }
    }

    #[test]
    fn decimal_without_an_identifier_rule_emits_boundary_helpers() {
        let mut grammar = Grammar::default();
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "amount".to_string(),
                pattern: TokenPattern::Regex(r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?".to_string()),
                fragile: false,
            },
        );
        let emitted =
            generate_lexer(&grammar, &BTreeMap::from([(SymbolId(1), 0usize)])).to_string();
        assert!(emitted.contains("fn lexer_utf8_char_at_rel"));
        assert!(emitted.contains("fn is_unicode_ident_continue"));
    }

    #[test]
    fn test_class_candidates_and_support_report_agree_for_word_tokens() {
        for word in [false, true] {
            for spelling in [r"[0-9a-f]+", r"[A-Z_]+", r"[a-cX-Z]"] {
                let pattern = TokenPattern::Regex(spelling.into());
                assert_eq!(unsupported_pattern_reason(&pattern, word), None);
                assert!(matches!(
                    pattern_to_candidate(&pattern, word),
                    Some(CandidatePattern::Byte(BytePattern::AsciiClass { .. }))
                ));
            }
            for spelling in [r"[A-Z]*", r"[Z-A]", r"[A-Z]+$"] {
                let pattern = TokenPattern::Regex(spelling.into());
                assert!(unsupported_pattern_reason(&pattern, word).is_some());
                assert!(pattern_to_candidate(&pattern, word).is_none());
            }
            // Other valid, consuming expressions fall back to a compiled DFA.
            for spelling in [r"[é]+", r"[A-Z]+[0-9]", r"[0-9a-f]+(-[0-9a-f]+)*"] {
                let pattern = TokenPattern::Regex(spelling.into());
                assert_eq!(unsupported_pattern_reason(&pattern, word), None);
                assert!(matches!(
                    pattern_to_candidate(&pattern, word),
                    Some(CandidatePattern::Dfa(_))
                ));
            }
            // Copying a candidate into another lexer mode shares its tables.
            let pattern = TokenPattern::Regex(r"[A-Z]+[0-9]".into());
            let Some(CandidatePattern::Dfa(tables)) = pattern_to_candidate(&pattern, word) else {
                panic!("expected a compiled DFA");
            };
            let CandidatePattern::Dfa(copy) = CandidatePattern::Dfa(tables.clone()).clone() else {
                unreachable!();
            };
            assert!(std::sync::Arc::ptr_eq(&tables, &copy));
        }
    }

    #[test]
    fn unsupported_regex_is_explicit_never_silent() {
        let pattern = TokenPattern::Regex(r"[0-9a-f]+$".to_string());
        assert!(
            pattern_to_candidate(&pattern, false).is_none(),
            "an anchored token must still have no candidate"
        );
        let reason = unsupported_pattern_reason(&pattern, false)
            .expect("skipped patterns must carry an explicit reason");
        assert!(
            reason.contains("[0-9a-f]+$") && reason.contains("anchors or word boundaries"),
            "reason must name the offending pattern and cause: {reason}"
        );
        let oversized = TokenPattern::Regex(r"[01]*1[01]{14}".to_string());
        let reason = unsupported_pattern_reason(&oversized, false).expect("over the limit");
        assert!(reason.contains("larger automaton"), "{reason}");
        for empty in [r"\s*", r"[ \t]*"] {
            let token = TokenPattern::Regex(empty.into());
            assert!(unsupported_pattern_reason(&token, false).is_some());
            assert!(pattern_to_candidate(&token, false).is_none());
        }
        // Supported patterns carry no reason.
        assert!(
            unsupported_pattern_reason(
                &TokenPattern::Regex(r"[a-zA-Z_][a-zA-Z0-9_]*".to_string()),
                false
            )
            .is_none()
        );
        assert!(
            unsupported_pattern_reason(
                &TokenPattern::Regex(r"[\p{XID_Start}_][\p{XID_Continue}_]*".to_string()),
                false
            )
            .is_none()
        );
    }

    #[test]
    fn unicode_identifier_lexes_whole_words() {
        // `café`: 3 ASCII bytes + 2-byte `é` (U+00E9).
        assert_eq!(unicode_ident_match_len("café".as_bytes()), Some(5));
        // Leading multi-byte char: `é`(2) + `x`(1).
        assert_eq!(unicode_ident_match_len("éx".as_bytes()), Some(3));
        // Base char + combining mark U+0301 (2 bytes in UTF-8).
        assert_eq!(unicode_ident_match_len("é".as_bytes()), Some(3));
        // CJK ideographs (Lo, 3 bytes each) lex whole.
        assert_eq!(unicode_ident_match_len("日本語".as_bytes()), Some(9));
        // Trailing ASCII digits continue the identifier.
        assert_eq!(unicode_ident_match_len("café2".as_bytes()), Some(6));
        // Identifier stops at a non-continue char without consuming it.
        assert_eq!(unicode_ident_match_len("café x".as_bytes()), Some(5));
        // Pure ASCII behaves exactly like the old Identifier candidate.
        assert_eq!(unicode_ident_match_len(b"abc"), Some(3));
        assert_eq!(unicode_ident_match_len(b"_x9"), Some(3));
        // No valid start: digits, empty input, invalid UTF-8 fail closed.
        assert_eq!(unicode_ident_match_len(b"9abc"), None);
        assert_eq!(unicode_ident_match_len(b""), None);
        assert_eq!(unicode_ident_match_len(b"\xffabc"), None);
        assert_eq!(unicode_ident_match_len(b"\xc3"), None);
        assert_eq!(unicode_ident_match_len(b"\xc0\xaf"), None);
        assert_eq!(unicode_ident_match_len(b"\xed\xa0\x80"), None);
        // Invalid UTF-8 mid-identifier stops the match without consuming it.
        assert_eq!(unicode_ident_match_len(b"ab\xffc"), Some(2));
    }

    #[test]
    fn test_word_boundary_resolves_the_explicit_token_identity() {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("word_identity")
            .token("other", "[a-z]+")
            .token("actual", "[a-z]+")
            .rule("name", vec!["actual"])
            .word_token("name")
            .wrapper_token("name", "actual")
            .start("name")
            .build();
        assert_eq!(word_terminal(&grammar), Some(SymbolId(2)));
        // A direct one-token struct rule has the same unambiguous backing.
        grammar.wrapper_token_relations.clear();
        assert_eq!(word_terminal(&grammar), Some(SymbolId(2)));
    }

    #[test]
    fn generated_unicode_matcher_decodes_utf8() {
        let tokens = generate_match_expr(&CandidatePattern::UnicodeIdentifier, None).to_string();
        for needle in [
            "lexer_utf8_char_at_rel",
            "is_unicode_ident_start",
            "is_unicode_ident_continue",
        ] {
            assert!(
                tokens.contains(needle),
                "unicode matcher must call {needle}: {tokens}"
            );
        }
    }

    #[test]
    fn test_boundary_only_word_emits_the_declared_matcher_helpers() {
        let mode = ModeCandidates {
            eligible: vec![LexCandidate {
                symbol_index: 1,
                text_len: Some(2),
                is_word: false,
                pattern: CandidatePattern::Literal(b"if".to_vec()),
                metadata: LexicalMetadata::default(),
            }],
            word_boundary: Some((CandidatePattern::UnicodeIdentifier, 2)),
        };
        let needs = helper_needs_for(&BTreeMap::from([(0, mode)]));
        assert!(needs.unicode_ident);
        assert!(!needs.word_char);
    }

    #[test]
    fn helper_needs_tracks_unicode_identifier() {
        let candidate = LexCandidate {
            symbol_index: 0,
            text_len: None,
            is_word: true,
            pattern: CandidatePattern::UnicodeIdentifier,
            metadata: LexicalMetadata::default(),
        };
        let mut modes = BTreeMap::new();
        modes.insert(
            0u16,
            ModeCandidates {
                eligible: vec![candidate],
                word_boundary: None,
            },
        );
        let needs = helper_needs_for(&modes);
        assert!(needs.unicode_ident);
        assert!(
            !needs.word_char,
            "unicode matcher must not need the ASCII helper"
        );
        assert!(!needs.identifier_start);
    }

    #[test]
    fn end_to_end_lexer_emits_unicode_helpers() {
        let mut grammar = Grammar::default();
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "identifier".to_string(),
                pattern: TokenPattern::Regex(r"[\p{XID_Start}_][\p{XID_Continue}_]*".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            SymbolId(2),
            Token {
                name: "if".to_string(),
                pattern: TokenPattern::String("if".to_string()),
                fragile: false,
            },
        );
        let symbol_to_index = BTreeMap::from([(SymbolId(1), 0usize), (SymbolId(2), 1usize)]);
        let tokens = generate_lexer(&grammar, &symbol_to_index).to_string();
        for needle in [
            "is_unicode_ident_start",
            "is_unicode_ident_continue",
            "lexer_utf8_char_at_rel",
            "utf8_char_width",
            "is_alphabetic",
            "is_alphanumeric",
        ] {
            assert!(
                tokens.contains(needle),
                "generated lexer must emit {needle}"
            );
        }
        assert!(
            !tokens.contains("is_word_char"),
            "Unicode word matching must not add an implicit ASCII word class"
        );
    }

    #[test]
    fn fixed_words_are_recognized_in_any_letter_case() {
        for (pattern, longest) in [
            ("(?i)in", Some(2)),
            // The Kelvin sign is a third case of `k`, in three bytes.
            ("(?i:key)", Some(5)),
            ("[Ii][Nn]", Some(2)),
            ("(?i)(temporary|temp)", Some(9)),
            ("(?i)not( null)?", Some(8)),
            // One spelling: a pattern keeps its meaning, unlike a text leaf.
            ("select", None),
            ("in|IN", None),
            ("[i]n", None),
            ("[a-z]+", None),
            ("[ab]", None),
            ("(?i)in[0-9]", None),
            ("[^i]", None),
            (r"\d", None),
            ("i.", None),
            ("a+", None),
            // Imported: only literals of the source, and no authored pattern.
            ("(?-U)(?:if|for)", Some(3)),
            ("(?-U)(if)", None),
            ("(?-U)[Ii]f", None),
        ] {
            assert_eq!(fixed_text_len(pattern), longest, "{pattern}");
        }
    }

    #[test]
    fn test_matcher_used_by_several_modes_is_emitted_once() {
        let candidate = |symbol_index, text: &str| LexCandidate {
            symbol_index,
            text_len: Some(text.len()),
            is_word: false,
            pattern: CandidatePattern::Literal(text.as_bytes().to_vec()),
            metadata: LexicalMetadata::default(),
        };
        let mode = |eligible| ModeCandidates {
            eligible,
            word_boundary: None,
        };
        let modes = BTreeMap::from([
            (0, mode(vec![candidate(1, "let"), candidate(2, ";")])),
            (1, mode(vec![candidate(2, ";")])),
        ]);
        let shared = shared_tokens(&modes);
        assert_eq!(shared.keys().copied().collect::<Vec<_>>(), [2]);
        let items = generate_shared_tokens(&shared).to_string();
        assert_eq!(items.matches("fn match_token_2").count(), 1, "{items}");
        assert!(
            items.contains("[(2u16 , 0i16 , true , [576460752303423488u64 , 0u64 , 0u64 , 0u64] , match_token_2)]"),
            "{items}"
        );
        for (state, mode) in &modes {
            let arm = generate_mode_arm(*state, mode, &shared, false).to_string();
            assert!(
                arm.contains("match_shared_tokens (lexer , & [0u16] , None)"),
                "{arm}"
            );
            assert!(!arm.contains("match_token_"), "{arm}");
        }
    }
}
