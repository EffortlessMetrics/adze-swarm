//! The parse table of a language, with its rows unpacked as they are used.
//!
//! The states of a grammar with few actions have packed rows, and each lookup
//! there is a search. All parsers of a language share the unpacked ones.

use crate::abi::*;
use crate::language::{Lang, TableEntry};
use crate::subtree::flag;
use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use std::ops::Deref;
use std::ptr::{NonNull, null};
use std::sync::atomic::{AtomicPtr, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// Unpacked rows use at most about this much memory. Rows after that stay
/// packed.
const MAX_ROW_BYTES: usize = 8 << 20;

/// A place for each number that a state can have. The memory that no state uses
/// is never touched.
const STATES: Layout = Layout::new::<[State; 1 << 16]>();

/// What the parser needs in a state.
#[repr(C)]
#[derive(Default)]
struct State {
    /// The unpacked row, or null before its first use.
    row: AtomicPtr<u16>,
    lex_state: AtomicU16,
    external_lex_state: AtomicU16,
    reserved_word_set_id: AtomicU16,
}

/// Memory for rows.
#[derive(Default)]
struct Rows {
    /// Each block with its size in values.
    blocks: Vec<(NonNull<u16>, usize)>,
    /// How much of the last block is in use.
    used: usize,
    bytes: usize,
}

/// A language with its unpacked rows.
pub(crate) struct Tables {
    language: Lang,
    states: NonNull<State>,
    state_count: usize,
    symbol_count: usize,
    /// For each symbol the flags for visible and named.
    symbol_flags: Box<[u8]>,
    /// For each production whether it has any alias.
    has_aliases: Box<[bool]>,
    rows: Mutex<Rows>,
}

// SAFETY: a language is never changed, the states are atomic, and the rows are
// written before others see them.
unsafe impl Send for Tables {}
// SAFETY: see above.
unsafe impl Sync for Tables {}

/// Those in use by any parser.
static KNOWN: Mutex<Vec<(usize, Weak<Tables>)>> = Mutex::new(Vec::new());

/// Stands for a row that stays packed.
static PACKED: u16 = 0;

impl Deref for Tables {
    type Target = Lang;

    fn deref(&self) -> &Lang {
        &self.language
    }
}

impl Tables {
    /// The tables of this language.
    pub(crate) fn of(language: Lang) -> Arc<Self> {
        let address = language.as_ptr().addr();
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|(_, tables)| tables.strong_count() > 0);
        let found = known.iter().find(|(other, _)| *other == address);
        if let Some(tables) = found.and_then(|(_, tables)| tables.upgrade()) {
            return tables;
        }
        let tables = Arc::new(Self::new(language));
        known.push((address, Arc::downgrade(&tables)));
        tables
    }

    fn new(language: Lang) -> Self {
        let state_count = language.state_count().max(1) as usize;
        // SAFETY: the layout is not empty. All parts of a `State` may be zero.
        let states = unsafe { alloc_zeroed(STATES) };
        let symbol_count = language.symbol_count() as usize;
        let symbol_flags = (0..symbol_count)
            .map(|symbol| {
                let metadata = language.metadata(symbol as TSSymbol);
                let visible = flag::VISIBLE * u16::from(metadata.visible);
                (visible | (flag::NAMED * u16::from(metadata.named))) as u8
            })
            .collect();
        let has_aliases = (0..language.production_count())
            .map(|production| language.has_aliases(production))
            .collect();
        Self {
            language,
            has_aliases,
            states: NonNull::new(states.cast()).unwrap_or_else(|| handle_alloc_error(STATES)),
            state_count,
            symbol_count,
            symbol_flags,
            rows: Mutex::default(),
        }
    }

    fn block_layout(length: usize) -> Layout {
        Layout::array::<u16>(length.max(1)).unwrap_or(Layout::new::<u16>())
    }

    /// The language itself.
    #[inline]
    pub(crate) fn lang(&self) -> Lang {
        self.language
    }

    #[inline]
    fn state(&self, state: TSStateId) -> &State {
        debug_assert!(usize::from(state) < self.state_count);
        // SAFETY: there is a place for each number of 16 bits.
        let state = unsafe { self.states.add(usize::from(state)).as_ref() };
        if state.row.load(Ordering::Acquire).is_null() {
            self.unpack(state);
        }
        state
    }

    /// The aliases of a production, or null if it has none.
    #[inline]
    pub(crate) fn aliases(&self, production: u16) -> *const TSSymbol {
        match self.has_aliases.get(usize::from(production)) {
            Some(false) => null(),
            _ => self.language.alias_sequence(production),
        }
    }

    /// Flags for visible and named of a symbol of a rule.
    #[inline]
    pub(crate) fn symbol_flags(&self, symbol: TSSymbol) -> u16 {
        (self.symbol_flags.get(usize::from(symbol))).map_or(0, |flags| u16::from(*flags))
    }

    #[cold]
    fn unpack(&self, state: &State) {
        let index = (&raw const *state).addr() - self.states.addr().get();
        // There is no other state in a valid table. But a wrong one must not
        // read other memory.
        let id = (index / size_of::<State>()).min(self.state_count - 1) as TSStateId;
        let mode = self.language.lex_mode(id);
        let relaxed = Ordering::Relaxed;
        state.lex_state.store(mode.lex_state, relaxed);
        (state.external_lex_state).store(mode.external_lex_state, relaxed);
        (state.reserved_word_set_id).store(mode.reserved_word_set_id, relaxed);
        let row = self.unpacked_row(id);
        state.row.store(row.cast_mut(), Ordering::Release);
    }

    fn unpacked_row(&self, state: TSStateId) -> *const u16 {
        if let Some(row) = self.language.full_row(state) {
            return row;
        }
        let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        let size = self.symbol_count;
        if (rows.blocks.last()).is_none_or(|(_, length)| length - rows.used < size) {
            let length = size * (rows.blocks.len() * 16).clamp(16, 256);
            if rows.bytes + length * 2 > MAX_ROW_BYTES {
                return &raw const PACKED;
            }
            let layout = Self::block_layout(length);
            // SAFETY: a language has at least one symbol.
            let block = unsafe { alloc_zeroed(layout) };
            let block = NonNull::new(block.cast()).unwrap_or_else(|| handle_alloc_error(layout));
            rows.blocks.push((block, length));
            rows.used = 0;
            rows.bytes += length * 2;
        }
        let start = rows.used;
        rows.used += size;
        let Some((block, _)) = rows.blocks.last() else {
            return &raw const PACKED;
        };
        // SAFETY: the block has `size` more places from `start` on, which
        // nobody uses.
        let row = unsafe { block.add(start) }.as_ptr();
        self.language.for_each_in_state(state, |symbol, value| {
            if usize::from(symbol) < size {
                // SAFETY: see above.
                unsafe { row.add(usize::from(symbol)).write(value) };
            }
        });
        row
    }

    /// `ts_language_lookup`.
    #[inline]
    pub(crate) fn lookup(&self, state: TSStateId, symbol: TSSymbol) -> u16 {
        // Another thread may have stored another row since, with the same values.
        let row = self.state(state).row.load(Ordering::Acquire);
        if std::ptr::eq(row, &raw const PACKED) {
            return self.language.lookup(state, symbol);
        }
        debug_assert!(usize::from(symbol) < self.symbol_count);
        // SAFETY: a row has a value for each symbol.
        unsafe { row.add(usize::from(symbol)).read() }
    }

    /// `ts_language_table_entry`.
    #[inline]
    pub(crate) fn table_entry(&self, state: TSStateId, symbol: TSSymbol) -> TableEntry {
        if symbol >= SYM_ERROR_REPEAT {
            return TableEntry {
                actions: null(),
                count: 0,
                is_reusable: false,
            };
        }
        self.language.entry_at(self.lookup(state, symbol))
    }

    /// `ts_language_has_actions`.
    #[inline]
    pub(crate) fn has_actions(&self, state: TSStateId, symbol: TSSymbol) -> bool {
        symbol < SYM_ERROR_REPEAT && self.lookup(state, symbol) != 0
    }

    /// `ts_language_has_reduce_action`.
    pub(crate) fn has_reduce_action(&self, state: TSStateId, symbol: TSSymbol) -> bool {
        let actions = self.table_entry(state, symbol).as_slice();
        // SAFETY: every action begins with its kind.
        (actions.first()).is_some_and(|action| unsafe { action.kind } == ACTION_REDUCE)
    }

    /// `ts_language_next_state`.
    pub(crate) fn next_state(&self, state: TSStateId, symbol: TSSymbol) -> TSStateId {
        if symbol < SYM_ERROR_REPEAT && u32::from(symbol) >= self.token_count() {
            return self.lookup(state, symbol);
        }
        let Some(action) = self.table_entry(state, symbol).as_slice().last() else {
            return 0;
        };
        // SAFETY: the kind says that this is a shift.
        unsafe {
            if action.kind != ACTION_SHIFT {
                0
            } else if action.shift.extra {
                state
            } else {
                action.shift.state
            }
        }
    }

    /// `ts_language_next_state` for the symbol of a rule.
    #[inline]
    pub(crate) fn goto_state(&self, state: TSStateId, symbol: TSSymbol) -> TSStateId {
        self.lookup(state, symbol)
    }

    /// `ts_language_lex_mode_for_state`.
    #[inline]
    pub(crate) fn lex_mode(&self, state: TSStateId) -> TSLexerMode {
        if usize::from(state) >= self.state_count {
            return TSLexerMode::default();
        }
        let state = self.state(state);
        TSLexerMode {
            lex_state: state.lex_state.load(Ordering::Relaxed),
            external_lex_state: state.external_lex_state.load(Ordering::Relaxed),
            reserved_word_set_id: state.reserved_word_set_id.load(Ordering::Relaxed),
        }
    }
}

impl Drop for Tables {
    fn drop(&mut self) {
        // SAFETY: `new` made it with the same layout.
        unsafe { dealloc(self.states.as_ptr().cast(), STATES) };
        let rows = self.rows.get_mut().unwrap_or_else(PoisonError::into_inner);
        for (block, length) in rows.blocks.drain(..) {
            // SAFETY: as above.
            unsafe { dealloc(block.as_ptr().cast(), Self::block_layout(length)) };
        }
    }
}
