//! Generated internal-lexer adapter for stack-aware GLR streaming (#857 / #889).
//!
//! Invokes a generated `TSLanguage::lex_fn` at a single byte position with the
//! caller-supplied [`LexMode`]. Unlike the fixed-mode pretokenization bridge, this
//! adapter does not pre-scan the whole input or hard-code ASCII whitespace skips.

#![cfg(all(feature = "glr", feature = "pure-rust"))]

use adze_glr_core::LexMode;
use adze_glr_core::ts_lexer::NextToken;
use core::ffi::c_void;

use crate::lex::TsLexer;
use crate::pure_parser::{TSLanguage, TSLexState};

/// Structured failure from a single generated-lexer invocation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamingInternalLexError {
    /// The language does not expose a generated lexer function.
    #[error("generated language is missing lex_fn")]
    MissingLexerFn,
    /// The lexer made no progress at the requested position.
    #[error("generated lexer made no progress at byte {pos}")]
    NoProgress {
        /// Byte offset where lexing stalled.
        pos: usize,
    },
    /// The lexer produced a zero-width token.
    #[error("generated lexer produced a zero-width token at byte {pos}")]
    ZeroWidth {
        /// Byte offset where lexing started.
        pos: usize,
    },
    /// Legacy fixed-budget error retained for callers matching this enum.
    /// The generated adapter now bounds extra scanning by the remaining input.
    #[error("generated lexer exceeded extra-skip budget at byte {pos}")]
    ExtraSkipBudgetExceeded {
        /// Byte offset where the budget was exhausted.
        pos: usize,
    },
}

fn lex_mode_to_ts_lex_state(mode: LexMode) -> TSLexState {
    TSLexState {
        lex_state: mode.lex_state,
        external_lex_state: mode.external_lex_state,
    }
}

fn is_extra_symbol(language: &TSLanguage, symbol: u16) -> bool {
    if u32::from(symbol) >= language.symbol_count || language.symbol_metadata.is_null() {
        return false;
    }
    // SAFETY: `symbol < symbol_count` and generated languages expose a
    // `symbol_metadata` array with `symbol_count` entries.
    unsafe { (*language.symbol_metadata.add(symbol as usize) & 0x04) != 0 }
}

/// The public single-step adapter predates invalid ABI output as a
/// separate class. Keep that API, but let generated parsing retain the
/// specific contract fault instead of inventing an offending token.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CandidateError {
    #[error(transparent)]
    Lex(#[from] StreamingInternalLexError),
    #[error("generated lexer returned an invalid {reason} at byte {pos}")]
    Invalid { pos: usize, reason: &'static str },
}

impl CandidateError {
    /// A valid token from another mode can advance the driver after
    /// this fault. Keep the location observed by the failing callback.
    pub(crate) fn checkpoint(&self, requested: usize) -> usize {
        match self {
            Self::Invalid { pos, .. }
            | Self::Lex(StreamingInternalLexError::NoProgress { pos })
            | Self::Lex(StreamingInternalLexError::ZeroWidth { pos }) => *pos,
            Self::Lex(StreamingInternalLexError::MissingLexerFn)
            | Self::Lex(StreamingInternalLexError::ExtraSkipBudgetExceeded { .. }) => requested,
        }
    }

    fn public_error(self) -> StreamingInternalLexError {
        match self {
            Self::Lex(error) => error,
            Self::Invalid { pos, .. } => StreamingInternalLexError::NoProgress { pos },
        }
    }
}

/// Lex the next non-extra token at `pos` using the generated internal lexer.
pub fn lex_generated_internal_at(
    language: &TSLanguage,
    input: &str,
    pos: usize,
    mode: LexMode,
) -> Result<Option<NextToken>, StreamingInternalLexError> {
    checked_internal_at(language, input, pos, mode, LexContext::SingleStep)
        .map_err(CandidateError::public_error)
}

#[derive(Clone, Copy)]
enum LexContext {
    SingleStep,
    GeneratedDriver,
}

fn checked_internal_at(
    language: &TSLanguage,
    input: &str,
    pos: usize,
    mode: LexMode,
    context: LexContext,
) -> Result<Option<NextToken>, CandidateError> {
    let lex_fn = language
        .lex_fn
        .ok_or(StreamingInternalLexError::MissingLexerFn)?;
    let source = input.as_bytes();
    let mut cursor = pos;
    // A generated token must precede the first GOTO column, including
    // when metadata would otherwise identify it as a named extra.
    let symbol_limit = match context {
        LexContext::SingleStep => language.symbol_count,
        LexContext::GeneratedDriver => language
            .token_count
            .saturating_add(language.external_token_count)
            .min(language.symbol_count),
    };

    // Positions use the driver's u32 vocabulary. Do not wrap an offset
    // or feed the lexer the middle of a source character.
    if !input.is_char_boundary(pos) || u32::try_from(input.len()).is_err() {
        return Err(CandidateError::Invalid {
            pos,
            reason: "input range",
        });
    }
    // Every skipped extra must advance by at least one byte. The remaining
    // input bounds the number of calls even for single-character extras.
    while cursor < source.len() {
        let start = cursor;
        let Some((symbol, end)) = lex_once(lex_fn, source, start, lex_mode_to_ts_lex_state(mode))
        else {
            return Err(StreamingInternalLexError::NoProgress { pos: start }.into());
        };
        // Only exhaustion below proves physical EOF. Validate every
        // mode before skipping extras or comparing candidate lengths.
        if matches!(context, LexContext::GeneratedDriver) && symbol == language.eof_symbol {
            return Err(CandidateError::Invalid {
                pos: start,
                reason: "premature EOF token",
            });
        }
        if symbol == u16::MAX || u32::from(symbol) >= symbol_limit {
            return Err(CandidateError::Invalid {
                pos: start,
                reason: "symbol",
            });
        }
        if end <= start {
            return Err(StreamingInternalLexError::ZeroWidth { pos: start }.into());
        }
        if !input.is_char_boundary(end) {
            return Err(CandidateError::Invalid {
                pos: start,
                reason: "token range",
            });
        }
        if is_extra_symbol(language, symbol) {
            cursor = end;
            continue;
        }
        return Ok(Some(NextToken {
            kind: u32::from(symbol),
            start: start as u32,
            end: end as u32,
        }));
    }
    Ok(None)
}

fn lex_once(
    lex_fn: unsafe extern "C" fn(*mut c_void, TSLexState) -> bool,
    source: &[u8],
    pos: usize,
    lex_mode: TSLexState,
) -> Option<(u16, usize)> {
    #[repr(C)]
    struct Backing<'a> {
        input: &'a [u8],
        pos: usize,
        mark: Option<usize>,
    }

    unsafe extern "C" fn lookahead(lex: *mut TsLexer) -> u32 {
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return 0;
            }
            let backing = &*((*lex).data as *const Backing);
            if backing.pos < backing.input.len() {
                backing.input[backing.pos] as u32
            } else {
                0
            }
        }
    }

    unsafe extern "C" fn advance(lex: *mut TsLexer, _skip: bool) {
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
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return;
            }
            let backing = &mut *((*lex).data as *mut Backing);
            backing.mark = Some(backing.pos);
        }
    }

    let mut backing = Backing {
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

/// Successful exhaustion after recognized extras proves physical EOF.
/// A no-match, including at a NUL byte, cannot produce this candidate.
pub(crate) fn driver_candidate(
    language: &TSLanguage,
    input: &str,
    pos: usize,
    mode: LexMode,
) -> Result<NextToken, CandidateError> {
    let token = checked_internal_at(language, input, pos, mode, LexContext::GeneratedDriver)?;
    let end = input.len() as u32; // checked_internal_at checked the full range
    Ok(token.unwrap_or(NextToken {
        kind: u32::from(language.eof_symbol),
        start: end,
        end,
    }))
}

type LexFailurePosition = std::rc::Rc<std::cell::Cell<Option<usize>>>;

/// Build a `Driver::parse_streaming` internal-lexer closure for a generated language.
pub fn make_generated_internal_streaming_lexer(
    language: &'static TSLanguage,
) -> (
    impl FnMut(&str, usize, LexMode) -> Option<NextToken> + 'static,
    LexFailurePosition,
) {
    // The driver-facing closure can only return `Option`, so a lex failure
    // after extras were skipped would lose the exact stall position. Record
    // it here so the caller can build a diagnostic at the offending byte
    // instead of the pre-extras position the driver reports.
    let failure_pos = std::rc::Rc::new(std::cell::Cell::new(None));
    let recorded = std::rc::Rc::clone(&failure_pos);
    let lexer = move |input: &str, pos: usize, mode: LexMode| match driver_candidate(
        language, input, pos, mode,
    ) {
        Ok(token) => {
            recorded.set(None);
            Some(token)
        }
        Err(error) => {
            match error.public_error() {
                StreamingInternalLexError::NoProgress { pos }
                | StreamingInternalLexError::ZeroWidth { pos } => recorded.set(Some(pos)),
                StreamingInternalLexError::ExtraSkipBudgetExceeded { .. }
                | StreamingInternalLexError::MissingLexerFn => recorded.set(None),
            }
            None
        }
    };
    (lexer, failure_pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pure_parser::{ExternalScanner, SyncPtr, TSParseAction, TSRule};
    use core::ptr;

    unsafe extern "C" fn stub_lex_fn(state_ptr: *mut c_void, _lex_mode: TSLexState) -> bool {
        if state_ptr.is_null() {
            return false;
        }
        let lexer = state_ptr as *mut TsLexer;
        let first = unsafe { ((*lexer).lookahead)(lexer) };
        if first == b'a' as u32 {
            unsafe {
                ((*lexer).advance)(lexer, false);
                (*lexer).result_symbol = 7;
                ((*lexer).mark_end)(lexer);
            }
            return true;
        }
        false
    }

    fn stub_language(
        lex_fn: Option<unsafe extern "C" fn(*mut c_void, TSLexState) -> bool>,
    ) -> TSLanguage {
        static SYMBOL_METADATA: [u8; 8] = [0, 0, 0, 0, 0x04, 0, 0, 0];
        TSLanguage {
            version: 15,
            symbol_count: 8,
            alias_count: 0,
            token_count: 4,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 0,
            production_id_count: 0,
            field_count: 0,
            max_alias_sequence_length: 0,
            production_id_map: ptr::null(),
            parse_table: ptr::null(),
            small_parse_table: ptr::null(),
            small_parse_table_map: ptr::null(),
            parse_actions: ptr::null::<TSParseAction>(),
            symbol_names: ptr::null(),
            field_names: ptr::null(),
            field_map_slices: ptr::null(),
            field_map_entries: ptr::null(),
            symbol_metadata: SYMBOL_METADATA.as_ptr(),
            public_symbol_map: ptr::null(),
            alias_map: ptr::null(),
            alias_sequences: ptr::null(),
            lex_modes: ptr::null(),
            lex_fn,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: ptr::null(),
            production_lhs_index: ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: ptr::null::<TSRule>(),
            rule_count: 0,
        }
    }

    #[test]
    fn fixed_mode_bridge_respects_an_empty_mode_table() {
        use crate::glr_streaming_lex_contract::fixed_mode_bridge_lex_mode;

        // Keep the pointer non-null so the length check alone must prevent
        // the sentinel from being read as the first mode.
        let modes = [TSLexState {
            lex_state: 7,
            external_lex_state: 3,
        }];
        let mut language = TSLanguage {
            state_count: 0,
            lex_modes: modes.as_ptr(),
            ..stub_language(None)
        };
        let empty = fixed_mode_bridge_lex_mode(&language);
        assert_eq!((empty.lex_state, empty.external_lex_state), (0, 0));

        language.state_count = 1;
        let first = fixed_mode_bridge_lex_mode(&language);
        assert_eq!((first.lex_state, first.external_lex_state), (7, 3));
    }

    #[test]
    fn internal_adapter_lexes_at_position_with_supplied_mode() {
        let language = stub_language(Some(stub_lex_fn));
        let token = lex_generated_internal_at(
            &language,
            "za",
            1,
            LexMode {
                lex_state: 3,
                external_lex_state: 0,
            },
        )
        .expect("lexing should succeed")
        .expect("token expected");

        assert_eq!(token.kind, 7);
        assert_eq!(token.start, 1);
        assert_eq!(token.end, 2);
    }

    #[test]
    fn internal_adapter_is_deterministic_for_same_position_and_mode() {
        let language = stub_language(Some(stub_lex_fn));
        let mode = LexMode {
            lex_state: 1,
            external_lex_state: 0,
        };
        let first =
            lex_generated_internal_at(&language, "a", 0, mode).expect("first call should succeed");
        let second =
            lex_generated_internal_at(&language, "a", 0, mode).expect("second call should succeed");
        assert_eq!(first, second);
    }

    #[test]
    fn internal_adapter_reports_no_progress_structured_error() {
        let language = stub_language(Some(stub_lex_fn));
        let err = lex_generated_internal_at(
            &language,
            "z",
            0,
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            },
        )
        .expect_err("no-progress input should fail");

        assert_eq!(err, StreamingInternalLexError::NoProgress { pos: 0 });
    }

    #[test]
    fn test_zero_width_extra_is_rejected_before_retry() {
        unsafe extern "C" fn zero_width_extra(state: *mut c_void, _: TSLexState) -> bool {
            // SAFETY: lex_once supplies a live TsLexer. Symbol 4 is marked
            // extra by stub_language. Intentionally omit advance.
            unsafe { (*state.cast::<TsLexer>()).result_symbol = 4 };
            true
        }

        let language = stub_language(Some(zero_width_extra));
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 0,
        };
        assert_eq!(
            lex_generated_internal_at(&language, "a ", 1, mode),
            Err(StreamingInternalLexError::ZeroWidth { pos: 1 })
        );
    }
}
