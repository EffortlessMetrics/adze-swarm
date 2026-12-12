//! Shared callback cursor for byte slices and registered C scanners.
//! Lookahead is speculative until the scanner returns an eligible token.
use super::{CExternalScanner, TSLexer};
use crate::external_scanner::Lexer;
use crate::linecol::LineCol;

trait Source {
    fn byte(&self, index: usize) -> Option<u8>;

    fn at_range_start(&self) -> bool {
        false
    }
}

impl Source for &[u8] {
    fn byte(&self, index: usize) -> Option<u8> {
        self.get(index).copied()
    }
}

impl Source for &dyn Lexer {
    fn byte(&self, index: usize) -> Option<u8> {
        self.lookahead_n(index)
    }

    fn at_range_start(&self) -> bool {
        self.is_at_included_range_start()
    }
}

struct Cursor<S> {
    source: S,
    position: usize,
    column: usize,
    token_start: usize,
    marked_end: Option<usize>,
}

impl<S: Source> Cursor<S> {
    fn new(source: S, position: usize, column: usize) -> Self {
        Self {
            source,
            position,
            column,
            token_start: position,
            marked_end: None,
        }
    }

    fn end(&self) -> usize {
        self.marked_end.unwrap_or(self.position)
    }

    fn length(&self) -> usize {
        self.end() - self.token_start
    }

    fn step(&mut self, skip: bool) {
        let Some(byte) = self.source.byte(self.position) else {
            return;
        };
        self.position += 1;
        if matches!(byte, b'\r' | b'\n') {
            if byte == b'\r' && self.source.byte(self.position) == Some(b'\n') {
                self.position += 1;
            }
            self.column = 0;
        } else {
            self.column = self.column.saturating_add(1);
        }
        if skip && self.marked_end.is_none() {
            self.token_start = self.position;
        }
    }

    fn as_lexer(&mut self) -> TSLexer {
        TSLexer {
            lookahead: Self::lookahead,
            advance: Self::advance,
            mark_end: Self::mark_end,
            get_column: Self::get_column,
            is_at_included_range_start: Self::at_range_start,
            eof: Self::eof,
            context: std::ptr::from_mut(self).cast(),
            result_symbol: 0,
        }
    }

    // SAFETY: The callback table and context are paired in as_lexer. Callers
    // must keep the original cursor live and stationary for the call and
    // invoke the callbacks serially, without retaining the pointers.
    unsafe fn context(lexer: *const TSLexer) -> *mut Self {
        // SAFETY: The caller passes the live, unmodified table from as_lexer.
        unsafe { (*lexer).context.cast() }
    }

    unsafe extern "C" fn lookahead(lexer: *mut TSLexer) -> u32 {
        // SAFETY: see the callback contract on context.
        let cursor = unsafe { &*Self::context(lexer) };
        cursor.source.byte(cursor.position).map_or(0, u32::from)
    }

    unsafe extern "C" fn advance(lexer: *mut TSLexer, skip: bool) {
        // SAFETY: see the callback contract on context.
        unsafe { &mut *Self::context(lexer) }.step(skip);
    }

    unsafe extern "C" fn mark_end(lexer: *mut TSLexer) {
        // SAFETY: see the callback contract on context.
        let cursor = unsafe { &mut *Self::context(lexer) };
        cursor.marked_end = Some(cursor.position);
    }

    unsafe extern "C" fn get_column(lexer: *mut TSLexer) -> u32 {
        // SAFETY: see the callback contract on context.
        let column = unsafe { (*Self::context(lexer)).column };
        u32::try_from(column).unwrap_or(u32::MAX)
    }

    unsafe extern "C" fn at_range_start(lexer: *const TSLexer) -> bool {
        // SAFETY: see the callback contract on context. A scan cannot
        // speculate past the end of its current included range.
        let cursor = unsafe { &*Self::context(lexer) };
        cursor.position == 0 && cursor.source.at_range_start()
    }

    unsafe extern "C" fn eof(lexer: *const TSLexer) -> bool {
        // SAFETY: see the callback contract on context.
        let cursor = unsafe { &*Self::context(lexer) };
        cursor.source.byte(cursor.position).is_none()
    }
}

/// Rust lexer adapter that implements the TSLexer interface.
pub struct RustLexerAdapter<'a>(Cursor<&'a [u8]>);

impl<'a> RustLexerAdapter<'a> {
    pub fn new(input: &'a [u8], position: usize) -> Self {
        let position = position.min(input.len());
        let line = LineCol::at_position(input, position);
        Self(Cursor::new(
            input,
            position,
            position.saturating_sub(line.line_start),
        ))
    }

    /// Current byte offset from the start of the line.
    pub fn get_column(&self) -> u32 {
        u32::try_from(self.0.column).unwrap_or(u32::MAX)
    }

    /// Return callbacks borrowing this adapter. Keep the adapter alive and
    /// stationary until the last call, and do not invoke callbacks concurrently.
    pub fn as_ts_lexer(&mut self) -> TSLexer {
        self.0.as_lexer()
    }

    /// Token bytes excluding a skipped prefix and lookahead past the mark.
    pub fn token_length(&self) -> usize {
        self.0.length()
    }
}

impl CExternalScanner {
    /// Commit only a valid scan. Offsets are relative to the caller's cursor,
    /// so the committed byte count includes any skipped prefix.
    pub(crate) fn scan_input(
        &mut self,
        lexer: &mut dyn Lexer,
        valid: &[bool],
    ) -> Option<(usize, usize)> {
        if !valid.iter().any(|&enabled| enabled) {
            return None;
        }
        let mut cursor = Cursor::new(&*lexer, 0, lexer.byte_column());
        let mut raw = cursor.as_lexer();
        // SAFETY: The cursor, source and validity slice live across this call.
        // The registry checked the mask width against the scanner declaration.
        if !unsafe { self.scan(&mut raw, valid) } {
            return None;
        }
        let index = usize::from(raw.result_symbol);
        // A marked zero-width token (for instance DEDENT at EOF) can
        // legitimately advance the parser state. A bare true with no
        // mark and no token bytes cannot.
        if valid.get(index) != Some(&true) || (cursor.length() == 0 && cursor.marked_end.is_none())
        {
            return None;
        }
        let consumed = cursor.end();
        let prefix = cursor.token_start;
        // Reset the token start on every successful probe, including a
        // zero-byte skip on an adapter reused after an included-range gap.
        lexer.skip_bytes(prefix);
        lexer.advance(consumed - prefix);
        lexer.mark_end();
        Some((index, consumed))
    }
}
