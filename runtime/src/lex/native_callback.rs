//! One bounded callback adapter for generated internal lexers.
//! The selected engines share mark and symbol validation.

use super::TsLexer;
use crate::pure_parser::{TSLanguage, TSLexState};
use core::ffi::c_void;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LexContext {
    /// Compatibility entry point with a full-symbol rather than terminal domain.
    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    SingleStep,
    GeneratedDriver,
    RawBytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InvalidToken {
    PrematureEof,
    Symbol,
    ZeroWidth,
    Range,
    /// The external scanner needs more state than a parser can keep.
    ScannerState,
}

#[cfg(feature = "pure-rust")]
impl InvalidToken {
    pub(crate) fn detail(self) -> &'static str {
        match self {
            Self::PrematureEof => "premature EOF token",
            Self::Symbol => "symbol",
            Self::ZeroWidth => "zero-width token",
            Self::Range => "token range",
            Self::ScannerState => "external scanner state above 1024 bytes",
        }
    }
}

impl LexContext {
    /// Called before skipping extras, comparing lengths or reading ACTION.
    /// No callback can claim EOF while there are still input bytes.
    pub(crate) fn check(
        self,
        language: &TSLanguage,
        source: &[u8],
        start: usize,
        symbol: u16,
        end: usize,
    ) -> Result<(), InvalidToken> {
        let limit = match self {
            #[cfg(all(feature = "pure-rust", feature = "glr"))]
            Self::SingleStep => language.symbol_count,
            Self::GeneratedDriver | Self::RawBytes => {
                if symbol == language.eof_symbol {
                    return Err(InvalidToken::PrematureEof);
                }
                language
                    .token_count
                    .saturating_add(language.external_token_count)
                    .min(language.symbol_count)
            }
        };
        if symbol == u16::MAX || u32::from(symbol) >= limit {
            return Err(InvalidToken::Symbol);
        }
        if end <= start {
            return Err(InvalidToken::ZeroWidth);
        }
        // Text callers supply a valid str, so only a continuation byte
        // would split a scalar. Raw byte parsers can accept any byte.
        if end > source.len()
            || (!matches!(self, Self::RawBytes) && matches!(source.get(end), Some(0x80..=0xbf)))
        {
            return Err(InvalidToken::Range);
        }
        Ok(())
    }
}

/// Whether `symbol` is an extra after which an external scanner is not asked
/// again. Tree-sitter skips whitespace inside the lexer, so a scanner that
/// declined the position in front of it never sees the one behind it.
pub(crate) fn is_separator(language: &TSLanguage, symbol: u16) -> bool {
    const SEPARATOR: u8 = 0x20;
    let metadata = language.symbol_metadata;
    // SAFETY: a generated language has one byte for each symbol.
    !metadata.is_null()
        && u32::from(symbol) < language.symbol_count
        && unsafe { *metadata.add(usize::from(symbol)) & SEPARATOR != 0 }
}

/// Whether whitespace came right before the token being lexed.
///
/// `token.immediate(...)` in a grammar allows no whitespace in front of the
/// token. The engines skip extras, so only they know, and they tell a lexer
/// that has such tokens through its mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Adjacency {
    immediate_tokens: bool,
    /// The grammar was written for Tree-sitter.
    imported: bool,
    separator_end: Option<usize>,
}

impl Adjacency {
    pub(crate) fn new(language: &TSLanguage) -> Self {
        const IMMEDIATE: u8 = 0x08;
        let metadata = language.symbol_metadata;
        let immediate_tokens = !metadata.is_null()
            && (0..language.symbol_count as usize).any(|symbol| {
                // SAFETY: a generated language has one byte for each symbol.
                unsafe { *metadata.add(symbol) & IMMEDIATE != 0 }
            });
        Self {
            immediate_tokens,
            imported: language.is_imported(),
            separator_end: None,
        }
    }

    /// Forget earlier extras and begin at `position`, where whitespace came
    /// before if `separated`.
    pub(crate) fn restart(&mut self, position: usize, separated: bool) {
        self.separator_end = (self.immediate_tokens && separated).then_some(position);
    }

    /// Whether whitespace came right before `position`. This is always false
    /// for a language in which it makes no difference.
    pub(crate) fn separated(self, position: usize) -> bool {
        self.separator_end == Some(position)
    }

    /// Record a skipped extra. Whitespace and line continuations separate two
    /// tokens. A comment does not, unless whitespace follows it.
    ///
    /// In Tree-sitter, an extra with a name is a token whatever its text is,
    /// so in an imported grammar only a `separator` counts.
    pub(crate) fn skip(&mut self, source: &[u8], extra: std::ops::Range<usize>, separator: bool) {
        if self.immediate_tokens {
            let end = extra.end;
            if self.imported && !separator {
                self.separator_end = None;
                return;
            }
            let text = source.get(extra).unwrap_or_default();
            let last = std::str::from_utf8(text)
                .ok()
                .and_then(|text| text.chars().next_back());
            self.separator_end = last.filter(|last| last.is_whitespace()).map(|_| end);
        }
    }

    /// The mode for calling the generated lexer at `position`.
    pub(crate) fn mode(self, mut mode: TSLexState, position: usize) -> TSLexState {
        if self.separated(position) {
            mode.lex_state |= adze_ir::AFTER_SEPARATOR;
        }
        mode
    }
}

/// One valid scalar, or one unmatched binary byte. A malformed byte later
/// in a raw buffer must not shorten an earlier valid character. Inspect at
/// most four bytes even when every character produces a diagnostic.
pub(crate) fn recovery_width(source: &[u8]) -> usize {
    let width = match source.first() {
        Some(0xC2..=0xDF) => 2,
        Some(0xE0..=0xEF) => 3,
        Some(0xF0..=0xF4) => 4,
        Some(_) => return 1,
        None => return 0,
    };
    if source
        .get(..width)
        .is_some_and(|head| std::str::from_utf8(head).is_ok())
    {
        width
    } else {
        1
    }
}

pub(crate) fn lex_once(
    lex_fn: unsafe extern "C" fn(*mut c_void, TSLexState) -> bool,
    source: &[u8],
    pos: usize,
    lex_mode: TSLexState,
) -> Option<(u16, usize)> {
    #[repr(C)]
    struct Backing<'a> {
        // Exact prefix used by tablegen's LexerBackingView. A Rust slice
        // reference has no guaranteed C field layout.
        input_ptr: *const u8,
        input_len: usize,
        pos: usize,
        mark: Option<usize>,
        input: &'a [u8],
    }

    unsafe extern "C" fn lookahead(lex: *mut TsLexer) -> u32 {
        // SAFETY: the lexer and its backing are live for this invocation.
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return 0;
            }
            let backing = &*((*lex).data as *const Backing);
            backing.input.get(backing.pos).copied().map_or(0, u32::from)
        }
    }

    unsafe extern "C" fn advance(lex: *mut TsLexer, _skip: bool) {
        // SAFETY: callbacks have exclusive use of this invocation's cursor.
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return;
            }
            let backing = &mut *((*lex).data as *mut Backing);
            if backing.pos < backing.input.len() {
                backing.pos += 1;
            }
        }
    }

    unsafe extern "C" fn mark_end(lex: *mut TsLexer) {
        // SAFETY: callbacks have exclusive use of this invocation's mark.
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return;
            }
            let backing = &mut *((*lex).data as *mut Backing);
            backing.mark = Some(backing.pos);
        }
    }

    let mut backing = Backing {
        input_ptr: source.as_ptr(),
        input_len: source.len(),
        input: source,
        pos,
        mark: None,
    };
    let mut ts_lexer = TsLexer {
        lookahead,
        advance,
        mark_end,
        result_symbol: u16::MAX,
        data: &mut backing as *mut _ as *mut c_void,
    };

    super::lookahead::reset();
    // SAFETY: `lex_fn` is the generated language lexer. `ts_lexer` uses the
    // same `TsLexer` ABI layout that generated lexers expect.
    let ok = unsafe { lex_fn(&mut ts_lexer as *mut _ as *mut c_void, lex_mode) };
    if !ok {
        return None;
    }

    // A lexer can look ahead beyond a marked end. Even a mark exactly
    // at the start is authoritative and must trigger zero-width refusal.
    let end = backing.mark.unwrap_or(backing.pos);

    Some((ts_lexer.result_symbol, end))
}
