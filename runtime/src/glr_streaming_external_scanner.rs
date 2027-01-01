//! Generated external-scanner adapter for stack-aware GLR streaming (#857 / #890).
//!
//! Invokes a generated `TSLanguage::external_scanner` at a byte position with the
//! union of valid external symbols supplied by the streaming driver.
//!
//! # Experimental boundary (#931, Option A for 0.10)
//!
//! External scanners are **Experimental** and outside the mandatory Gate A
//! internal-lexer/GLR contract. When serialize/deserialize hooks are paired,
//! the driver threads branch-local snapshots (below); scanners without
//! serializable state keep shared-instance behavior and make no isolation claim.
//!
//! [`GeneratedExternalStreamingScanner`] implements
//! [`adze_glr_core::driver::BranchExternalScanner`], so the streaming driver
//! threads one snapshot per GLR branch: fork clones it, only shifting
//! branches commit post-scan state, and rejected branches drop theirs (#931).

#![cfg(all(feature = "glr", feature = "pure-rust"))]

use adze_glr_core::LexMode;
use adze_glr_core::driver::{BranchExternalScanner, ExternalScannerSnapshot};
use adze_glr_core::ts_lexer::NextToken;
use std::cell::Cell;
use std::rc::Rc;

use crate::external_scanner::generated::{
    LanguageScanner, MAX_STATE_BYTES, ScannedToken, StateError,
};
use crate::external_scanner::long_scans::{LONG_SCAN, LongScans};
use crate::glr_streaming_runtime::ExtraReader;
use crate::pure_parser::TSLanguage;

/// Maximum bytes captured by a single generated-scanner snapshot.
///
/// Bounds snapshot values carried by this wrapper. A serialize callback must
/// respect this buffer capacity; an excessive reported length is an error.
/// This limit does not bound memory owned internally by a scanner callback.
pub const MAX_GENERATED_SCANNER_SNAPSHOT_BYTES: usize = MAX_STATE_BYTES;

/// Structured failure from a single generated external-scanner invocation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamingExternalScanError {
    /// The language does not expose an external scanner.
    #[error("generated language is missing external_scanner.scan")]
    MissingScannerFn,
    /// No valid external symbols were supplied for this position.
    #[error("no valid external symbols at byte {pos}")]
    NoValidSymbols {
        /// Byte offset where scanning was attempted.
        pos: usize,
    },
    /// The scanner made no progress at the requested position.
    #[error("external scanner made no progress at byte {pos}")]
    NoProgress {
        /// Byte offset where scanning stalled.
        pos: usize,
    },
    /// The scanner emitted a symbol that is not currently valid.
    #[error("external scanner emitted invalid symbol {symbol} at byte {pos}")]
    InvalidSymbol {
        /// Emitted external symbol index.
        symbol: u16,
        /// Byte offset where scanning started.
        pos: usize,
    },
    /// Reserved. Zero-width tokens are accepted because a scanner uses them
    /// for indentation and omitted terminators.
    #[error("external scanner produced a zero-width token at byte {pos}")]
    ZeroWidth {
        /// Byte offset where scanning started.
        pos: usize,
    },
    /// A snapshot exceeds the bounded per-branch scanner state budget.
    #[error("external scanner snapshot is {len} bytes, above the {max}-byte bound")]
    SnapshotTooLarge {
        /// Offered snapshot length in bytes.
        len: usize,
        /// Enforced bound in bytes.
        max: usize,
    },
    /// Scanner state cannot be captured with paired serialize/deserialize hooks.
    #[error("external scanner snapshot requires paired serialize/deserialize hooks")]
    SnapshotUnsupported,
    /// No deserialize hook is available to restore the scanner's state.
    #[error("external scanner has no deserialize hook for snapshot restore")]
    RestoreUnsupported,
}

impl From<StateError> for StreamingExternalScanError {
    fn from(error: StateError) -> Self {
        match error {
            StateError::TooLarge(len) => Self::SnapshotTooLarge {
                len,
                max: MAX_STATE_BYTES,
            },
            StateError::Unsupported => Self::SnapshotUnsupported,
        }
    }
}

/// Persistent generated external scanner state for streaming lexing.
pub struct GeneratedExternalStreamingScanner<'a> {
    scanner: LanguageScanner<'a>,
    /// First state too large to keep. The driver cannot report it.
    oversized: Cell<Option<usize>>,
    /// Whether the internal lexer reads right after a token next.
    follows: Rc<Cell<bool>>,
    /// Notes comments and other extras that the scanner reads, and reads the
    /// rest of one that begins with a scanned token.
    extras: Option<&'a ExtraReader>,
    /// The state that was restored last, until the next scan changes it.
    restored: Option<Vec<u8>>,
    /// Long scans, where the text stays the same for good. That holds for the
    /// scanners of a parse, but another caller can change the text.
    long_scans: Option<LongScans>,
}

impl<'a> GeneratedExternalStreamingScanner<'a> {
    /// Create a scanner wrapper for the given generated language.
    pub fn new(language: &'a TSLanguage) -> Self {
        Self {
            scanner: LanguageScanner::new(language),
            oversized: Cell::new(None),
            follows: Rc::default(),
            extras: None,
            restored: None,
            long_scans: None,
        }
    }

    /// Pass each extra that the scanner reads to `extras`. The driver steps
    /// over them, so the tree gets them back from there. The scanner belongs to
    /// the parse of one text from now on.
    pub(crate) fn with_extras(mut self, extras: &'a ExtraReader) -> Self {
        // An extra with parts can come before the first scan.
        if let Ok(state) = self.scanner.save() {
            extras.restored(&state);
        }
        self.extras = Some(extras);
        self.long_scans = Some(LongScans::default());
        self
    }

    /// Whether the stacks that the internal lexer reads for have their last
    /// token right before its position. The driver keeps this up to date.
    pub(crate) fn follows_token(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.follows)
    }

    /// Scan at `pos` when `valid_symbols` is the union mask from active GLR stacks.
    ///
    /// A scanner can also recognize a token at the end of the input, and a
    /// token can be zero bytes wide.
    pub fn scan_at(
        &mut self,
        input: &str,
        pos: usize,
        valid_symbols: &[bool],
        mode: LexMode,
    ) -> Result<Option<NextToken>, StreamingExternalScanError> {
        self.scanner.forget_line();
        self.scan_for(input, pos, valid_symbols, mode, false)
    }

    /// [`Self::scan_at`] for callers whose `input` stays the same.
    ///
    /// Tree-sitter also gives a stack a token that the stack did not ask for,
    /// and the stack ends there. Some scanners of published grammars rely on
    /// it, so an imported language does the same.
    pub(crate) fn scan_next(
        &mut self,
        input: &str,
        pos: usize,
        valid_symbols: &[bool],
        mode: LexMode,
    ) -> Result<Option<NextToken>, StreamingExternalScanError> {
        let unasked = self.scanner.language().is_imported();
        self.scan_for(input, pos, valid_symbols, mode, unasked)
    }

    /// The symbols that this scanner can give, one for each slot.
    pub(crate) fn symbols(&self) -> Vec<u16> {
        let slots = 0..self.scanner.language().external_token_count as usize;
        slots.map(|slot| self.scanner.column(slot)).collect()
    }

    fn scan_for(
        &mut self,
        input: &str,
        pos: usize,
        valid_symbols: &[bool],
        _mode: LexMode,
        unasked: bool,
    ) -> Result<Option<NextToken>, StreamingExternalScanError> {
        if self.scanner.language().external_scanner.scan.is_none() {
            return Err(StreamingExternalScanError::MissingScannerFn);
        }
        if pos > input.len() {
            return Ok(None);
        }
        if !valid_symbols.contains(&true) {
            return Err(StreamingExternalScanError::NoValidSymbols { pos });
        }
        let token = self
            .scan_once(input.as_bytes(), pos, valid_symbols)
            .ok_or(StreamingExternalScanError::NoProgress { pos })?;
        let valid = valid_symbols.get(token.slot).copied();
        if !(valid == Some(true) || unasked && valid.is_some()) {
            return Err(StreamingExternalScanError::InvalidSymbol {
                symbol: u16::try_from(token.slot + 1).unwrap_or(u16::MAX),
                pos,
            });
        }
        let symbol = self.scanner.column(token.slot);
        let end = match self.extras {
            Some(extras) => extras
                .scanned(input, symbol, token.start..token.end, &mut self.scanner)
                .ok_or(StreamingExternalScanError::NoProgress { pos })?,
            None => token.end,
        };
        Ok(Some(NextToken {
            kind: u32::from(symbol),
            start: token.start as u32,
            // The driver checks the range, but only after this narrowing.
            end: u32::try_from(end).unwrap_or(u32::MAX),
        }))
    }

    /// Scan, unless a long scan from the same state has given the answer. The
    /// scanner is in the state behind the token then, too.
    fn scan_once(&mut self, input: &[u8], pos: usize, valid: &[bool]) -> Option<ScannedToken> {
        let (Some(before), Some(long_scans)) = (self.restored.take(), &mut self.long_scans) else {
            return self.scanner.scan(input, pos, valid);
        };
        if let Some(found) = long_scans.get(pos, &before, valid) {
            let (token, after) = found.as_ref()?;
            self.scanner.restore(after).ok()?;
            return Some(*token);
        }
        let token = self.scanner.scan(input, pos, valid);
        if self.scanner.bytes_read() < LONG_SCAN {
            return token;
        }
        let found = match token {
            Some(token) => {
                // The caller reports a state that cannot be saved.
                let Ok(after) = self.scanner.save() else {
                    return Some(token);
                };
                // The XML scanner frees its state when it saves it.
                self.scanner.restore(&after).ok()?;
                Some((token, after))
            }
            None => None,
        };
        long_scans.insert(pos, &before, valid, found);
        token
    }

    /// Capture the current scanner state for one GLR branch.
    ///
    /// Requires paired state hooks and rejects an excessive reported length.
    /// Only a language with no create or state hooks uses the empty-state
    /// convention; a missing hook is not proof that allocated state is empty.
    /// Present hooks receive the original instance pointer, including null
    /// when the language does not allocate an instance.
    pub fn snapshot(&self) -> Result<Vec<u8>, StreamingExternalScanError> {
        self.scanner.save().map_err(Into::into)
    }

    /// Roll the scanner back to a previously captured branch snapshot.
    ///
    /// Always invokes a present deserialize hook, including for empty snapshots
    /// that reset state. Empty snapshots use the `(null, 0)` initial-state
    /// convention; nonempty snapshots borrow their original buffer. Rejects
    /// excessive lengths and unavailable restoration; only the hookless,
    /// unallocated empty-state convention is a no-op.
    pub fn restore(&mut self, snapshot: &[u8]) -> Result<(), StreamingExternalScanError> {
        self.restored = None;
        self.scanner
            .restore(snapshot)
            .map_err(|error| match error {
                StateError::Unsupported => StreamingExternalScanError::RestoreUnsupported,
                too_large => too_large.into(),
            })?;
        self.restored = Some(snapshot.to_vec());
        Ok(())
    }

    /// Why a recognized token was refused, if its state could not be kept.
    pub(crate) fn state_failure(&self) -> Option<StreamingExternalScanError> {
        self.oversized
            .get()
            .map(|len| StateError::TooLarge(len).into())
    }
}

impl BranchExternalScanner for GeneratedExternalStreamingScanner<'_> {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        match self.scanner.save() {
            Ok(state) => Some(ExternalScannerSnapshot::new(state)),
            Err(error) => {
                if let StateError::TooLarge(len) = error
                    && self.oversized.get().is_none()
                {
                    self.oversized.set(Some(len));
                }
                None
            }
        }
    }
    fn restore(&mut self, snapshot: &ExternalScannerSnapshot) -> bool {
        if let Some(extras) = self.extras {
            extras.restored(snapshot.as_bytes());
        }
        GeneratedExternalStreamingScanner::restore(self, snapshot.as_bytes()).is_ok()
    }
    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        mode: LexMode,
    ) -> Option<NextToken> {
        let before = self.extras.and_then(ExtraReader::state);
        let token = self.scan_next(input, pos, valid, mode).ok().flatten();
        if let (Some(extras), Some(before)) = (self.extras, before) {
            let after = token.and_then(|token| Some((token, self.scanner.save().ok()?)));
            // The XML scanner frees its state when it saves it, and the driver
            // saves it once more.
            if let Some((_, state)) = &after {
                self.scanner.restore(state).ok()?;
            }
            let found = after
                .as_ref()
                .map(|(token, state)| (*token, state.as_slice()));
            extras.noted(pos, &before, valid, found);
        }
        token
    }
    fn is_unread(&self, input: &str, span: std::ops::Range<usize>) -> bool {
        self.scanner.is_unread(input.as_bytes(), span)
    }
    fn before_internal_lexer(&mut self, follows: bool) {
        self.follows.set(follows);
    }
    fn after_extra(
        &mut self,
        input: &str,
        extra: NextToken,
        before: &ExternalScannerSnapshot,
    ) -> Option<ExternalScannerSnapshot> {
        let span = extra.start as usize..extra.end as usize;
        self.extras?
            .state_after(input, span, before.as_bytes())
            .map(ExternalScannerSnapshot::new)
    }
}

/// Build a `Driver::parse_streaming` external-scanner closure for a generated language.
pub fn make_generated_external_streaming_scanner<'a>(
    language: &'a TSLanguage,
) -> GeneratedExternalStreamingScanner<'a> {
    GeneratedExternalStreamingScanner::new(language)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::TsLexer;
    use crate::pure_parser::{ExternalScanner, TSParseAction, TSRule};
    use core::ffi::c_void;
    use core::ptr;

    unsafe extern "C" fn stub_scan_fn(
        _scanner: *mut c_void,
        lexer: *mut c_void,
        valid_symbols: *const bool,
    ) -> bool {
        if lexer.is_null() || valid_symbols.is_null() {
            return false;
        }
        let lexer = lexer as *mut TsLexer;
        let valid = unsafe { *valid_symbols.add(1) };
        if !valid {
            return false;
        }
        let first = unsafe { ((*lexer).lookahead)(lexer) };
        if first == b'x' as u32 {
            unsafe {
                ((*lexer).advance)(lexer, false);
                (*lexer).result_symbol = 1;
                ((*lexer).mark_end)(lexer);
            }
            return true;
        }
        false
    }

    fn stub_language(
        scan: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *const bool) -> bool>,
    ) -> TSLanguage {
        static SYMBOL_MAP: [u16; 2] = [0, 42];
        TSLanguage {
            version: 15,
            symbol_count: 8,
            alias_count: 0,
            token_count: 4,
            external_token_count: 1,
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
            symbol_metadata: ptr::null(),
            public_symbol_map: ptr::null(),
            alias_map: ptr::null(),
            alias_sequences: ptr::null(),
            lex_modes: ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner {
                states: ptr::null(),
                symbol_map: SYMBOL_MAP.as_ptr(),
                create: None,
                destroy: None,
                scan,
                serialize: None,
                deserialize: None,
            },
            primary_state_ids: ptr::null(),
            production_lhs_index: ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: ptr::null::<TSRule>(),
            rule_count: 0,
        }
    }

    thread_local! {
        static SCANS: Cell<usize> = const { Cell::new(0) };
        static STATE: Cell<u8> = const { Cell::new(0) };
    }

    /// Reads to the next `]`, counts itself and the token.
    unsafe extern "C" fn read_far(_: *mut c_void, lexer: *mut c_void, _: *const bool) -> bool {
        SCANS.set(SCANS.get() + 1);
        let lexer = lexer.cast::<TsLexer>();
        // SAFETY: `lexer` is the live lexer of this scan.
        unsafe {
            loop {
                match ((*lexer).lookahead)(lexer) {
                    0 => return false,
                    0x5d => break,
                    _ => ((*lexer).advance)(lexer, false),
                }
            }
            STATE.set(STATE.get() + 1);
            (*lexer).result_symbol = 1;
        }
        true
    }

    unsafe extern "C" fn save_count(_: *mut c_void, buffer: *mut u8) -> u32 {
        // SAFETY: the buffer holds 1024 bytes.
        unsafe { *buffer = STATE.get() };
        1
    }

    unsafe extern "C" fn restore_count(_: *mut c_void, state: *const u8, length: u32) {
        // SAFETY: `state` holds `length` bytes.
        STATE.set(if length == 0 { 0 } else { unsafe { *state } });
    }

    #[test]
    fn a_long_scan_runs_once_for_each_state() {
        let mut language = stub_language(Some(read_far));
        language.external_scanner.serialize = Some(save_count);
        language.external_scanner.deserialize = Some(restore_count);
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        scanner.long_scans = Some(LongScans::default());
        let text = "a".repeat(LONG_SCAN) + "]" + &"b".repeat(LONG_SCAN);
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 1,
        };
        let mut ask = |text: &str, pos, state: u8| {
            let before = ExternalScannerSnapshot::new(vec![state]);
            assert!(BranchExternalScanner::restore(&mut scanner, &before));
            let token = BranchExternalScanner::scan(&mut scanner, text, pos, &[true], mode);
            let after = BranchExternalScanner::snapshot(&scanner).expect("state");
            let token = token.map(|token| (token.start, token.end));
            (token, after.as_bytes().to_vec(), SCANS.get())
        };
        SCANS.set(0);
        let end = Some((0, LONG_SCAN as u32));
        assert_eq!(ask(&text, 0, 0), (end, vec![1], 1));
        assert_eq!(ask(&text, 0, 0), (end, vec![1], 1));
        assert_eq!(ask(&text, 0, 7), (end, vec![8], 2));
        // No token behind the bracket, which is an answer too.
        let behind = LONG_SCAN + 1;
        assert_eq!(ask(&text, behind, 0), (None, vec![0], 3));
        assert_eq!(ask(&text, behind, 0), (None, vec![0], 3));
        // A short scan runs each time.
        let near = LONG_SCAN - 1;
        assert_eq!(ask(&text, near, 0).2, 4);
        assert_eq!(ask(&text, near, 0).2, 5);
        // Outside of a parse, the text can change between two scans.
        scanner.long_scans = None;
        let before = ExternalScannerSnapshot::new(vec![0]);
        for end in [LONG_SCAN, LONG_SCAN + 9] {
            let text = "a".repeat(end) + "]";
            assert!(BranchExternalScanner::restore(&mut scanner, &before));
            let token = BranchExternalScanner::scan(&mut scanner, &text, 0, &[true], mode);
            assert_eq!(token.map(|token| token.end as usize), Some(end));
        }
    }

    #[test]
    fn external_scanner_adapter_honors_valid_symbol_mask() {
        let language = stub_language(Some(stub_scan_fn));
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let valid = [true];

        let token = scanner
            .scan_at(
                "x",
                0,
                &valid,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 0b001,
                },
            )
            .expect("scan should succeed")
            .expect("token expected");

        assert_eq!(token.kind, 42);
        assert_eq!(token.start, 0);
        assert_eq!(token.end, 1);
    }

    #[test]
    fn a_column_follows_an_edit_in_the_same_buffer() {
        use crate::external_scanner::generated::hooks;
        use crate::external_scanner::{ExternalScanner, Lexer, ScanResult};

        /// Reports its column as the length of its token.
        #[derive(Default)]
        struct Column;
        impl ExternalScanner for Column {
            fn scan(&mut self, lexer: &mut dyn Lexer, _: &[bool]) -> Option<ScanResult> {
                let length = lexer.column();
                Some(ScanResult { symbol: 0, length })
            }
            fn serialize(&self, _: &mut Vec<u8>) {}
            fn deserialize(&mut self, _: &[u8]) {}
        }
        unsafe extern "C" fn create() -> *mut c_void {
            hooks::create::<Column>(1)
        }

        let mut language = stub_language(Some(hooks::scan_rust));
        language.external_scanner.create = Some(create);
        language.external_scanner.destroy = Some(hooks::destroy_rust);
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 1,
        };
        let mut text = String::from("abc def");
        let before = scanner.scan_at(&text, 3, &[true], mode).unwrap().unwrap();
        text.replace_range(2..3, "\n");
        let after = scanner.scan_at(&text, 3, &[true], mode).unwrap().unwrap();
        assert_eq!((before.end, after.end), (6, 3));
    }

    #[test]
    fn a_token_end_past_four_gigabytes_is_not_cut_short() {
        use crate::external_scanner::generated::hooks;
        use crate::external_scanner::{ExternalScanner, Lexer, ScanResult};

        #[derive(Default)]
        struct Endless;
        impl ExternalScanner for Endless {
            fn scan(&mut self, _: &mut dyn Lexer, _: &[bool]) -> Option<ScanResult> {
                // Its low 32 bits are 1, a length that fits.
                let length = (usize::MAX << 32) | 1;
                Some(ScanResult { symbol: 0, length })
            }
            fn serialize(&self, _: &mut Vec<u8>) {}
            fn deserialize(&mut self, _: &[u8]) {}
        }
        unsafe extern "C" fn create() -> *mut c_void {
            hooks::create::<Endless>(1)
        }

        let mut language = stub_language(Some(hooks::scan_rust));
        language.external_scanner.create = Some(create);
        language.external_scanner.destroy = Some(hooks::destroy_rust);
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 1,
        };
        let token = scanner.scan_at("ab", 0, &[true], mode).unwrap().unwrap();
        assert_eq!(token.end, u32::MAX);
    }

    #[test]
    fn external_scanner_adapter_rejects_invalid_symbol_emission() {
        let language = stub_language(Some(stub_scan_fn));
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let valid = [false];

        let err = scanner
            .scan_at(
                "x",
                0,
                &valid,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 0,
                },
            )
            .expect_err("invalid mask should fail");

        assert_eq!(
            err,
            StreamingExternalScanError::NoValidSymbols { pos: 0 },
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn test_stateful_scan_mutations_persist_across_wrapper_calls() {
        // Characterization of the single-shared-instance seam (#931): one
        // wrapper owns one scanner instance, so a stateful scan is visible to
        // every later evaluation. Competing GLR branches are NOT isolated.
        let language = stateful_language();
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let valid = [true];
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 0b001,
        };

        scanner
            .scan_at("x", 0, &valid, mode)
            .expect("first scan should succeed")
            .expect("token expected");
        scanner
            .scan_at("x", 0, &valid, mode)
            .expect("second scan should succeed")
            .expect("token expected");

        assert_eq!(
            counter_of(&scanner),
            2,
            "shared instance must observe both evaluations (no branch isolation)"
        );
    }

    #[test]
    fn test_snapshot_restore_round_trip_restores_counter() {
        // Manual wrapper round trip; this does not execute driver forks or
        // prove branch-local wiring. The counter has an independent oracle.
        let language = stateful_language();
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let valid = [true];
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 0b001,
        };

        let clean = scanner.snapshot().unwrap();
        assert_eq!(clean, vec![0, 0, 0, 0]);
        scanner
            .scan_at("x", 0, &valid, mode)
            .expect("branch scan should succeed")
            .expect("token expected");
        assert_eq!(counter_of(&scanner), 1);
        scanner.restore(&clean).expect("restore should succeed");
        assert_eq!(
            counter_of(&scanner),
            0,
            "restore must roll back speculative branch state"
        );
    }

    #[test]
    fn test_branch_scanner_fork_clone_reject_leaves_other_unchanged() {
        let language = stateful_language();
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 0b001,
        };
        BranchExternalScanner::scan(&mut scanner, "x", 0, &[true], mode).expect("token");
        let fork = BranchExternalScanner::snapshot(&scanner).expect("snapshot");
        let fork_clone = fork.clone();
        BranchExternalScanner::scan(&mut scanner, "x", 0, &[true], mode).expect("token");
        assert_eq!(counter_of(&scanner), 2);
        // Rejecting the advanced branch by restoring the fork leaves fork intact.
        assert!(BranchExternalScanner::restore(&mut scanner, &fork));
        assert_eq!(counter_of(&scanner), 1);
        assert_eq!(fork, fork_clone);
        BranchExternalScanner::scan(&mut scanner, "x", 0, &[true], mode).expect("token");
        assert_eq!(
            counter_of(&scanner),
            2,
            "surviving branch resumes from its own snapshot"
        );
    }

    #[test]
    fn test_restore_oversized_snapshot_returns_error() {
        // Snapshots are bounded (#931 acceptance): an over-limit snapshot is a
        // structured failure, never a silent truncation.
        let language = stateful_language();
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let oversized = vec![0u8; MAX_GENERATED_SCANNER_SNAPSHOT_BYTES + 1];

        let err = scanner
            .restore(&oversized)
            .expect_err("oversized snapshot must fail");
        assert_eq!(
            err,
            StreamingExternalScanError::SnapshotTooLarge {
                len: oversized.len(),
                max: MAX_GENERATED_SCANNER_SNAPSHOT_BYTES,
            }
        );
    }

    #[test]
    fn test_restore_nonempty_without_deserialize_returns_error() {
        // A language without a deserialize hook cannot restore non-empty
        // state: report it instead of silently ignoring the snapshot.
        let language = stub_language(Some(stub_scan_fn));
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);

        let err = scanner
            .restore(&[1, 2, 3])
            .expect_err("hookless restore must fail");
        assert_eq!(err, StreamingExternalScanError::RestoreUnsupported);
    }

    #[test]
    fn test_hookless_scanner_without_instance_has_empty_state() {
        // This fixture has no create hook and no state hooks. Missing hooks
        // on an allocated instance are tested separately and must fail.
        let language = stub_language(Some(stub_scan_fn));
        let scanner = GeneratedExternalStreamingScanner::new(&language);
        assert_eq!(scanner.snapshot(), Ok(Vec::new()));
    }

    #[test]
    fn test_restore_empty_missing_hooks_does_not_report_rollback() {
        let mut language = stateful_language();
        language.external_scanner.serialize = None;
        language.external_scanner.deserialize = None;
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let token = scanner
            .scan_at(
                "x",
                0,
                &[true],
                LexMode {
                    lex_state: 0,
                    external_lex_state: 1,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!((token.kind, token.start, token.end), (42, 0, 1));
        assert_eq!(counter_of(&scanner), 1);
        assert_eq!(
            scanner.restore(&[]),
            Err(StreamingExternalScanError::RestoreUnsupported)
        );
        assert_eq!(counter_of(&scanner), 1);
    }

    #[test]
    fn test_snapshot_reported_oversize_returns_error_without_truncation() {
        let mut language = stateful_language();
        language.external_scanner.serialize = Some(oversized_report_serialize);
        let scanner = GeneratedExternalStreamingScanner::new(&language);
        assert_eq!(
            scanner.snapshot(),
            Err(StreamingExternalScanError::SnapshotTooLarge {
                len: MAX_GENERATED_SCANNER_SNAPSHOT_BYTES + 1,
                max: MAX_GENERATED_SCANNER_SNAPSHOT_BYTES,
            })
        );
        assert_eq!(counter_of(&scanner), 0);
    }

    #[test]
    fn test_snapshot_allocated_state_requires_paired_hooks() {
        for (missing_serialize, missing_deserialize) in [(true, true), (true, false), (false, true)]
        {
            let mut language = stateful_language();
            if missing_serialize {
                language.external_scanner.serialize = None;
            }
            if missing_deserialize {
                language.external_scanner.deserialize = None;
            }
            let scanner = GeneratedExternalStreamingScanner::new(&language);
            assert_eq!(
                scanner.snapshot(),
                Err(StreamingExternalScanError::SnapshotUnsupported)
            );
            assert_eq!(counter_of(&scanner), 0);
        }
    }

    #[test]
    fn test_restore_empty_invokes_reset_hook_with_null_buffer() {
        let mut language = stateful_language();
        language.external_scanner.deserialize = Some(resettable_deserialize);
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        scanner.restore(&7u32.to_le_bytes()).unwrap();
        assert_eq!(counter_of(&scanner), 7);
        scanner.restore(&[]).unwrap();
        assert_eq!(counter_of(&scanner), 0);
        assert_eq!(scanner.snapshot(), Ok(vec![0, 0, 0, 0]));
    }

    #[test]
    fn test_snapshot_full_capacity_round_trip_preserves_bytes() {
        let mut language = stateful_language();
        language.external_scanner.serialize = Some(full_capacity_serialize);
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        let snapshot = scanner.snapshot().unwrap();
        let expected: Vec<u8> = (0..MAX_GENERATED_SCANNER_SNAPSHOT_BYTES)
            .map(|index| index as u8)
            .collect();
        assert_eq!(snapshot, expected);
        scanner.restore(&snapshot).unwrap();
        assert_eq!(counter_of(&scanner), u32::from_le_bytes([0, 1, 2, 3]));
    }

    #[test]
    fn test_hookless_null_creator_does_not_claim_stateless_rollback() {
        let mut language = stub_language(Some(stub_scan_fn));
        language.external_scanner.create = Some(null_create);
        let mut scanner = GeneratedExternalStreamingScanner::new(&language);
        assert_eq!(
            scanner.snapshot(),
            Err(StreamingExternalScanError::SnapshotUnsupported)
        );
        assert_eq!(
            scanner.restore(&[]),
            Err(StreamingExternalScanError::RestoreUnsupported)
        );
    }

    unsafe extern "C" fn oversized_report_serialize(scanner: *mut c_void, buffer: *mut u8) -> u32 {
        // The fixture writes only four valid bytes, then reports an impossible
        // length. It does not perform an out-of-bounds write to test the guard.
        let _ = unsafe { stateful_serialize(scanner, buffer) };
        (MAX_GENERATED_SCANNER_SNAPSHOT_BYTES + 1) as u32
    }

    unsafe extern "C" fn full_capacity_serialize(_scanner: *mut c_void, buffer: *mut u8) -> u32 {
        for index in 0..MAX_GENERATED_SCANNER_SNAPSHOT_BYTES {
            unsafe { *buffer.add(index) = index as u8 };
        }
        MAX_GENERATED_SCANNER_SNAPSHOT_BYTES as u32
    }

    unsafe extern "C" fn resettable_deserialize(
        scanner: *mut c_void,
        buffer: *const u8,
        length: u32,
    ) {
        if length == 0 && buffer.is_null() && !scanner.is_null() {
            unsafe { *(scanner as *mut u32) = 0 };
        } else {
            unsafe { stateful_deserialize(scanner, buffer, length) };
        }
    }

    unsafe extern "C" fn null_create() -> *mut c_void {
        core::ptr::null_mut()
    }

    unsafe extern "C" fn stateful_create() -> *mut c_void {
        Box::into_raw(Box::new(0u32)) as *mut c_void
    }

    unsafe extern "C" fn stateful_destroy(scanner: *mut c_void) {
        if !scanner.is_null() {
            unsafe {
                let _ = Box::from_raw(scanner as *mut u32);
            }
        }
    }

    unsafe extern "C" fn stateful_scan_fn(
        scanner: *mut c_void,
        lexer: *mut c_void,
        valid_symbols: *const bool,
    ) -> bool {
        if scanner.is_null() {
            return false;
        }
        unsafe {
            let counter = &mut *(scanner as *mut u32);
            *counter = counter.wrapping_add(1);
        }
        unsafe { stub_scan_fn(scanner, lexer, valid_symbols) }
    }

    unsafe extern "C" fn stateful_serialize(scanner: *mut c_void, buffer: *mut u8) -> u32 {
        if scanner.is_null() || buffer.is_null() {
            return 0;
        }
        unsafe {
            let counter = *(scanner as *const u32);
            let bytes = counter.to_le_bytes();
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
            bytes.len() as u32
        }
    }

    unsafe extern "C" fn stateful_deserialize(
        scanner: *mut c_void,
        buffer: *const u8,
        length: u32,
    ) {
        if scanner.is_null() || buffer.is_null() || length < 4 {
            return;
        }
        unsafe {
            let mut bytes = [0u8; 4];
            core::ptr::copy_nonoverlapping(buffer, bytes.as_mut_ptr(), 4);
            *(scanner as *mut u32) = u32::from_le_bytes(bytes);
        }
    }

    fn stateful_language() -> TSLanguage {
        let mut language = stub_language(Some(stateful_scan_fn));
        language.external_scanner.create = Some(stateful_create);
        language.external_scanner.destroy = Some(stateful_destroy);
        language.external_scanner.serialize = Some(stateful_serialize);
        language.external_scanner.deserialize = Some(stateful_deserialize);
        language
    }

    fn counter_of(scanner: &GeneratedExternalStreamingScanner) -> u32 {
        assert!(!scanner.scanner.instance.is_null());
        unsafe { *(scanner.scanner.instance as *const u32) }
    }
}
