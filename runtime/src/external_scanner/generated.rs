//! External scanners of generated languages.
//!
//! Both native engines run a scanner through [`LanguageScanner`]. A scanner
//! callback receives a `lex::TsLexer` whose `data` points at a [`ScanCursor`].
//! Generated modules install the callbacks from [`hooks`], which translate
//! that lexer for a Tree-sitter C scanner or a Rust scanner.

use crate::lex::TsLexer;
use crate::pure_parser::{TSLanguage, TSLexState};
use core::cell::Cell;
use core::ffi::c_void;
use std::sync::OnceLock;

/// Most bytes one scanner state can hold, as in Tree-sitter's
/// `TREE_SITTER_SERIALIZATION_BUFFER_SIZE`.
pub(crate) const MAX_STATE_BYTES: usize = 1024;

/// The position of one scan. A scanner may look past the end it marks.
pub(crate) struct ScanCursor<'a> {
    input: &'a [u8],
    position: usize,
    token_start: usize,
    marked_end: Option<usize>,
    line: Cell<LinePosition>,
}

/// Where the last column request was. A scanner can ask at every token of a
/// long line, so the next request counts only what lies between.
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(not(feature = "pure-rust"), allow(dead_code))]
struct LinePosition {
    /// Address and length of the source, because a caller can change it.
    source: (usize, usize),
    position: usize,
    line_start: usize,
    characters: usize,
}

#[cfg(feature = "pure-rust")]
impl LinePosition {
    /// The same record for `position` in `source`.
    fn moved_to(mut self, source: &[u8], position: usize) -> Self {
        let count = |bytes: &[u8]| bytes.iter().filter(|&&byte| byte & 0xc0 != 0x80).count();
        let identity = (source.as_ptr().addr(), source.len());
        if self.source != identity || position < self.line_start {
            self = Self {
                source: identity,
                ..Self::default()
            };
        } else if position < self.position {
            if position - self.line_start < self.position - position {
                self.position = self.line_start;
                self.characters = 0;
            } else {
                let back = count(source.get(position..self.position).unwrap_or_default());
                self.characters = self.characters.saturating_sub(back);
                self.position = position;
            }
        }
        let mut passed = source.get(self.position..position).unwrap_or_default();
        if let Some(newline) = passed.iter().rposition(|&byte| byte == b'\n') {
            self.line_start = self.position + newline + 1;
            self.characters = 0;
            passed = passed.get(newline + 1..).unwrap_or_default();
        }
        self.characters += count(passed);
        self.position = position;
        self
    }
}

impl<'a> ScanCursor<'a> {
    fn new(input: &'a [u8], position: usize, line: LinePosition) -> Self {
        Self {
            input,
            position,
            token_start: position,
            marked_end: None,
            line: Cell::new(line),
        }
    }

    #[inline]
    fn step(&mut self, width: usize, skip: bool) {
        self.position = self.position.saturating_add(width).min(self.input.len());
        if skip {
            self.token_start = self.position;
        }
    }

    /// Bytes and characters from the start of the line to the cursor.
    #[cfg(feature = "pure-rust")]
    fn columns(&self) -> (usize, usize) {
        let line = self.line.get().moved_to(self.input, self.position);
        self.line.set(line);
        (line.position - line.line_start, line.characters)
    }

    /// Source from the cursor on.
    #[cfg(feature = "pure-rust")]
    fn rest(&self) -> &'a [u8] {
        self.input.get(self.position..).unwrap_or_default()
    }

    /// Token range. Padding skipped after the marked end is not part of it.
    fn range(&self) -> (usize, usize) {
        let end = self.marked_end.unwrap_or(self.position);
        (self.token_start.min(end), end)
    }

    /// # Safety
    /// `lexer` must be null or come from [`LanguageScanner::scan`], and no
    /// other reference to its cursor may be live.
    unsafe fn from_lexer<'b>(lexer: *mut TsLexer) -> Option<&'b mut Self> {
        // SAFETY: the caller guarantees the origin of a non-null lexer. Its
        // `data` is null or a live cursor.
        unsafe { lexer.as_ref()?.data.cast::<Self>().as_mut() }
    }
}

unsafe extern "C" fn lookahead(lexer: *mut TsLexer) -> u32 {
    // SAFETY: called back by the scanner with the lexer that `scan` built.
    unsafe { ScanCursor::from_lexer(lexer) }
        .and_then(|cursor| cursor.input.get(cursor.position))
        .map_or(0, |&byte| u32::from(byte))
}

unsafe extern "C" fn advance(lexer: *mut TsLexer, skip: bool) {
    // SAFETY: called back by the scanner with the lexer that `scan` built.
    if let Some(cursor) = unsafe { ScanCursor::from_lexer(lexer) } {
        cursor.step(1, skip);
    }
}

unsafe extern "C" fn mark_end(lexer: *mut TsLexer) {
    // SAFETY: called back by the scanner with the lexer that `scan` built.
    if let Some(cursor) = unsafe { ScanCursor::from_lexer(lexer) } {
        cursor.marked_end = Some(cursor.position);
    }
}

/// A token that a scanner recognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScannedToken {
    /// Scanner slot, in declaration order.
    pub(crate) slot: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Why scanner state could not be saved or restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateError {
    TooLarge(usize),
    Unsupported,
}

/// One flag per slot. Most languages have few slots.
pub(crate) type Slots = smallvec::SmallVec<[bool; 32]>;

/// One scanner instance of a generated language.
#[derive(Debug)]
pub(crate) struct LanguageScanner<'a> {
    language: &'a TSLanguage,
    pub(crate) instance: *mut c_void,
    line: LinePosition,
    bytes_read: usize,
    /// Every lexer state of the language, once.
    lex_states: OnceLock<Vec<u16>>,
}

impl<'a> LanguageScanner<'a> {
    pub(crate) fn new(language: &'a TSLanguage) -> Self {
        // SAFETY: the generated `create` hook takes no arguments.
        let instance = language
            .external_scanner
            .create
            .map_or(core::ptr::null_mut(), |create| unsafe { create() });
        let mut scanner = Self {
            language,
            instance,
            line: LinePosition::default(),
            bytes_read: 0,
            lex_states: OnceLock::new(),
        };
        // Tree-sitter resets a new scanner before its first scan, and some
        // scanners only then reach the state that they begin with.
        if language.is_imported() && language.external_scanner.deserialize.is_some() {
            let _ = scanner.restore(&[]);
        }
        scanner
    }

    /// Count the next column from the start of its line, for a source that
    /// can have changed in place since the last scan.
    #[cfg(feature = "glr")]
    pub(crate) fn forget_line(&mut self) {
        self.line = LinePosition::default();
    }

    pub(crate) fn language(&self) -> &'a TSLanguage {
        self.language
    }

    /// Run the scanner at `position`. `valid` has one entry per slot. The
    /// slot of the returned token is not checked against it.
    pub(crate) fn scan(
        &mut self,
        input: &[u8],
        position: usize,
        valid: &[bool],
    ) -> Option<ScannedToken> {
        let scan = self.language.external_scanner.scan?;
        // Native result symbols start at one, so slot zero is reserved.
        let mut native_valid = Slots::with_capacity(valid.len() + 1);
        native_valid.push(false);
        native_valid.extend_from_slice(valid);
        let mut cursor = ScanCursor::new(input, position.min(input.len()), self.line);
        let mut lexer = TsLexer {
            lookahead,
            advance,
            mark_end,
            result_symbol: u16::MAX,
            data: (&raw mut cursor).cast(),
        };
        // SAFETY: the instance came from this language's `create` hook. The
        // lexer, its cursor and the mask outlive the call.
        let found = unsafe {
            scan(
                self.instance,
                (&raw mut lexer).cast(),
                native_valid.as_ptr(),
            )
        };
        self.line = cursor.line.get();
        self.bytes_read = cursor.position.saturating_sub(position);
        if !found || lexer.result_symbol == u16::MAX {
            return None;
        }
        let slot = usize::from(lexer.result_symbol).checked_sub(1)?;
        let (start, end) = cursor.range();
        Some(ScannedToken { slot, start, end })
    }

    /// How far the last scan went, past the end that it marked too.
    pub(crate) fn bytes_read(&self) -> usize {
        self.bytes_read
    }

    /// Whether a token over `span` that the parser has not asked for can stand.
    /// Tree-sitter's lexer states each serve several parser states, so it finds
    /// a token more often than the internal lexer does here. White space, which
    /// ends a statement in many languages, therefore only stands if no lexer
    /// state reads a token behind it.
    pub(crate) fn is_unread(&self, source: &[u8], span: core::ops::Range<usize>) -> bool {
        let rest = source.get(span.start..).unwrap_or_default();
        let Some(skipped) = rest.iter().position(|byte| !byte.is_ascii_whitespace()) else {
            return false;
        };
        let start = span.start + skipped;
        if start < span.end {
            return true;
        }
        let Some(lex) = self.language.lex_fn else {
            return false;
        };
        let states = self.lex_states.get_or_init(|| {
            if self.language.lex_modes.is_null() {
                return vec![0];
            }
            let mut states: Vec<_> = (0..self.language.state_count as usize)
                // SAFETY: `lex_modes` holds one entry for each of `state_count` states.
                .map(|state| unsafe { (*self.language.lex_modes.add(state)).lex_state })
                .collect();
            states.sort_unstable();
            states.dedup();
            states
        });
        states.iter().all(|&lex_state| {
            let mode = TSLexState {
                lex_state,
                external_lex_state: 0,
            };
            crate::lex::native_callback::lex_once(lex, source, start, mode).is_none()
        })
    }

    /// Slots that the parser can use in a state. Up to 16 slots, the lex
    /// mode is their mask. With more, the language has a row for each state.
    pub(crate) fn valid_slots(&self, state: u16, external_lex_state: u16) -> Slots {
        let count = self.language.external_token_count as usize;
        if count <= u16::BITS as usize {
            return (0..count)
                .map(|slot| external_lex_state >> slot & 1 != 0)
                .collect();
        }
        let rows = self.language.external_scanner.states;
        if external_lex_state == 0
            || rows.is_null()
            || u32::from(state) >= self.language.state_count
        {
            return Slots::from_elem(false, count);
        }
        // SAFETY: the table has `count` entries for each of the
        // `state_count` states, and `state` is one of them.
        let row =
            unsafe { core::slice::from_raw_parts(rows.add(usize::from(state) * count), count) };
        row.iter().map(|&valid| valid != 0).collect()
    }

    /// Parse-table column of a slot.
    pub(crate) fn column(&self, slot: usize) -> u16 {
        let map = self.language.external_scanner.symbol_map;
        if map.is_null() || slot >= self.language.external_token_count as usize {
            return slot as u16 + 1;
        }
        // SAFETY: with a scan callback the map has a reserved entry followed
        // by `external_token_count` columns. `slot` is within that count.
        unsafe { *map.add(slot + 1) }
    }

    /// A missing hook does not prove that an allocated instance is stateless.
    fn is_stateless(&self) -> bool {
        let hooks = &self.language.external_scanner;
        hooks.create.is_none()
            && hooks.serialize.is_none()
            && hooks.deserialize.is_none()
            && self.instance.is_null()
    }

    pub(crate) fn save(&self) -> Result<Vec<u8>, StateError> {
        let hooks = &self.language.external_scanner;
        let (Some(serialize), Some(_)) = (hooks.serialize, hooks.deserialize) else {
            return if self.is_stateless() {
                Ok(Vec::new())
            } else {
                Err(StateError::Unsupported)
            };
        };
        let mut buffer = [0u8; MAX_STATE_BYTES];
        // SAFETY: the hook accepts its own instance pointer, null included,
        // and may write at most the buffer size that Tree-sitter documents.
        let length = unsafe { serialize(self.instance, buffer.as_mut_ptr()) } as usize;
        buffer
            .get(..length)
            .map(<[u8]>::to_vec)
            .ok_or(StateError::TooLarge(length))
    }

    /// Restore saved state. Empty state resets the scanner.
    pub(crate) fn restore(&mut self, state: &[u8]) -> Result<(), StateError> {
        if state.len() > MAX_STATE_BYTES {
            return Err(StateError::TooLarge(state.len()));
        }
        let Some(deserialize) = self.language.external_scanner.deserialize else {
            return if self.is_stateless() && state.is_empty() {
                Ok(())
            } else {
                Err(StateError::Unsupported)
            };
        };
        let bytes = if state.is_empty() {
            core::ptr::null()
        } else {
            state.as_ptr()
        };
        // SAFETY: the hook accepts its own instance pointer and reads at most
        // `state.len()` bytes. A reset passes a null pointer and length zero.
        unsafe { deserialize(self.instance, bytes, state.len() as u32) };
        Ok(())
    }
}

impl Drop for LanguageScanner<'_> {
    fn drop(&mut self) {
        if !self.instance.is_null()
            && let Some(destroy) = self.language.external_scanner.destroy
        {
            // SAFETY: `create` returned this instance and nothing else frees it.
            unsafe { destroy(self.instance) };
        }
    }
}

/// Callbacks that generated modules place in `TSLanguage::external_scanner`.
#[cfg(feature = "pure-rust")]
pub mod hooks {
    use super::ScanCursor;
    use crate::external_scanner::{ExternalScanner, Lexer};
    use crate::lex::TsLexer;
    use crate::scanner_registry::{self, DynExternalScanner, RustScannerWrapper};
    use core::ffi::{c_char, c_void};

    /// `TSLexer` from Tree-sitter's `parser.h`.
    #[repr(C)]
    pub struct CLexer {
        lookahead: i32,
        result_symbol: u16,
        advance: unsafe extern "C" fn(*mut CLexer, bool),
        mark_end: unsafe extern "C" fn(*mut CLexer),
        get_column: unsafe extern "C" fn(*mut CLexer) -> u32,
        is_at_included_range_start: unsafe extern "C" fn(*const CLexer) -> bool,
        eof: unsafe extern "C" fn(*const CLexer) -> bool,
        log: CLog,
    }

    /// `TSLexer::log`. The build script compiles one per C scanner because
    /// stable Rust cannot define a variadic function.
    pub type CLog = unsafe extern "C" fn(*const CLexer, *const c_char, ...);

    /// `tree_sitter_<name>_external_scanner_scan`.
    pub type CScan = unsafe extern "C" fn(*mut c_void, *mut CLexer, *const bool) -> bool;

    // A scanner only sees the first field. The callbacks recover the rest.
    #[repr(C)]
    struct Bridge<'a> {
        lexer: CLexer,
        cursor: &'a mut ScanCursor<'a>,
        /// Bytes of the character that `lexer` shows.
        width: usize,
    }

    /// Next character and its width in bytes. Like Tree-sitter, an invalid
    /// byte reads as -1 and the end of input as 0.
    fn decode(input: &[u8]) -> (i32, usize) {
        let Some(&first) = input.first() else {
            return (0, 0);
        };
        let width = match first {
            0..=0x7f => return (i32::from(first), 1),
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return (-1, 1),
        };
        input
            .get(..width)
            .and_then(|bytes| core::str::from_utf8(bytes).ok())
            .and_then(|text| text.chars().next())
            .map_or((-1, 1), |character| (character as i32, width))
    }

    impl Bridge<'_> {
        fn read(&mut self) {
            (self.lexer.lookahead, self.width) = decode(self.cursor.rest());
        }
    }

    unsafe extern "C" fn advance(lexer: *mut CLexer, skip: bool) {
        // SAFETY: the scanner passes back the lexer from `scan_c`, which is
        // the first field of a live `Bridge`.
        let bridge = unsafe { &mut *lexer.cast::<Bridge<'_>>() };
        bridge.cursor.step(bridge.width, skip);
        // Some scanners read far ahead, and mostly characters of one byte.
        match bridge.cursor.input.get(bridge.cursor.position) {
            Some(&byte) if byte.is_ascii() => {
                bridge.lexer.lookahead = i32::from(byte);
                bridge.width = 1;
            }
            _ => bridge.read(),
        }
    }

    unsafe extern "C" fn mark_end(lexer: *mut CLexer) {
        // SAFETY: see `advance`.
        let bridge = unsafe { &mut *lexer.cast::<Bridge<'_>>() };
        bridge.cursor.marked_end = Some(bridge.cursor.position);
    }

    unsafe extern "C" fn get_column(lexer: *mut CLexer) -> u32 {
        // SAFETY: see `advance`.
        let bridge = unsafe { &*lexer.cast::<Bridge<'_>>() };
        let (_, characters) = bridge.cursor.columns();
        u32::try_from(characters).unwrap_or(u32::MAX)
    }

    unsafe extern "C" fn at_range_start(lexer: *const CLexer) -> bool {
        // SAFETY: see `advance`. The whole source is the only included range.
        unsafe { &*lexer.cast::<Bridge<'_>>() }.cursor.position == 0
    }

    unsafe extern "C" fn eof(lexer: *const CLexer) -> bool {
        // SAFETY: see `advance`.
        let bridge = unsafe { &*lexer.cast::<Bridge<'_>>() };
        bridge.cursor.position >= bridge.cursor.input.len()
    }

    /// Run a Tree-sitter C scanner.
    ///
    /// # Safety
    /// `payload` must belong to `scan`. `lexer` and `valid` must be the
    /// arguments of a native scan callback, unchanged.
    pub unsafe fn scan_c(
        scan: CScan,
        log: CLog,
        payload: *mut c_void,
        lexer: *mut c_void,
        valid: *const bool,
    ) -> bool {
        let native = lexer.cast::<TsLexer>();
        // SAFETY: the caller passes on the lexer that the runtime built.
        let Some(cursor) = (unsafe { ScanCursor::from_lexer(native) }) else {
            return false;
        };
        let mut bridge = Bridge {
            lexer: CLexer {
                lookahead: 0,
                result_symbol: 0,
                advance,
                mark_end,
                get_column,
                is_at_included_range_start: at_range_start,
                eof,
                log,
            },
            cursor,
            width: 0,
        };
        bridge.read();
        let bridge = &raw mut bridge;
        // SAFETY: the pointer covers the whole live `Bridge`, so callbacks can
        // reach its cursor. C slots start at zero, after the reserved entry.
        unsafe {
            if !scan(payload, bridge.cast(), valid.add(1)) {
                return false;
            }
            let Some(result) = (*bridge).lexer.result_symbol.checked_add(1) else {
                return false;
            };
            (*native).result_symbol = result;
        }
        true
    }

    struct RustScanner {
        scanner: Box<dyn DynExternalScanner>,
        slots: usize,
    }

    /// Create the scanner registered for `language`, or null without one.
    pub fn create_registered(language: &str, slots: usize) -> *mut c_void {
        scanner_registry::create_global(language).map_or(core::ptr::null_mut(), |scanner| {
            into_payload(scanner, slots)
        })
    }

    /// Create the scanner that a grammar names with `#[adze::external_scanner]`.
    pub fn create<S>(slots: usize) -> *mut c_void
    where
        S: ExternalScanner + Default + 'static,
    {
        let scanner = S::default();
        into_payload(Box::new(RustScannerWrapper { scanner }), slots)
    }

    fn into_payload(scanner: Box<dyn DynExternalScanner>, slots: usize) -> *mut c_void {
        Box::into_raw(Box::new(RustScanner { scanner, slots })).cast()
    }

    /// # Safety
    /// `payload` must come from [`create`] or [`create_registered`] and must not be used again.
    pub unsafe extern "C" fn destroy_rust(payload: *mut c_void) {
        if !payload.is_null() {
            // SAFETY: the create functions allocate the payload with `Box`.
            drop(unsafe { Box::from_raw(payload.cast::<RustScanner>()) });
        }
    }

    impl Lexer for ScanCursor<'_> {
        fn lookahead(&self) -> Option<u8> {
            self.lookahead_n(0)
        }

        fn lookahead_n(&self, n: usize) -> Option<u8> {
            self.input.get(self.position.checked_add(n)?).copied()
        }

        fn advance(&mut self, n: usize) {
            self.step(n, false);
        }

        fn skip_bytes(&mut self, n: usize) {
            self.step(n, true);
        }

        fn mark_end(&mut self) {
            self.marked_end = Some(self.position);
        }

        fn column(&self) -> usize {
            self.columns().0
        }

        fn is_at_included_range_start(&self) -> bool {
            self.position == 0
        }

        fn is_eof(&self) -> bool {
            self.position >= self.input.len()
        }
    }

    /// Run a Rust scanner. Its result names a scanner slot, and its length
    /// covers everything from the scan position, padding included.
    ///
    /// # Safety
    /// `payload` must come from [`create`] or [`create_registered`]. `lexer` and `valid`
    /// must be the arguments of a native scan callback.
    pub unsafe extern "C" fn scan_rust(
        payload: *mut c_void,
        lexer: *mut c_void,
        valid: *const bool,
    ) -> bool {
        let native = lexer.cast::<TsLexer>();
        // SAFETY: the caller guarantees the origin of both pointers. The mask
        // has a reserved entry followed by one entry per slot.
        let (registered, cursor, valid) = unsafe {
            let Some(registered) = payload.cast::<RustScanner>().as_mut() else {
                return false;
            };
            let Some(cursor) = ScanCursor::from_lexer(native) else {
                return false;
            };
            let valid = core::slice::from_raw_parts(valid.add(1), registered.slots);
            (registered, cursor, valid)
        };
        let start = cursor.position;
        let Some(result) = registered.scanner.scan(cursor, valid) else {
            return false;
        };
        let (Some(symbol), Some(end)) = (
            result.symbol.checked_add(1),
            start.checked_add(result.length),
        ) else {
            return false;
        };
        cursor.marked_end = Some(end);
        // SAFETY: `ScanCursor::from_lexer` accepted this lexer above.
        unsafe { (*native).result_symbol = symbol };
        true
    }

    /// # Safety
    /// `payload` must come from [`create`] or [`create_registered`] and `buffer` must hold
    /// 1024 bytes. A longer state reports its length without being written.
    pub unsafe extern "C" fn serialize_rust(payload: *mut c_void, buffer: *mut u8) -> u32 {
        // SAFETY: the caller guarantees the payload's origin.
        let Some(registered) = (unsafe { payload.cast::<RustScanner>().as_ref() }) else {
            return 0;
        };
        let mut state = Vec::new();
        registered.scanner.serialize(&mut state);
        if state.len() <= super::MAX_STATE_BYTES {
            // SAFETY: the buffer holds `MAX_STATE_BYTES` and is not `state`.
            unsafe { core::ptr::copy_nonoverlapping(state.as_ptr(), buffer, state.len()) };
        }
        u32::try_from(state.len()).unwrap_or(u32::MAX)
    }

    /// # Safety
    /// `payload` must come from [`create`] or [`create_registered`] and `buffer` must hold
    /// `length` bytes unless `length` is zero.
    pub unsafe extern "C" fn deserialize_rust(
        payload: *mut c_void,
        buffer: *const u8,
        length: u32,
    ) {
        // SAFETY: the caller guarantees both pointers.
        unsafe {
            let Some(registered) = payload.cast::<RustScanner>().as_mut() else {
                return;
            };
            let state = if length == 0 {
                &[]
            } else {
                core::slice::from_raw_parts(buffer, length as usize)
            };
            registered.scanner.deserialize(state);
        }
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::*;
    use crate::external_scanner::{ExternalScanner, Lexer, ScanResult};
    use crate::pure_parser::ExternalScanner as Callbacks;
    use core::ffi::c_char;

    type Scan = unsafe extern "C" fn(*mut c_void, *mut c_void, *const bool) -> bool;

    fn language(callbacks: impl FnOnce(&mut Callbacks)) -> TSLanguage {
        // SAFETY: the fields are integers, nullable pointers and optional
        // functions, for which zero is a valid value.
        let mut language: TSLanguage = unsafe { core::mem::zeroed() };
        language.external_token_count = 2;
        callbacks(&mut language.external_scanner);
        language
    }

    fn scan(scan: Scan, input: &[u8], position: usize) -> Option<ScannedToken> {
        let language = language(|hooks| hooks.scan = Some(scan));
        LanguageScanner::new(&language).scan(input, position, &[false, true])
    }

    unsafe extern "C" fn log(_: *const hooks::CLexer, _: *const c_char) {}

    // Every C callback, seen from "é\n→ x" at the arrow.
    unsafe extern "C" fn read_line(
        payload: *mut c_void,
        lexer: *mut c_void,
        valid: *const bool,
    ) -> bool {
        #[repr(C)]
        struct TSLexer {
            lookahead: i32,
            result_symbol: u16,
            advance: unsafe extern "C" fn(*mut TSLexer, bool),
            mark_end: unsafe extern "C" fn(*mut TSLexer),
            get_column: unsafe extern "C" fn(*mut TSLexer) -> u32,
            is_at_included_range_start: unsafe extern "C" fn(*const TSLexer) -> bool,
            eof: unsafe extern "C" fn(*const TSLexer) -> bool,
        }
        unsafe extern "C" fn inner(
            _: *mut c_void,
            lexer: *mut hooks::CLexer,
            valid: *const bool,
        ) -> bool {
            let lexer = lexer.cast::<TSLexer>();
            // SAFETY: `scan_c` passes a Tree-sitter lexer and two slots.
            unsafe {
                assert_eq!([*valid, *valid.add(1)], [false, true]);
                assert!(!((*lexer).is_at_included_range_start)(lexer));
                assert_eq!(((*lexer).get_column)(lexer), 0);
                assert_eq!((*lexer).lookahead, '→' as i32);
                ((*lexer).advance)(lexer, true);
                assert_eq!(((*lexer).get_column)(lexer), 1);
                ((*lexer).advance)(lexer, true);
                ((*lexer).advance)(lexer, false);
                ((*lexer).mark_end)(lexer);
                assert_eq!((*lexer).lookahead, 0);
                assert!(((*lexer).eof)(lexer));
                ((*lexer).advance)(lexer, false);
                (*lexer).result_symbol = 1;
            }
            true
        }
        // SAFETY: a non-variadic function accepts a call with no variadic
        // arguments on every supported target, and `inner` never calls it.
        let log = unsafe {
            core::mem::transmute::<
                unsafe extern "C" fn(*const hooks::CLexer, *const c_char),
                hooks::CLog,
            >(log)
        };
        // SAFETY: these are the arguments of a native scan callback.
        unsafe { hooks::scan_c(inner, log, payload, lexer, valid) }
    }

    #[test]
    fn c_lexer_reads_characters_and_columns() {
        let source = "é\n→ x".as_bytes();
        let expected = ScannedToken {
            slot: 1,
            start: 7,
            end: 8,
        };
        assert_eq!(scan(read_line, source, 3), Some(expected));
    }

    unsafe extern "C" fn mark_then_skip(
        _: *mut c_void,
        lexer: *mut c_void,
        _: *const bool,
    ) -> bool {
        let lexer = lexer.cast::<TsLexer>();
        // SAFETY: `lexer` is the live lexer of this scan.
        unsafe {
            ((*lexer).mark_end)(lexer);
            ((*lexer).advance)(lexer, true);
            (*lexer).result_symbol = 2;
        }
        true
    }

    #[test]
    fn padding_after_the_marked_end_is_not_part_of_the_token() {
        let token = scan(mark_then_skip, b"a\nb", 1).unwrap();
        assert_eq!((token.start, token.end), (1, 1));
    }

    #[derive(Default)]
    struct Grows(Vec<u8>);
    impl ExternalScanner for Grows {
        fn scan(&mut self, lexer: &mut dyn Lexer, valid: &[bool]) -> Option<ScanResult> {
            assert_eq!(valid, [false, true]);
            assert_eq!(lexer.column(), 1);
            self.0.resize(self.0.len() + 600, 7);
            lexer.skip_bytes(1);
            Some(ScanResult {
                symbol: 1,
                length: 2,
            })
        }
        fn serialize(&self, buffer: &mut Vec<u8>) {
            buffer.extend(&self.0);
        }
        fn deserialize(&mut self, buffer: &[u8]) {
            self.0 = buffer.to_vec();
        }
    }

    #[test]
    fn rust_scanner_state_round_trips_and_is_bounded() {
        unsafe extern "C" fn create() -> *mut c_void {
            hooks::create::<Grows>(2)
        }
        let language = language(|callbacks| {
            callbacks.scan = Some(hooks::scan_rust);
            callbacks.create = Some(create);
            callbacks.destroy = Some(hooks::destroy_rust);
            callbacks.serialize = Some(hooks::serialize_rust);
            callbacks.deserialize = Some(hooks::deserialize_rust);
        });
        let mut scanner = LanguageScanner::new(&language);
        let expected = ScannedToken {
            slot: 1,
            start: 2,
            end: 3,
        };
        assert_eq!(scanner.scan(b"a bc", 1, &[false, true]), Some(expected));
        let saved = scanner.save().unwrap();
        assert_eq!(saved, [7; 600]);
        scanner.scan(b"a bc", 1, &[false, true]);
        assert_eq!(scanner.save(), Err(StateError::TooLarge(1200)));
        scanner.restore(&saved).unwrap();
        assert_eq!(scanner.save().unwrap(), saved);
        scanner.restore(&[]).unwrap();
        assert!(scanner.save().unwrap().is_empty());
    }

    /// Reports the column where each scan starts as the end of its token.
    #[derive(Default)]
    struct Column;
    impl ExternalScanner for Column {
        fn scan(&mut self, lexer: &mut dyn Lexer, _: &[bool]) -> Option<ScanResult> {
            let length = lexer.column();
            Some(ScanResult { symbol: 1, length })
        }
        fn serialize(&self, _: &mut Vec<u8>) {}
        fn deserialize(&mut self, _: &[u8]) {}
    }

    unsafe extern "C" fn create_column() -> *mut c_void {
        hooks::create::<Column>(2)
    }

    fn column_language() -> TSLanguage {
        language(|callbacks| {
            callbacks.scan = Some(hooks::scan_rust);
            callbacks.create = Some(create_column);
            callbacks.destroy = Some(hooks::destroy_rust);
        })
    }

    #[test]
    fn columns_are_right_in_any_order_and_after_the_source_changes() {
        let language = column_language();
        let mut scanner = LanguageScanner::new(&language);
        let first = "ab→\ncdé f\n\nlong line".as_bytes();
        let second = &b"x\ny"[..];
        for source in [first, second, first] {
            // Forward, backward, then jumps of every size.
            let size = source.len() + 1;
            let ends = (0..size).chain((0..size).rev());
            let jumps = (0..size * size).map(|step| step * 7 % size);
            for position in ends.chain(jumps) {
                let before = &source[..position];
                let line = before.rsplit(|&byte| byte == b'\n').next().unwrap();
                scanner.scan(source, position, &[false, true]).unwrap();
                assert_eq!(scanner.line.position - scanner.line.line_start, line.len());
                let characters = line.iter().filter(|&&byte| byte & 0xc0 != 0x80).count();
                assert_eq!(scanner.line.characters, characters, "at {position}");
            }
        }
    }

    #[test]
    fn a_column_is_not_kept_from_another_source_of_the_same_length() {
        let language = column_language();
        let mut scanner = LanguageScanner::new(&language);
        for (source, characters) in [("aaaa", 4), ("éé", 2)] {
            scanner.scan(source.as_bytes(), 4, &[false, true]);
            assert_eq!(scanner.line.characters, characters);
        }
    }

    // Counting from the start of the line each time reads 45 GB here.
    #[test]
    fn a_column_request_at_every_byte_of_a_long_line_is_fast() {
        let language = column_language();
        let mut scanner = LanguageScanner::new(&language);
        let line = vec![b'a'; 300_000];
        for position in 0..=line.len() {
            let token = scanner.scan(&line, position, &[false, true]).unwrap();
            assert_eq!(token.end, position * 2);
        }
    }
}
