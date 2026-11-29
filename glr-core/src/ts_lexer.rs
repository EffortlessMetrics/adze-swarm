//! Tree-sitter FFI lexer wrapper for calling grammar's lex_fn
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

use crate::LexMode;
use std::ffi::{CStr, c_void};
use std::os::raw::c_char;
use std::ptr;

/// Tree-sitter lexer struct passed to lex function
#[repr(C)]
pub struct TSLexer {
    pub lookahead: i32,
    pub result_symbol: u16,
    pub advance: extern "C" fn(lexer: *mut TSLexer, is_skipped: bool),
    pub mark_end: extern "C" fn(lexer: *mut TSLexer),
    pub get_column: extern "C" fn(lexer: *mut TSLexer) -> u32,
    pub is_at_included_range_start: extern "C" fn(lexer: *const TSLexer) -> bool,
    pub eof: extern "C" fn(lexer: *const TSLexer) -> bool,
    pub log: extern "C" fn(lexer: *const TSLexer, message: *const c_char),
}

/// Function pointer type for lexer functions
pub type LexFn = unsafe extern "C" fn(lexer: *mut TSLexer, state: u16) -> bool;

/// Tree-sitter lex mode struct
#[repr(C)]
pub struct TSLexMode {
    pub lex_state: u16,
    pub external_lex_state: u16,
}

/// Tree-sitter language struct (partial - only fields we need)
#[repr(C)]
pub struct TSLanguage {
    pub version: u32,
    pub symbol_count: u32,
    pub alias_count: u32,
    pub token_count: u32,
    pub external_token_count: u32,
    pub state_count: u32,
    pub large_state_count: u32,
    pub production_id_count: u32,
    pub field_count: u32,
    pub max_alias_sequence_length: u16,
    // Skip parse table pointers we don't need
    _parse_table: *const u16,
    _small_parse_table: *const u16,
    _small_parse_table_map: *const u32,
    _parse_actions: *const c_void,
    _symbol_names: *const *const c_char,
    _field_names: *const *const c_char,
    _field_map_slices: *const c_void,
    _field_map_entries: *const c_void,
    _symbol_metadata: *const c_void,
    _public_symbol_map: *const u16,
    _alias_map: *const u16,
    _alias_sequences: *const u16,
    /// Lex modes for each state
    pub lex_modes: *const TSLexMode,
    /// Lex function
    pub lex_fn: Option<LexFn>,
    /// Keyword lex function
    pub keyword_lex_fn: Option<LexFn>,
    /// Capture function for keywords
    pub keyword_capture_token: u16,
    /// External scanner functions
    pub external_scanner: ExternalScanner,
}

/// External scanner functions
#[repr(C)]
pub struct ExternalScanner {
    pub states: *const bool,
    pub symbol_map: *const u16,
    pub create: Option<extern "C" fn() -> *mut c_void>,
    pub destroy: Option<extern "C" fn(scanner: *mut c_void)>,
    pub scan: Option<
        extern "C" fn(
            scanner: *mut c_void,
            lexer: *mut TSLexer,
            valid_symbols: *const bool,
        ) -> bool,
    >,
    pub serialize: Option<extern "C" fn(scanner: *mut c_void, buffer: *mut c_char) -> u32>,
    pub deserialize:
        Option<extern "C" fn(scanner: *mut c_void, buffer: *const c_char, length: u32)>,
}

/// Token produced by the lexer
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextToken {
    pub kind: u32,
    pub start: u32,
    pub end: u32,
}

#[repr(C)]
struct TSLexerWrapper<'a> {
    lexer: TSLexer,
    host: TsLexerHost<'a>,
}

impl<'a> TSLexerWrapper<'a> {
    fn from_mut_lexer(lexer: *mut TSLexer) -> &'a mut Self {
        // SAFETY: `TSLexerWrapper` is `#[repr(C)]` with `lexer` as its first field,
        // so a pointer to `lexer` has the same address as the wrapper.
        unsafe { &mut *(lexer.cast::<Self>()) }
    }

    fn from_const_lexer(lexer: *const TSLexer) -> &'a Self {
        // SAFETY: Same layout guarantee as `from_mut_lexer`, but for shared access.
        unsafe { &*(lexer.cast::<Self>()) }
    }

    fn refresh_lookahead(&mut self) {
        self.lexer.lookahead = self
            .host
            .input
            .get(self.host.pos)
            .map_or(0, |byte| i32::from(*byte));
    }
}

/// Host struct for callbacks from the C lexer
pub struct TsLexerHost<'a> {
    input: &'a [u8],
    pos: usize,
    end_mark: usize,
    token_start: usize,
    end_marked: bool,
<<<<<<< HEAD
    consumed_non_skipped: bool,
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
}

impl<'a> TsLexerHost<'a> {
    #[must_use]
    fn current_column(&self) -> u32 {
        let mut line_start = 0usize;
        let mut i = 0usize;
        let limit = self.pos.min(self.input.len());
        while i < limit {
            match self.input[i] {
                b'\n' => {
                    line_start = i + 1;
                }
                b'\r' => {
                    if i + 1 < limit && self.input[i + 1] == b'\n' {
                        i += 1;
                    }
                    line_start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        (limit - line_start) as u32
    }

    // C callbacks — invoked by the Tree-sitter lex_fn during `GrammarLexer::next()`.
    // SAFETY: Tree-sitter passes the same `TSLexer *` pointer that `GrammarLexer::next()`
    // provided to `lex_fn`. `TSLexerWrapper` is `#[repr(C)]` with `lexer` as the first field,
    // so casting that pointer back to the wrapper is valid for the duration of the call.
    extern "C" fn eof(lexer: *const TSLexer) -> bool {
        let wrapper = TSLexerWrapper::from_const_lexer(lexer);
        wrapper.host.pos >= wrapper.host.input.len()
    }

    extern "C" fn advance(lexer: *mut TSLexer, skip: bool) {
        let wrapper = TSLexerWrapper::from_mut_lexer(lexer);
        if wrapper.host.pos < wrapper.host.input.len() {
            wrapper.host.pos += 1;
            if skip {
<<<<<<< HEAD
                // Only leading skips (before any token byte and before an
                // explicit end) move the start.
                if !wrapper.host.consumed_non_skipped && !wrapper.host.end_marked {
                    wrapper.host.token_start = wrapper.host.pos;
                    wrapper.host.end_mark = wrapper.host.pos;
                }
            } else {
                wrapper.host.consumed_non_skipped = true;
                if !wrapper.host.end_marked {
                    wrapper.host.end_mark = wrapper.host.pos;
                }
=======
                // Skipped bytes precede the token. Only a leading skip (no
                // token byte yet, no explicit mark) moves the start — and
                // must never move an explicitly marked end (zero-width
                // tokens: mark_end at start, then skip-advance).
                if !wrapper.host.end_marked && wrapper.host.end_mark <= wrapper.host.token_start {
                    wrapper.host.token_start = wrapper.host.pos;
                    wrapper.host.end_mark = wrapper.host.pos;
                }
            } else if !wrapper.host.end_marked {
                wrapper.host.end_mark = wrapper.host.pos;
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            }
        }
        wrapper.refresh_lookahead();
    }

    extern "C" fn mark_end(lexer: *mut TSLexer) {
        let wrapper = TSLexerWrapper::from_mut_lexer(lexer);
        wrapper.host.end_mark = wrapper.host.pos;
        wrapper.host.end_marked = true;
    }

    extern "C" fn get_column(lexer: *mut TSLexer) -> u32 {
        let wrapper = TSLexerWrapper::from_mut_lexer(lexer);
        wrapper.host.current_column()
    }

    extern "C" fn is_at_included_range_start(lexer: *const TSLexer) -> bool {
        let wrapper = TSLexerWrapper::from_const_lexer(lexer);
        // Included-range APIs are not implemented in this wrapper yet.
        // Model the whole input as a single included range starting at byte 0.
        wrapper.host.pos == 0
    }

    extern "C" fn log(_lexer: *const TSLexer, message: *const c_char) {
        if message.is_null() {
            return;
        }

        // Tree-sitter's `log` callback is variadic in C, but generated lexers typically
        // pass a plain C string literal. Ignore invalid UTF-8 to preserve behavior.
        let _ = unsafe { CStr::from_ptr(message) }.to_str();
    }
}

/// Tree-sitter serialization buffer bound (`TREE_SITTER_SERIALIZATION_BUFFER_SIZE`).
pub const MAX_EXTERNAL_SCANNER_SNAPSHOT_BYTES: usize = 1024;

/// Bounded, clonable snapshot of external-scanner state (Experimental, #931).
/// One snapshot per GLR branch: clone before fork, restore per branch, so
/// state evolution on one branch cannot leak into another. This is the
/// lexer-local slice only; the GLR driver does not yet thread snapshots
/// per branch, so stateful scanners remain Experimental (Option A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalScannerSnapshot(Vec<u8>);

impl ExternalScannerSnapshot {
    /// Wrap serialized bytes; `None` if over the bounded size.
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        (bytes.len() <= MAX_EXTERNAL_SCANNER_SNAPSHOT_BYTES).then_some(Self(bytes))
    }
    /// Serialized scanner state bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Grammar lexer that calls the compiled Tree-sitter lex function
pub struct GrammarLexer {
    lang: *const TSLanguage,
}

impl GrammarLexer {
    /// Create a lexer for a specific Tree-sitter language
    ///
    /// # Safety
    ///
    /// `lang` must be a valid, non-null pointer to a live [`TSLanguage`]
    /// from Tree-sitter. It must remain valid for the lifetime of the
    /// returned wrapper. Passing an invalid pointer or one that outlives
    /// the wrapper is undefined behavior.
    pub unsafe fn new(lang: *const TSLanguage) -> Self {
        Self { lang }
    }

    /// Get the next token from the input
    ///
    /// When `mode.external_lex_state` is nonzero and the language has an
    /// external scanner, the scanner is tried first (Tree-sitter order):
    /// a scanner instance is created for this call and destroyed before
    /// returning, so no scanner state survives across calls. The scanner
    /// receives `valid_symbols` indexed by external-token index; a
    /// scanner-emitted token whose `valid_symbols` entry is `false` (or
    /// out of range) is rejected and the internal lexer runs instead,
    /// with the host position restored to `pos`. External index 0 is a
    /// legitimate token when `valid_symbols[0]` is true. The scanner is
    /// not called at all when `valid_symbols` has fewer than
    /// `external_token_count` entries, because a native scanner reads
    /// that many entries through the raw pointer. Returned `start`
    /// excludes bytes the scanner advanced over with `skip == true`,
    /// and an explicit `mark_end` is preserved across later lookahead
    /// advances. Scanner state still does not survive across calls;
    /// stateful branch isolation remains Experimental under #931.
    pub fn next(
        &self,
        input: &str,
        pos: usize,
        mode: LexMode,
        valid_symbols: &[bool],
    ) -> Option<NextToken> {
        self.next_impl(input, pos, mode, valid_symbols, None)
    }

    /// Like [`Self::next`], but restores `snapshot` into the fresh scanner
    /// before scanning and, on an accepted external token, writes back the
    /// post-scan serialized state (bounded; cleared if the scanner cannot
    /// serialize or exceeds the bound). Rejected scans leave `snapshot`
    /// unchanged. Clone the snapshot per GLR branch before calling.
    /// Experimental (#931 Option A retained): the GLR driver does not yet
    /// thread per-branch snapshots, so this does not promote stateful
    /// scanners beyond Experimental.
    pub fn next_with_external_snapshot(
        &self,
        input: &str,
        pos: usize,
        mode: LexMode,
        valid_symbols: &[bool],
        snapshot: &mut Option<ExternalScannerSnapshot>,
    ) -> Option<NextToken> {
        self.next_impl(input, pos, mode, valid_symbols, Some(snapshot))
    }

    fn next_impl(
        &self,
        input: &str,
        pos: usize,
        mode: LexMode,
        valid_symbols: &[bool],
        snapshot: Option<&mut Option<ExternalScannerSnapshot>>,
    ) -> Option<NextToken> {
        let mut wrapper = TSLexerWrapper {
            lexer: TSLexer {
                lookahead: 0,
                result_symbol: 0,
                advance: TsLexerHost::advance,
                mark_end: TsLexerHost::mark_end,
                get_column: TsLexerHost::get_column,
                is_at_included_range_start: TsLexerHost::is_at_included_range_start,
                eof: TsLexerHost::eof,
                log: TsLexerHost::log,
            },
            host: TsLexerHost {
                input: input.as_bytes(),
                pos,
                end_mark: pos,
                token_start: pos,
                end_marked: false,
<<<<<<< HEAD
                consumed_non_skipped: false,
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            },
        };
        wrapper.refresh_lookahead();

        // SAFETY: `self.lang` was required to be a valid, non-null pointer to a live
        // TSLanguage by the safety contract of `GrammarLexer::new()`.
        let lang = unsafe { &*self.lang };
        if mode.external_lex_state != 0
            && let Some(scan) = lang.external_scanner.scan
            && valid_symbols.len() >= lang.external_token_count as usize
            && valid_symbols.iter().any(|valid| *valid)
        {
            let saved_pos = wrapper.host.pos;
            let saved_end = wrapper.host.end_mark;
            let saved_start = wrapper.host.token_start;
            let saved_marked = wrapper.host.end_marked;
<<<<<<< HEAD
            let saved_consumed = wrapper.host.consumed_non_skipped;
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            let instance = lang
                .external_scanner
                .create
                .map_or(ptr::null_mut(), |create| create());
            // Restore branch snapshot before scanning; if a snapshot was
            // supplied but cannot be restored, do not scan statelessly.
            let restored = match snapshot.as_deref() {
                None => true,
                Some(None) => true,
                Some(Some(snap)) => match lang.external_scanner.deserialize {
                    Some(deserialize) if !instance.is_null() => {
                        deserialize(
                            instance,
                            snap.as_bytes().as_ptr().cast::<c_char>(),
                            snap.as_bytes().len() as u32,
                        );
                        true
                    }
                    _ => false,
                },
            };
            // `scan` receives the same TSLexer pointer contract as `lex_fn`
            // plus the caller-owned `valid_symbols` slice for this call; the
            // field type is a safe `extern "C" fn` pointer, so no unsafe block
            // is needed (or allowed under `-D warnings`).
            let scanned = restored
                && scan(
                    instance,
                    ptr::addr_of_mut!(wrapper.lexer),
                    valid_symbols.as_ptr(),
                );
            let emitted = wrapper.lexer.result_symbol as usize;
            let accepted = scanned
                && wrapper.lexer.result_symbol != 0
                && valid_symbols.get(emitted).copied().unwrap_or(false);
            if accepted && let Some(slot) = snapshot {
                *slot = match lang.external_scanner.serialize {
                    Some(serialize) if !instance.is_null() => {
                        let mut buf = [0 as c_char; MAX_EXTERNAL_SCANNER_SNAPSHOT_BYTES];
                        let len = serialize(instance, buf.as_mut_ptr()) as usize;
                        (len <= MAX_EXTERNAL_SCANNER_SNAPSHOT_BYTES).then(|| {
                            ExternalScannerSnapshot(buf[..len].iter().map(|b| *b as u8).collect())
                        })
                    }
                    _ => None,
                };
            }
            if let Some(destroy) = lang.external_scanner.destroy
                && !instance.is_null()
            {
                destroy(instance);
            }
<<<<<<< HEAD
            let emitted = wrapper.lexer.result_symbol as usize;
            let accepted = scanned
                && emitted < lang.external_token_count as usize
                && valid_symbols.get(emitted).copied().unwrap_or(false);
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            if accepted {
                let kind = if lang.external_scanner.symbol_map.is_null() {
                    u32::from(wrapper.lexer.result_symbol)
                } else {
                    // SAFETY: `emitted < external_token_count`, which is
                    // the length of a real language's `symbol_map`.
                    u32::from(unsafe { *lang.external_scanner.symbol_map.add(emitted) })
                };
                return Some(NextToken {
                    kind,
                    start: wrapper.host.token_start as u32,
                    end: wrapper.host.end_mark as u32,
                });
            }
            wrapper.host.pos = saved_pos;
            wrapper.host.end_mark = saved_end;
            wrapper.host.token_start = saved_start;
            wrapper.host.end_marked = saved_marked;
<<<<<<< HEAD
            wrapper.host.consumed_non_skipped = saved_consumed;
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            wrapper.lexer.result_symbol = 0;
            wrapper.refresh_lookahead();
        }

        let lex_fn = lang.lex_fn?;
        // SAFETY: `lex_fn` is a Tree-sitter-generated C function that expects a valid
        // TSLexer pointer; `c_lexer` is a stack-local struct with valid callbacks.
        let ok = unsafe { lex_fn(ptr::addr_of_mut!(wrapper.lexer), mode.lex_state) };

        if !ok || wrapper.lexer.result_symbol == 0 {
            return None;
        }

        Some(NextToken {
            kind: wrapper.lexer.result_symbol as u32,
            start: wrapper.host.token_start as u32,
            end: wrapper.host.end_mark as u32,
        })
    }
}

// Example of how to get a Tree-sitter language function
// This would be linked from the compiled grammar library
#[allow(dead_code)]
unsafe extern "C" {
    // Example: Link to tree-sitter-json
    // fn tree_sitter_json() -> *const TSLanguage;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn test_ts_lexer_layout_matches_tree_sitter_abi() {
        assert_eq!(offset_of!(TSLexer, lookahead), 0);
        assert_eq!(offset_of!(TSLexer, result_symbol), 4);
        assert_eq!(offset_of!(TSLexer, advance), 8);
        assert_eq!(offset_of!(TSLexer, mark_end), 16);
        assert_eq!(offset_of!(TSLexer, get_column), 24);
        assert_eq!(offset_of!(TSLexer, is_at_included_range_start), 32);
        assert_eq!(offset_of!(TSLexer, eof), 40);
        assert_eq!(offset_of!(TSLexer, log), 48);
        assert_eq!(std::mem::size_of::<TSLexer>(), 56);
    }

    unsafe extern "C" fn test_lex_fn(lexer: *mut TSLexer, _state: u16) -> bool {
        let lexer = unsafe { &mut *lexer };
        if (lexer.eof)(lexer) {
            return false;
        }

        assert!(
            (lexer.is_at_included_range_start)(lexer),
            "should start at the whole-input included range"
        );
        assert_eq!((lexer.get_column)(lexer), 0, "stubbed get_column returns 0");
        let log_message = c"parser callback test".as_ptr();
        (lexer.log)(lexer, log_message);
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        lexer.result_symbol = 7;
        true
    }

    #[test]
    fn test_grammar_lexer_uses_tree_sitter_callback_abi() {
        let lex_modes = [TSLexMode {
            lex_state: 0,
            external_lex_state: 0,
        }];
        let lang = TSLanguage {
            version: 0,
            symbol_count: 0,
            alias_count: 0,
            token_count: 0,
            external_token_count: 0,
            state_count: 0,
            large_state_count: 0,
            production_id_count: 0,
            field_count: 0,
            max_alias_sequence_length: 0,
            _parse_table: ptr::null(),
            _small_parse_table: ptr::null(),
            _small_parse_table_map: ptr::null(),
            _parse_actions: ptr::null(),
            _symbol_names: ptr::null(),
            _field_names: ptr::null(),
            _field_map_slices: ptr::null(),
            _field_map_entries: ptr::null(),
            _symbol_metadata: ptr::null(),
            _public_symbol_map: ptr::null(),
            _alias_map: ptr::null(),
            _alias_sequences: ptr::null(),
            lex_modes: lex_modes.as_ptr(),
            lex_fn: Some(test_lex_fn),
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner {
                states: ptr::null(),
                symbol_map: ptr::null(),
                create: None,
                destroy: None,
                scan: None,
                serialize: None,
                deserialize: None,
            },
        };

        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer.next(
            "ab",
            0,
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            },
            &[],
        );

        assert!(token.is_some());
        let token = token.unwrap();
        assert_eq!(token.kind, 7);
        assert_eq!(token.start, 0);
        assert_eq!(token.end, 1);
    }

    // Serializes tests sharing SCANNER_CREATES/SCANNER_DESTROYS so parallel
    // runs cannot interleave create/destroy counts.
    static SCANNER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static SCANNER_CREATES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static SCANNER_DESTROYS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    extern "C" fn stub_scanner_create() -> *mut std::ffi::c_void {
        SCANNER_CREATES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::ptr::without_provenance_mut(1)
    }

    extern "C" fn stub_scanner_destroy(_scanner: *mut std::ffi::c_void) {
        SCANNER_DESTROYS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    extern "C" fn stub_scanner_scan(
        _scanner: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _valid_symbols: *const bool,
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
<<<<<<< HEAD
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        lexer.result_symbol = 1;
        true
    }

    extern "C" fn stub_scanner_scan_index_zero(
        _scanner: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _valid_symbols: *const bool,
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        lexer.result_symbol = 0;
        true
    }

    extern "C" fn stub_scanner_scan_mark_then_lookahead(
        _scanner: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _valid_symbols: *const bool,
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        lexer.result_symbol = 1;
        true
    }

<<<<<<< HEAD
    extern "C" fn stub_scanner_scan_skip_then_token(
        _scanner: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _valid_symbols: *const bool,
=======
    extern "C" fn stub_scan_zero_width_mark_then_skip(
        _s: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _v: *const bool,
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
        (lexer.mark_end)(lexer);
        (lexer.advance)(lexer, true);
        lexer.result_symbol = 1;
        true
    }
    extern "C" fn stub_scan_mark_then_advance(
        _s: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _v: *const bool,
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        (lexer.advance)(lexer, false);
        (lexer.advance)(lexer, true);
        lexer.result_symbol = 1;
        true
    }
    extern "C" fn stub_scan_skip_then_token(
        _s: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _v: *const bool,
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
        (lexer.advance)(lexer, true);
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        lexer.result_symbol = 1;
        true
    }
<<<<<<< HEAD

    extern "C" fn stub_scanner_scan_mark_advance_then_skip(
        _scanner: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _valid_symbols: *const bool,
    ) -> bool {
        let lexer = unsafe { &mut *lexer };
        (lexer.mark_end)(lexer);
        (lexer.advance)(lexer, false);
        (lexer.advance)(lexer, true);
        lexer.result_symbol = 1;
        true
    }

    fn external_test_language_with_scan(
        symbol_map: &[u16],
        scan: Option<extern "C" fn(*mut std::ffi::c_void, *mut TSLexer, *const bool) -> bool>,
    ) -> TSLanguage {
        let mut lang = external_test_language(symbol_map);
        lang.external_scanner.scan = scan;
=======
    fn external_test_language_with_scan(
        symbol_map: &[u16],
        scan: extern "C" fn(*mut std::ffi::c_void, *mut TSLexer, *const bool) -> bool,
    ) -> TSLanguage {
        let mut lang = external_test_language(symbol_map);
        lang.external_scanner.scan = Some(scan);
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
        lang
    }

    fn external_test_language(symbol_map: &[u16]) -> TSLanguage {
        TSLanguage {
            version: 0,
            symbol_count: 0,
            alias_count: 0,
            token_count: 0,
            external_token_count: 2,
            state_count: 0,
            large_state_count: 0,
            production_id_count: 0,
            field_count: 0,
            max_alias_sequence_length: 0,
            _parse_table: ptr::null(),
            _small_parse_table: ptr::null(),
            _small_parse_table_map: ptr::null(),
            _parse_actions: ptr::null(),
            _symbol_names: ptr::null(),
            _field_names: ptr::null(),
            _field_map_slices: ptr::null(),
            _field_map_entries: ptr::null(),
            _symbol_metadata: ptr::null(),
            _public_symbol_map: ptr::null(),
            _alias_map: ptr::null(),
            _alias_sequences: ptr::null(),
            lex_modes: ptr::null(),
            lex_fn: Some(test_lex_fn),
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner {
                states: ptr::null(),
                symbol_map: symbol_map.as_ptr(),
                create: Some(stub_scanner_create),
                destroy: Some(stub_scanner_destroy),
                scan: Some(stub_scanner_scan),
                serialize: None,
                deserialize: None,
            },
        }
    }

    #[test]
    fn external_scanner_token_accepted_when_valid_symbol_true() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language(&symbol_map);
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer
            .next(
                "ab",
                0,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 0b10,
                },
                &[false, true],
            )
            .expect("valid external token must be accepted");
        assert_eq!(token.kind, 41, "kind must map through symbol_map");
        assert_eq!((token.start, token.end), (0, 1));
        assert_eq!(
            SCANNER_CREATES.load(std::sync::atomic::Ordering::SeqCst),
            SCANNER_DESTROYS.load(std::sync::atomic::Ordering::SeqCst),
            "every created scanner instance must be destroyed"
        );
    }

    #[test]
    fn contract_external_scanner_must_respect_valid_symbols() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language(&symbol_map);
        let lexer = unsafe { GrammarLexer::new(&lang) };
        // Scanner emits external index 1, but valid_symbols[1] is false:
        // the token must be rejected and the internal lexer (kind 7)
        // must run from the restored position instead.
        let token = lexer
            .next(
                "ab",
                0,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 0b10,
                },
                &[true, false],
            )
            .expect("internal fallback token must be produced");
        assert_eq!(token.kind, 7, "invalid external token must be rejected");
        assert_eq!((token.start, token.end), (0, 1));
    }

    #[test]
<<<<<<< HEAD
    fn external_scanner_token_index_zero_accepted_when_valid() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang =
            external_test_language_with_scan(&symbol_map, Some(stub_scanner_scan_index_zero));
=======
    fn external_zero_width_mark_end_not_moved_by_skip_advance() {
        let symbol_map = [40u16, 41u16];
        let lang =
            external_test_language_with_scan(&symbol_map, stub_scan_zero_width_mark_then_skip);
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer
            .next(
                "ab",
                0,
                LexMode {
                    lex_state: 0,
<<<<<<< HEAD
                    external_lex_state: 1,
                },
                &[true, false],
            )
            .expect("external index 0 must be accepted when valid");
        assert_eq!(token.kind, 40);
=======
                    external_lex_state: 0b10,
                },
                &[false, true],
            )
            .expect("zero-width token");
        assert_eq!(
            (token.start, token.end),
            (0, 0),
            "explicit mark_end must stay at start after skip advance"
        );
    }

    #[test]
    fn external_mark_end_not_moved_by_later_advances() {
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language_with_scan(&symbol_map, stub_scan_mark_then_advance);
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer
            .next(
                "ab",
                0,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 0b10,
                },
                &[false, true],
            )
            .expect("marked token");
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
        assert_eq!((token.start, token.end), (0, 1));
    }

    #[test]
<<<<<<< HEAD
    fn external_scanner_undersized_valid_symbols_skips_scanner() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language(&symbol_map);
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let creates_before = SCANNER_CREATES.load(std::sync::atomic::Ordering::SeqCst);
        let token = lexer
            .next(
                "ab",
                0,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 1,
                },
                &[true],
            )
            .expect("internal fallback must run for undersized mask");
        assert_eq!(token.kind, 7);
        assert_eq!(
            SCANNER_CREATES.load(std::sync::atomic::Ordering::SeqCst),
            creates_before,
            "undersized mask must not reach native scanner"
        );
    }

    #[test]
    fn external_scanner_mark_end_preserved_across_lookahead() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language_with_scan(
            &symbol_map,
            Some(stub_scanner_scan_mark_then_lookahead),
        );
=======
    fn external_leading_skip_moves_token_start_not_end() {
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language_with_scan(&symbol_map, stub_scan_skip_then_token);
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer
            .next(
                "ab",
                0,
                LexMode {
                    lex_state: 0,
<<<<<<< HEAD
                    external_lex_state: 1,
                },
                &[false, true],
            )
            .expect("valid external token must be accepted");
        assert_eq!(token.kind, 41);
        assert_eq!(
            (token.start, token.end),
            (0, 1),
            "lookahead advance must not overwrite mark_end"
        );
    }

    #[test]
    fn external_scanner_skipped_input_sets_token_start() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang =
            external_test_language_with_scan(&symbol_map, Some(stub_scanner_scan_skip_then_token));
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer
            .next(
                " ab",
                0,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 1,
                },
                &[false, true],
            )
            .expect("valid external token must be accepted");
        assert_eq!(token.kind, 41);
        assert_eq!(
            (token.start, token.end),
            (1, 2),
            "skipped byte must not be in token start"
        );
    }

    #[test]
    fn external_scanner_skip_after_non_skipped_advance_preserves_marked_range() {
        let _lock = SCANNER_TEST_LOCK.lock().unwrap();
        let symbol_map = [40u16, 41u16];
        let lang = external_test_language_with_scan(
            &symbol_map,
            Some(stub_scanner_scan_mark_advance_then_skip),
        );
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let token = lexer
            .next(
                "a b",
                0,
                LexMode {
                    lex_state: 0,
                    external_lex_state: 1,
                },
                &[false, true],
            )
            .expect("valid external token must be accepted");
        assert_eq!(token.kind, 41);
        assert_eq!(
            (token.start, token.end),
            (0, 0),
            "skip after a non-skipped advance must not move start or replace explicit end"
        );
=======
                    external_lex_state: 0b10,
                },
                &[false, true],
            )
            .expect("skip-then-token");
        assert_eq!((token.start, token.end), (1, 2));
    }

    extern "C" fn stub_stateful_create() -> *mut std::ffi::c_void {
        Box::into_raw(Box::new(0u8)).cast::<std::ffi::c_void>()
    }
    extern "C" fn stub_stateful_destroy(s: *mut std::ffi::c_void) {
        if !s.is_null() {
            drop(unsafe { Box::from_raw(s.cast::<u8>()) });
        }
    }
    extern "C" fn stub_stateful_scan(
        s: *mut std::ffi::c_void,
        lexer: *mut TSLexer,
        _v: *const bool,
    ) -> bool {
        let counter = unsafe { &mut *s.cast::<u8>() };
        *counter += 1;
        let lexer = unsafe { &mut *lexer };
        (lexer.advance)(lexer, false);
        (lexer.mark_end)(lexer);
        lexer.result_symbol = 1;
        true
    }
    extern "C" fn stub_stateful_serialize(s: *mut std::ffi::c_void, buf: *mut c_char) -> u32 {
        unsafe {
            *buf = *s.cast::<u8>() as c_char;
        }
        1
    }
    extern "C" fn stub_stateful_deserialize(
        s: *mut std::ffi::c_void,
        buf: *const c_char,
        len: u32,
    ) {
        if len >= 1 {
            unsafe {
                *s.cast::<u8>() = *buf as u8;
            }
        }
    }

    #[test]
    fn external_snapshot_restores_and_branches_do_not_leak() {
        assert!(
            ExternalScannerSnapshot::from_bytes(vec![0; MAX_EXTERNAL_SCANNER_SNAPSHOT_BYTES + 1])
                .is_none()
        );
        let symbol_map = [40u16, 41u16];
        let mut lang = external_test_language_with_scan(&symbol_map, stub_stateful_scan);
        lang.external_scanner.create = Some(stub_stateful_create);
        lang.external_scanner.destroy = Some(stub_stateful_destroy);
        lang.external_scanner.serialize = Some(stub_stateful_serialize);
        lang.external_scanner.deserialize = Some(stub_stateful_deserialize);
        let lexer = unsafe { GrammarLexer::new(&lang) };
        let mode = LexMode {
            lex_state: 0,
            external_lex_state: 0b10,
        };
        let mut branch = None;
        lexer
            .next_with_external_snapshot("ab", 0, mode, &[false, true], &mut branch)
            .expect("first");
        assert_eq!(branch.as_ref().map(|s| s.as_bytes()), Some(&[1u8][..]));
        // Fork: clone snapshot for a second branch; both evolve from [1] to [2].
        let mut branch_b = branch.clone();
        lexer
            .next_with_external_snapshot("ab", 0, mode, &[false, true], &mut branch)
            .expect("branch a");
        lexer
            .next_with_external_snapshot("ab", 0, mode, &[false, true], &mut branch_b)
            .expect("branch b");
        assert_eq!(branch.as_ref().map(|s| s.as_bytes()), Some(&[2u8][..]));
        assert_eq!(
            branch_b.as_ref().map(|s| s.as_bytes()),
            Some(&[2u8][..]),
            "branch B must not see branch A's second increment as [3]"
        );
        // Fresh next() without snapshot remains stateless.
        let mut fresh = None;
        lexer
            .next_with_external_snapshot("ab", 0, mode, &[false, true], &mut fresh)
            .expect("fresh");
        assert_eq!(fresh.as_ref().map(|s| s.as_bytes()), Some(&[1u8][..]));
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
    }

    #[test]
    fn get_column_tracks_newlines_and_crlf() {
        let mut wrapper = TSLexerWrapper {
            lexer: TSLexer {
                lookahead: 0,
                result_symbol: 0,
                advance: TsLexerHost::advance,
                mark_end: TsLexerHost::mark_end,
                get_column: TsLexerHost::get_column,
                is_at_included_range_start: TsLexerHost::is_at_included_range_start,
                eof: TsLexerHost::eof,
                log: TsLexerHost::log,
            },
            host: TsLexerHost {
                input: b"ab\ncd\r\nef",
                pos: 2,
                end_mark: 0,
                token_start: 0,
                end_marked: false,
<<<<<<< HEAD
                consumed_non_skipped: false,
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            },
        };
        assert_eq!(TsLexerHost::get_column(&mut wrapper.lexer as *mut _), 2);
        wrapper.host.pos = 5;
        assert_eq!(TsLexerHost::get_column(&mut wrapper.lexer as *mut _), 2);
        wrapper.host.pos = 9;
        assert_eq!(TsLexerHost::get_column(&mut wrapper.lexer as *mut _), 2);
    }

    #[test]
    fn is_at_included_range_start_tracks_whole_input_start() {
        let mut wrapper = TSLexerWrapper {
            lexer: TSLexer {
                lookahead: 0,
                result_symbol: 0,
                advance: TsLexerHost::advance,
                mark_end: TsLexerHost::mark_end,
                get_column: TsLexerHost::get_column,
                is_at_included_range_start: TsLexerHost::is_at_included_range_start,
                eof: TsLexerHost::eof,
                log: TsLexerHost::log,
            },
            host: TsLexerHost {
                input: b"hello",
                pos: 0,
                end_mark: 0,
                token_start: 0,
                end_marked: false,
<<<<<<< HEAD
                consumed_non_skipped: false,
=======
>>>>>>> 3d9bffd4 (fix(glr-core): preserve explicit mark_end and add scanner snapshot slice)
            },
        };
        assert!(TsLexerHost::is_at_included_range_start(
            &wrapper.lexer as *const _
        ));
        wrapper.host.pos = 3;
        assert!(!TsLexerHost::is_at_included_range_start(
            &wrapper.lexer as *const _
        ));
    }
}
