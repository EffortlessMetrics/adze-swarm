//! Gives characters to the lexers of a grammar, as in Tree-sitter's `lexer.c`.
//!
//! Generated lexers call back for each character, so those functions are short.
//! A position is kept as the address of the character, and the column only as
//! the address of the first character of the line. Rows, columns and byte
//! offsets in the sense of Tree-sitter are computed when somebody asks.

use crate::abi::*;
use crate::arena::{Arena, SharedArena};
use crate::generated::{LexState, LexStep, LexTable};
use crate::length::Length;
use crate::unicode::{DECODE_ERROR, decode_utf8, decode_utf16};
use std::ffi::c_void;
use std::ptr::null;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

const BYTE_ORDER_MARK: i32 = 0xfeff;
const NEWLINE: i32 = '\n' as i32;
const NOT_SET: usize = usize::MAX;

/// An arena with its lock. The lock is open while code of the caller runs, for
/// that code may use other trees in the same arena. Other threads may do so at
/// any time, see [`Self::give_way`].
#[derive(Default)]
pub(crate) struct ArenaHold {
    // Dropped first. It borrows from the arena below, which the `Arc` keeps in
    // place.
    guard: Option<MutexGuard<'static, Arena>>,
    arena: SharedArena,
    /// How often nobody had to give way yet.
    steps: u32,
}

/// Two parsers in one arena take turns after so many steps, so that they spend
/// little of their time on that.
const STEPS_OF_A_TURN: u32 = 64;
/// How long a parser lets other threads take the arena. One that sleeps needs a
/// moment to wake up.
const TURN: Duration = Duration::from_millis(2);

impl ArenaHold {
    /// The arena, locked until the next call of `unlock`.
    #[inline]
    pub(crate) fn get(&mut self) -> &mut Arena {
        self.guard.get_or_insert_with(|| Self::lock(&self.arena))
    }

    #[cold]
    fn lock(arena: &SharedArena) -> MutexGuard<'static, Arena> {
        let guard = arena.lock();
        // SAFETY: the guard borrows from the memory of the `Arc`, which stays
        // in place as long as `arena` does. That is the one of the `ArenaHold`,
        // which replaces it only after the guard is gone.
        unsafe { std::mem::transmute::<MutexGuard<'_, Arena>, MutexGuard<'static, Arena>>(guard) }
    }

    /// Let others use the arena.
    pub(crate) fn unlock(&mut self) {
        self.guard = None;
    }

    /// Let another thread use the arena if it has waited for some time. To copy
    /// or delete a tree, it need not wait for the whole parse.
    #[inline]
    pub(crate) fn give_way(&mut self) {
        self.steps += 1;
        if self.steps >= STEPS_OF_A_TURN {
            self.steps = 0;
            if self.arena.is_wanted() {
                self.let_others_in();
            }
        }
    }

    #[cold]
    fn let_others_in(&mut self) {
        self.unlock();
        let start = Instant::now();
        while self.arena.is_wanted() && start.elapsed() < TURN {
            std::thread::yield_now();
        }
    }

    /// Use another arena. Returns the old one.
    pub(crate) fn replace(&mut self, arena: SharedArena) -> SharedArena {
        self.unlock();
        std::mem::replace(&mut self.arena, arena)
    }

    /// The arena itself.
    pub(crate) fn shared(&self) -> &SharedArena {
        &self.arena
    }
}

/// A place in the text. Addresses count from `Lexer::base`.
#[derive(Clone, Copy)]
struct Mark {
    /// Address of the character, or [`NOT_SET`].
    at: usize,
    /// Address of column 0.
    line: usize,
    row: u32,
}

/// `Lexer`. The functions in `data` get a pointer to the whole.
#[repr(C)]
pub(crate) struct Lexer {
    pub(crate) data: TSLexer,
    now: Mark,
    /// The next character can be read without a check if it is before this
    /// address and is ASCII.
    fast_end: usize,
    /// Zero, or the same as `fast_end` while the current character is ASCII,
    /// has been read, and is no newline.
    next_end: usize,
    start: Mark,
    end: Mark,
    /// `current_included_range_index` and `included_range_count`.
    range_index: u32,
    range_count: u32,
    lookahead_size: u32,
    /// Whether `ranges` is just [`DEFAULT_RANGE`].
    has_default_range: bool,
    pub(crate) did_get_column: bool,
    /// Whether `column_base` is known.
    column_valid: bool,
    /// The address at which the number of characters in the line would be zero
    /// if each had one byte.
    column_base: usize,
    /// The address of byte 0 of the text, if it were all in this chunk.
    base: usize,
    /// Null if there is none.
    chunk: *const u8,
    chunk_start: u32,
    chunk_size: u32,
    input: TSInput,
    pub(crate) ranges: Vec<TSRange>,
    pub(crate) logger: TSLogger,
    message: Vec<u8>,
    /// Where the nodes go. It is here because the text comes from code of the
    /// caller.
    pub(crate) hold: ArenaHold,
}

const DEFAULT_RANGE: TSRange = TSRange {
    start_point: TSPoint { row: 0, column: 0 },
    end_point: TSPoint {
        row: u32::MAX,
        column: u32::MAX,
    },
    start_byte: 0,
    end_byte: u32::MAX,
};

const NO_LOGGER: TSLogger = TSLogger {
    payload: std::ptr::null_mut(),
    log: None,
};

const NO_INPUT: TSInput = TSInput {
    payload: std::ptr::null_mut(),
    read: None,
    encoding: ENCODING_UTF8,
    decode: None,
};

impl Lexer {
    /// `ts_lexer_init`.
    pub(crate) fn new() -> Self {
        const ORIGIN: Mark = Mark {
            at: 0,
            line: 0,
            row: 0,
        };
        Self {
            data: TSLexer {
                lookahead: 0,
                result_symbol: 0,
                advance,
                mark_end,
                get_column,
                is_at_included_range_start,
                eof,
                log: log as *const c_void,
            },
            now: ORIGIN,
            fast_end: 0,
            next_end: 0,
            start: ORIGIN,
            end: ORIGIN,
            range_index: 0,
            range_count: 1,
            lookahead_size: 0,
            has_default_range: true,
            did_get_column: false,
            column_valid: false,
            column_base: 0,
            base: 0,
            chunk: null(),
            chunk_start: 0,
            chunk_size: 0,
            input: NO_INPUT,
            ranges: vec![DEFAULT_RANGE],
            logger: NO_LOGGER,
            message: Vec::new(),
            hold: ArenaHold::default(),
        }
    }

    fn length(&self, mark: Mark) -> Length {
        Length::new(
            mark.at.wrapping_sub(self.base) as u32,
            mark.row,
            mark.at.wrapping_sub(mark.line) as u32,
        )
    }

    fn mark(&self, length: Length) -> Mark {
        let at = self.base.wrapping_add(length.bytes as usize);
        Mark {
            at,
            line: at.wrapping_sub(length.extent.column as usize),
            row: length.extent.row,
        }
    }

    #[inline]
    fn byte(&self) -> u32 {
        self.now.at.wrapping_sub(self.base) as u32
    }

    /// `current_position`.
    pub(crate) fn position(&self) -> Length {
        self.length(self.now)
    }

    /// `token_start_position`.
    pub(crate) fn token_start(&self) -> Length {
        self.length(self.start)
    }

    /// `token_end_position`.
    pub(crate) fn token_end(&self) -> Length {
        self.length(self.end)
    }

    /// `column_data`, to put it back with [`Self::set_column`].
    pub(crate) fn column(&self) -> Option<u32> {
        (self.column_valid).then(|| self.now.at.wrapping_sub(self.column_base) as u32)
    }

    pub(crate) fn set_column(&mut self, column: Option<u32>) {
        self.column_valid = column.is_some();
        self.column_base = self.now.at.wrapping_sub(column.unwrap_or(0) as usize);
    }

    /// `ts_lexer__eof`.
    #[inline]
    pub(crate) fn is_at_end(&self) -> bool {
        self.range_index == self.range_count
    }

    fn range(&self) -> Option<&TSRange> {
        self.ranges.get(self.range_index as usize)
    }

    /// Move to other addresses for the same places in the text.
    fn set_base(&mut self, base: usize) {
        let shift = base.wrapping_sub(self.base);
        for mark in [&mut self.now, &mut self.start, &mut self.end] {
            if mark.at != NOT_SET {
                mark.at = mark.at.wrapping_add(shift);
                mark.line = mark.line.wrapping_add(shift);
            }
        }
        self.column_base = self.column_base.wrapping_add(shift);
        self.base = base;
    }

    fn set_fast_end(&mut self) {
        self.fast_end = 0;
        self.next_end = 0;
        if self.chunk.is_null() || self.input.encoding != ENCODING_UTF8 {
            return;
        }
        if let Some(range) = self.range() {
            let chunk_end = u64::from(self.chunk_start) + u64::from(self.chunk_size);
            let end = chunk_end.min(range.end_byte.into());
            self.fast_end = self.base.wrapping_add(end as usize);
        }
    }

    /// `ts_lexer__clear_chunk`.
    fn clear_chunk(&mut self) {
        self.chunk = null();
        self.chunk_size = 0;
        self.chunk_start = 0;
        self.fast_end = 0;
        self.next_end = 0;
        // No address may be that of memory which the caller has back.
        self.set_base(0);
    }

    /// `ts_lexer__get_chunk`.
    fn get_chunk(&mut self) {
        let position = self.position();
        self.hold.unlock();
        let mut size = 0;
        let mut chunk = null();
        if let Some(read) = self.input.read {
            // SAFETY: the caller of `ts_parser_parse` vouches for its function.
            chunk = unsafe {
                read(
                    self.input.payload,
                    position.bytes,
                    position.extent,
                    &raw mut size,
                )
            }
            .cast::<u8>();
        }
        if size == 0 || chunk.is_null() {
            self.clear_chunk();
            self.chunk_start = position.bytes;
            self.range_index = self.range_count;
            return;
        }
        self.chunk = chunk;
        self.chunk_start = position.bytes;
        self.chunk_size = size;
        self.set_base(chunk.addr().wrapping_sub(position.bytes as usize));
        self.set_fast_end();
    }

    /// The text at a position, if the chunk and its range go on for `margin`
    /// bytes from there.
    #[inline]
    pub(crate) fn text_at(&self, position: u32, margin: usize) -> Option<*const u8> {
        let at = self.base.wrapping_add(position as usize);
        let offset = position.wrapping_sub(self.chunk_start) as usize;
        (position >= self.chunk_start && at.wrapping_add(margin) <= self.fast_end)
            .then(|| self.chunk.wrapping_add(offset))
    }

    /// Whether the text is plain UTF-8 and the only range is all of it.
    pub(crate) fn is_plain(&self) -> bool {
        self.input.encoding == ENCODING_UTF8 && self.logger.log.is_none() && self.has_default_range
    }

    /// The text from the current position to the end of the chunk.
    fn rest_of_chunk(&self) -> &[u8] {
        let offset = self.byte().wrapping_sub(self.chunk_start);
        if self.chunk.is_null() || offset >= self.chunk_size {
            return &[];
        }
        // SAFETY: the caller gave `chunk_size` bytes, and they stay until the
        // next call of its function.
        unsafe {
            std::slice::from_raw_parts(
                self.chunk.add(offset as usize),
                (self.chunk_size - offset) as usize,
            )
        }
    }

    fn decode(&self) -> (i32, u32) {
        let text = self.rest_of_chunk();
        match (self.input.encoding, self.input.decode) {
            (ENCODING_UTF8, _) => decode_utf8(text),
            (ENCODING_UTF16LE, _) => decode_utf16(text, false),
            (ENCODING_UTF16BE, _) => decode_utf16(text, true),
            (_, Some(decode)) => {
                let mut code = DECODE_ERROR;
                // SAFETY: the caller of `ts_parser_parse` vouches for its
                // function. The text is valid.
                let size = unsafe { decode(text.as_ptr(), text.len() as u32, &raw mut code) };
                (code, size)
            }
            _ => (DECODE_ERROR, 1),
        }
    }

    /// `ts_lexer__get_lookahead`.
    fn get_lookahead(&mut self) {
        let offset = self.now.at.wrapping_sub(self.base) as u32;
        if self.now.at < self.fast_end && offset >= self.chunk_start {
            // SAFETY: the position is inside the chunk.
            let byte = unsafe { self.chunk.with_addr(self.now.at).read() };
            if byte < 0x80 {
                self.lookahead_size = 1;
                self.data.lookahead = byte.into();
                self.set_next_end();
                return;
            }
        }
        self.decode_lookahead();
        self.set_next_end();
    }

    fn set_next_end(&mut self) {
        let is_simple = self.lookahead_size == 1
            && (0..0x80).contains(&self.data.lookahead)
            && self.data.lookahead != NEWLINE;
        self.next_end = if is_simple { self.fast_end } else { 0 };
    }

    fn decode_lookahead(&mut self) {
        let size = self.rest_of_chunk().len();
        if size == 0 {
            self.lookahead_size = 1;
            self.data.lookahead = 0;
            return;
        }
        (self.data.lookahead, self.lookahead_size) = self.decode();
        // The chunk may end inside a character.
        if self.data.lookahead == DECODE_ERROR && size < 4 {
            self.get_chunk();
            (self.data.lookahead, self.lookahead_size) = self.decode();
        }
        if self.data.lookahead == DECODE_ERROR {
            self.lookahead_size = 1;
        }
    }

    /// `ts_lexer_goto`.
    fn goto(&mut self, position: Length) {
        let offset = position.bytes.wrapping_sub(self.chunk_start);
        if self.has_default_range && self.range_index == 0 && offset < self.chunk_size {
            // The text is there, and so is the range.
            self.column_valid &= position.bytes == self.byte();
            self.now = self.mark(position);
            self.lookahead_size = 0;
            self.data.lookahead = 0;
            self.next_end = 0;
            if self.fast_end == 0 {
                self.set_fast_end();
            }
            return;
        }
        if position.bytes != self.byte() {
            self.column_valid = false;
        }
        let column = self.column();
        self.now = self.mark(position);
        let found = (self.ranges.iter().enumerate()).find(|(_, range)| {
            range.end_byte > position.bytes && range.end_byte > range.start_byte
        });
        if let Some((index, &range)) = found {
            if range.start_byte >= position.bytes {
                self.now = self.mark(start_of(&range));
            }
            self.range_index = index as u32;
            let offset = self.byte().wrapping_sub(self.chunk_start);
            if !self.chunk.is_null() && offset >= self.chunk_size {
                self.clear_chunk();
            }
            self.set_fast_end();
            self.lookahead_size = 0;
        } else {
            self.range_index = self.range_count;
            if let Some(last) = self.ranges.last() {
                self.now = self.mark(end_of(last));
            }
            self.clear_chunk();
            self.lookahead_size = 1;
        }
        self.data.lookahead = 0;
        self.set_column(column);
    }

    /// `ts_lexer__do_advance`.
    fn advance_slowly(&mut self, skip: bool) {
        let mut column = self.column();
        if self.lookahead_size > 0 {
            let at_start = self.byte() == 0;
            self.now.at = self.now.at.wrapping_add(self.lookahead_size as usize);
            if self.data.lookahead == NEWLINE {
                self.now.row = self.now.row.wrapping_add(1);
                self.now.line = self.now.at;
                column = Some(0);
            } else if !(at_start && self.data.lookahead == BYTE_ORDER_MARK) {
                column = column.map(|column| column.wrapping_add(1));
            }
        }
        while let Some(range) = self.range() {
            if self.byte() < range.end_byte && range.end_byte != range.start_byte {
                break;
            }
            self.range_index += 1;
            if let Some(next) = self.range() {
                self.now = self.mark(start_of(next));
            }
        }
        self.set_column(column);
        if skip {
            self.start = self.now;
        }
        if self.is_at_end() {
            self.clear_chunk();
            self.data.lookahead = 0;
            self.lookahead_size = 1;
            return;
        }
        if self.byte().wrapping_sub(self.chunk_start) >= self.chunk_size {
            self.get_chunk();
        } else {
            self.set_fast_end();
        }
        self.get_lookahead();
    }

    /// Read a token as [`LexTable::lex`] does, without calls through pointers.
    pub(crate) fn run(&mut self, table: &LexTable, state: TSStateId) -> bool {
        let mut number = state;
        let mut result = false;
        while let Some(state) = table.states.get(usize::from(number)) {
            if state.accept != LexState::NO_TOKEN {
                result = true;
                self.data.result_symbol = state.accept;
                self.mark_end();
            }
            let c = self.data.lookahead;
            // Only the value 0 can stand for the end.
            let step = if c == 0 && self.is_at_end() {
                state.at_end
            } else {
                table.step(number, c)
            };
            if step == LexStep::STOP {
                break;
            }
            self.advance(step.skips());
            number = step.state();
        }
        result
    }

    /// `ts_lexer__advance`.
    #[inline]
    pub(crate) fn advance(&mut self, skip: bool) {
        let next = self.now.at.wrapping_add(1);
        if next < self.next_end {
            // SAFETY: `next_end` is not above the end of the chunk, and `next`
            // is above its start, because the current character is in it.
            let byte = unsafe { self.chunk.with_addr(next).read() };
            if byte as i8 > b'\n' as i8 {
                self.now.at = next;
                self.data.lookahead = byte.into();
                if skip {
                    self.start = self.now;
                }
                return;
            }
        }
        self.advance_from_any(skip);
    }

    /// The same when this or the next character is a newline or not ASCII.
    #[inline(never)]
    fn advance_from_any(&mut self, skip: bool) {
        let next = self.now.at.wrapping_add(1);
        if next < self.fast_end && self.lookahead_size == 1 {
            // SAFETY: `fast_end` is not above the end of the chunk, and `next`
            // is above its start, because the current character is in it.
            let byte = unsafe { self.chunk.with_addr(next).read() };
            if byte < 0x80 {
                if self.data.lookahead == NEWLINE {
                    self.now.row = self.now.row.wrapping_add(1);
                    self.now.line = next;
                    self.column_base = next;
                    self.column_valid = true;
                }
                self.now.at = next;
                if skip {
                    self.start = self.now;
                }
                self.data.lookahead = byte.into();
                self.set_next_end();
                return;
            }
        }
        if !self.chunk.is_null() {
            self.advance_slowly(skip);
        }
    }

    fn log_character(&mut self, verb: &str) {
        if self.chunk.is_null() {
            return;
        }
        let code = self.data.lookahead;
        if (32..127).contains(&code) {
            self.log(
                LOG_LEX,
                &format!("{verb} character:'{}'", code as u8 as char),
            );
        } else {
            self.log(LOG_LEX, &format!("{verb} character:{code}"));
        }
    }

    /// Hand a message to the logger.
    pub(crate) fn log(&mut self, kind: TSLogType, text: &str) {
        let Some(log) = self.logger.log else {
            return;
        };
        self.message.clear();
        let length = text.len().min(TREE_SITTER_SERIALIZATION_BUFFER_SIZE - 1);
        self.message.extend(text.bytes().take(length));
        self.message.push(0);
        self.hold.unlock();
        // SAFETY: the caller of `ts_parser_set_logger` vouches for its
        // function. The message ends with a zero.
        unsafe { log(self.logger.payload, kind, self.message.as_ptr().cast()) };
    }

    /// `ts_parser_set_logger`.
    pub(crate) fn set_logger(&mut self, logger: TSLogger) {
        self.logger = logger;
        self.data.advance = if logger.log.is_some() {
            advance_with_log
        } else {
            advance
        };
    }

    /// `ts_lexer__mark_end`.
    #[inline]
    pub(crate) fn mark_end(&mut self) {
        self.end = self.now;
        if self.range_index > 0 {
            self.mark_end_of_range();
        }
    }

    fn mark_end_of_range(&mut self) {
        // At the start of a range, the token ends with the range before.
        if (self.range()).is_some_and(|range| self.byte() == range.start_byte)
            && let Some(before) = self.ranges.get(self.range_index as usize - 1)
        {
            self.end = self.mark(end_of(before));
        }
    }

    /// `ts_lexer__get_column`.
    fn get_column(&mut self) -> u32 {
        self.did_get_column = true;
        if !self.column_valid {
            let goal = self.byte();
            let mut line_start = self.position();
            line_start.bytes = line_start.bytes.wrapping_sub(line_start.extent.column);
            line_start.extent.column = 0;
            self.goto(line_start);
            self.set_column(Some(0));
            self.get_chunk();
            if !self.is_at_end() {
                self.get_lookahead();
                while self.byte() < goal && !self.is_at_end() && !self.chunk.is_null() {
                    self.advance_slowly(false);
                }
            }
        }
        self.column().unwrap_or(0)
    }

    /// `ts_lexer_set_input`.
    pub(crate) fn set_input(&mut self, input: TSInput) {
        self.input = input;
        self.clear_chunk();
        self.goto(self.position());
    }

    /// Forget the input, which belongs to the caller again.
    pub(crate) fn clear_input(&mut self) {
        self.input = NO_INPUT;
        self.clear_chunk();
    }

    /// `ts_lexer_reset`.
    #[inline]
    pub(crate) fn reset(&mut self, position: Length) {
        if position.bytes != self.byte() {
            self.goto(position);
        }
    }

    /// `ts_lexer_start`.
    #[inline]
    pub(crate) fn start(&mut self) {
        self.start = self.now;
        self.end.at = NOT_SET;
        self.data.result_symbol = 0;
        self.did_get_column = false;
        if !self.is_at_end() {
            if self.chunk_size == 0 {
                self.get_chunk();
            }
            if self.lookahead_size == 0 {
                self.get_lookahead();
            }
            if self.byte() == 0 {
                if self.data.lookahead == BYTE_ORDER_MARK {
                    if self.logger.log.is_some() {
                        self.log_character("skip");
                    }
                    self.advance(true);
                }
                self.set_column(Some(0));
            }
        }
    }

    /// `ts_lexer_finish`. Returns the larger one of `lookahead_end` and the end
    /// of the text that the token depends on.
    #[inline]
    pub(crate) fn finish(&mut self, lookahead_end: u32) -> u32 {
        if self.end.at == NOT_SET {
            self.mark_end();
        }
        if (self.end.at.wrapping_sub(self.base) as u32)
            < self.start.at.wrapping_sub(self.base) as u32
        {
            self.start = self.end;
        }
        // See `TSParser::has_changes` for the other bytes of a character.
        let mut end = self.byte().wrapping_add(1);
        if self.data.lookahead == DECODE_ERROR {
            end = end.wrapping_add(4);
        }
        end.max(lookahead_end)
    }

    /// Have this token again after another one was read.
    pub(crate) fn set_token(&mut self, start: Length, end: Length, symbol: TSSymbol) {
        self.start = self.mark(start);
        self.end = self.mark(end);
        self.data.result_symbol = symbol;
    }

    /// `ts_lexer_set_included_ranges`.
    pub(crate) fn set_ranges(&mut self, ranges: &[TSRange]) -> bool {
        let mut last = 0;
        for range in ranges {
            if range.start_byte < last || range.end_byte < range.start_byte {
                return false;
            }
            last = range.end_byte;
        }
        self.ranges.clear();
        if ranges.is_empty() {
            self.ranges.push(DEFAULT_RANGE);
        } else {
            self.ranges.extend_from_slice(ranges);
        }
        self.range_count = self.ranges.len() as u32;
        self.has_default_range = self.ranges == [DEFAULT_RANGE];
        self.goto(self.position());
        true
    }
}

fn start_of(range: &TSRange) -> Length {
    Length {
        bytes: range.start_byte,
        extent: range.start_point,
    }
}

fn end_of(range: &TSRange) -> Length {
    Length {
        bytes: range.end_byte,
        extent: range.end_point,
    }
}

// The functions that a grammar calls. The pointer leads to the `data` of a
// `Lexer`, and the parser has no other borrow of that lexer meanwhile.

unsafe extern "C" fn advance(lexer: *mut TSLexer, skip: bool) {
    // SAFETY: see above.
    unsafe { (*lexer.cast::<Lexer>()).advance(skip) }
}

unsafe extern "C" fn advance_with_log(lexer: *mut TSLexer, skip: bool) {
    // SAFETY: see above.
    let lexer = unsafe { &mut *lexer.cast::<Lexer>() };
    lexer.log_character(if skip { "skip" } else { "consume" });
    lexer.advance(skip);
}

unsafe extern "C" fn mark_end(lexer: *mut TSLexer) {
    // SAFETY: see above.
    unsafe { (*lexer.cast::<Lexer>()).mark_end() }
}

unsafe extern "C" fn get_column(lexer: *mut TSLexer) -> u32 {
    // SAFETY: see above.
    unsafe { (*lexer.cast::<Lexer>()).get_column() }
}

unsafe extern "C" fn is_at_included_range_start(lexer: *const TSLexer) -> bool {
    // SAFETY: see above.
    let lexer = unsafe { &*lexer.cast::<Lexer>() };
    (lexer.range()).is_some_and(|range| lexer.byte() == range.start_byte)
}

unsafe extern "C" fn eof(lexer: *const TSLexer) -> bool {
    // SAFETY: see above.
    unsafe { (*lexer.cast::<Lexer>()).is_at_end() }
}

/// `ts_lexer__log`. Callers pass more arguments for the format, which Rust
/// cannot read, so the message is the format itself.
unsafe extern "C" fn log(lexer: *const TSLexer, format: *const std::ffi::c_char) {
    // SAFETY: see above. The format is a C string.
    unsafe {
        let text = std::ffi::CStr::from_ptr(format).to_string_lossy();
        (*lexer.cast::<Lexer>().cast_mut()).log(LOG_LEX, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::ArenaHold;

    #[test]
    fn a_parser_lets_others_use_its_arena() {
        let mut hold = ArenaHold::default();
        hold.get();
        let arena = hold.shared().clone();
        let other = std::thread::spawn(move || arena.lock().size());
        // It never ends if the other thread has to wait for the parser.
        while !other.is_finished() {
            hold.give_way();
            hold.get();
        }
        assert_eq!(other.join().ok(), Some(0));
    }
}
