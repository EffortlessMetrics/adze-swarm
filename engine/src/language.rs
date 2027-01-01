//! Reads the tables of a [`TSLanguage`].
//!
//! [`Lang`] is a cheap copy of the pointer with a method for each inline
//! function of Tree-sitter's `language.h`.

use crate::abi::*;
use std::ptr::null;

/// A language that a caller handed in.
///
/// Whoever makes one vouches for the language, see [`Lang::new`]. The methods
/// that read its tables rely on that, and on indexes being in the range that the
/// language gives. So they are for the engine alone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Lang(*const TSLanguage);

/// `TableEntry`: the actions of one cell.
#[derive(Clone, Copy)]
pub(crate) struct TableEntry {
    /// The actions, `count` of them.
    pub(crate) actions: *const TSParseAction,
    /// How many there are.
    pub(crate) count: u32,
    /// Whether a token that was read for another state can be used here.
    pub(crate) is_reusable: bool,
}

impl TableEntry {
    /// The actions as a slice.
    #[must_use]
    pub(crate) fn as_slice<'a>(self) -> &'a [TSParseAction] {
        if self.count == 0 {
            return &[];
        }
        // SAFETY: the language has `count` actions here, and it outlives
        // every use of its tables, see `Lang`.
        unsafe { std::slice::from_raw_parts(self.actions, self.count as usize) }
    }
}

macro_rules! field {
    ($self:ident . $($name:ident).+) => {
        // SAFETY: the language is valid, see `Lang`. A read of one field does
        // not touch those that an older language lacks.
        unsafe { (&raw const (*$self.0).$($name).+).read() }
    };
}

macro_rules! at {
    ($pointer:expr, $index:expr) => {{
        let (pointer, index) = ($pointer, $index);
        // SAFETY: the table is valid and long enough, see `Lang`.
        unsafe { pointer.add(index).read() }
    }};
}

impl Lang {
    /// Trust a language that came as a pointer.
    ///
    /// # Safety
    ///
    /// The pointer leads to a whole language, as Tree-sitter's or Adze's
    /// generator writes one, with its own lexers and its own scanner. All of it
    /// stays as it is for as long as the value, a copy of it, or anything made
    /// with it, such as a tree or the name of a symbol, is in use. For most
    /// programs, that is a language in a `static`.
    #[must_use]
    pub const unsafe fn new(language: *const TSLanguage) -> Self {
        Self(language)
    }

    /// The pointer that the caller handed in.
    #[must_use]
    pub const fn as_ptr(self) -> *const TSLanguage {
        self.0
    }

    /// `abi_version`.
    #[must_use]
    pub(crate) fn abi_version(self) -> u32 {
        field!(self.abi_version)
    }

    /// Number of symbols, aliases left out.
    #[must_use]
    pub fn symbol_count(self) -> u32 {
        field!(self.symbol_count)
    }

    /// Number of symbols that are only aliases.
    #[must_use]
    pub fn alias_count(self) -> u32 {
        field!(self.alias_count)
    }

    /// Number of tokens. They are the first symbols.
    #[must_use]
    pub fn token_count(self) -> u32 {
        field!(self.token_count)
    }

    /// Number of tokens of the external scanner.
    #[must_use]
    pub(crate) fn external_token_count(self) -> u32 {
        field!(self.external_token_count)
    }

    /// Number of states.
    #[must_use]
    pub(crate) fn state_count(self) -> u32 {
        field!(self.state_count)
    }

    /// Number of states with a full row.
    #[must_use]
    pub(crate) fn large_state_count(self) -> u32 {
        field!(self.large_state_count)
    }

    /// Number of field names. Their ids begin with 1.
    #[must_use]
    pub fn field_count(self) -> u32 {
        field!(self.field_count)
    }

    /// The function that reads a token.
    #[must_use]
    pub(crate) fn lex_fn(self) -> Option<LexFn> {
        field!(self.lex_fn)
    }

    /// The function that reads a keyword.
    #[must_use]
    pub(crate) fn keyword_lex_fn(self) -> Option<LexFn> {
        field!(self.keyword_lex_fn)
    }

    /// The token that keywords are read as first.
    #[must_use]
    pub(crate) fn keyword_capture_token(self) -> TSSymbol {
        field!(self.keyword_capture_token)
    }

    /// The external scanner.
    #[must_use]
    pub(crate) fn external_scanner(self) -> ExternalScanner {
        field!(self.external_scanner)
    }

    /// `ts_language_lookup`: an action index for a token, or the next state.
    #[must_use]
    pub(crate) fn lookup(self, state: TSStateId, symbol: TSSymbol) -> u16 {
        let large = self.large_state_count();
        let state = u32::from(state);
        if state < large {
            let index = state as usize * self.symbol_count() as usize + usize::from(symbol);
            return at!(field!(self.parse_table), index);
        }
        let mut data = self.small_row(state - large);
        let groups = at!(data, 0);
        data = data.wrapping_add(1);
        for _ in 0..groups {
            let (value, count) = (at!(data, 0), usize::from(at!(data, 1)));
            data = data.wrapping_add(2);
            for index in 0..count {
                if at!(data, index) == symbol {
                    return value;
                }
            }
            data = data.wrapping_add(count);
        }
        0
    }

    /// The values for all symbols, if the language has them in one piece.
    pub(crate) fn full_row(self, state: TSStateId) -> Option<*const u16> {
        let start = usize::from(state) * self.symbol_count() as usize;
        (u32::from(state) < self.large_state_count())
            .then(|| field!(self.parse_table).wrapping_add(start))
    }

    /// The number of productions.
    pub(crate) fn production_count(self) -> u16 {
        field!(self.production_id_count) as u16
    }

    /// Whether any child of a production has an alias.
    pub(crate) fn has_aliases(self, production: u16) -> bool {
        let sequence = self.alias_sequence(production);
        let length = usize::from(field!(self.max_alias_sequence_length));
        !sequence.is_null() && (0..length).any(|index| at!(sequence, index) != 0)
    }

    fn small_row(self, index: u32) -> *const u16 {
        let start = at!(field!(self.small_parse_table_map), index as usize);
        field!(self.small_parse_table).wrapping_add(start as usize)
    }

    /// Call `each` with every symbol that has a value in this state, in the
    /// order of `ts_lookahead_iterator__next`.
    pub(crate) fn for_each_in_state(self, state: TSStateId, mut each: impl FnMut(TSSymbol, u16)) {
        let large = self.large_state_count();
        let state = u32::from(state);
        if state < large {
            let symbols = self.symbol_count();
            let row = state as usize * symbols as usize;
            for symbol in 0..symbols {
                let value = at!(field!(self.parse_table), row + symbol as usize);
                if value != 0 {
                    each(symbol as TSSymbol, value);
                }
            }
            return;
        }
        let mut data = self.small_row(state - large);
        let groups = at!(data, 0);
        data = data.wrapping_add(1);
        for _ in 0..groups {
            let (value, count) = (at!(data, 0), usize::from(at!(data, 1)));
            data = data.wrapping_add(2);
            for index in 0..count {
                each(at!(data, index), value);
            }
            data = data.wrapping_add(count);
        }
    }

    /// The actions behind a value of [`Self::lookup`] for a token.
    #[must_use]
    pub(crate) fn entry_at(self, index: u16) -> TableEntry {
        let entry = field!(self.parse_actions).wrapping_add(usize::from(index));
        // SAFETY: the index comes from the tables of the language. An entry
        // begins with its header, and its actions follow.
        let header = unsafe { (*entry).entry };
        TableEntry {
            actions: entry.wrapping_add(1).cast(),
            count: header.count.into(),
            is_reusable: header.reusable,
        }
    }

    /// `ts_language_table_entry`.
    #[must_use]
    pub(crate) fn table_entry(self, state: TSStateId, symbol: TSSymbol) -> TableEntry {
        if symbol == SYM_ERROR || symbol == SYM_ERROR_REPEAT {
            return TableEntry {
                actions: null(),
                count: 0,
                is_reusable: false,
            };
        }
        self.entry_at(self.lookup(state, symbol))
    }

    /// `ts_language_next_state`.
    #[must_use]
    pub(crate) fn next_state(self, state: TSStateId, symbol: TSSymbol) -> TSStateId {
        if symbol == SYM_ERROR || symbol == SYM_ERROR_REPEAT {
            return 0;
        }
        if u32::from(symbol) >= self.token_count() {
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

    /// `ts_language_lex_mode_for_state`.
    #[must_use]
    pub(crate) fn lex_mode(self, state: TSStateId) -> TSLexerMode {
        let modes = field!(self.lex_modes);
        if self.abi_version() < LANGUAGE_VERSION_WITH_RESERVED_WORDS {
            let mode = at!(modes.cast::<TSLexMode>(), usize::from(state));
            return TSLexerMode {
                lex_state: mode.lex_state,
                external_lex_state: mode.external_lex_state,
                reserved_word_set_id: 0,
            };
        }
        at!(modes.cast::<TSLexerMode>(), usize::from(state))
    }

    /// `ts_language_is_reserved_word`.
    #[must_use]
    pub(crate) fn is_reserved_word(self, state: TSStateId, symbol: TSSymbol) -> bool {
        let set = usize::from(self.lex_mode(state).reserved_word_set_id);
        if set == 0 {
            return false;
        }
        let size = usize::from(field!(self.max_reserved_word_set_size));
        let words = field!(self.reserved_words);
        (set * size..(set + 1) * size)
            .map(|index| at!(words, index))
            .take_while(|word| *word != 0)
            .any(|word| word == symbol)
    }

    /// `ts_language_symbol_metadata`. A symbol that the language does not have is
    /// hidden.
    #[must_use]
    pub fn metadata(self, symbol: TSSymbol) -> TSSymbolMetadata {
        let count = self.symbol_count().saturating_add(self.alias_count());
        let is_known = symbol == SYM_ERROR || u32::from(symbol) < count;
        self.symbol_metadata(if is_known { symbol } else { SYM_ERROR_REPEAT })
    }

    /// `ts_language_symbol_metadata`.
    #[inline]
    #[must_use]
    pub(crate) fn symbol_metadata(self, symbol: TSSymbol) -> TSSymbolMetadata {
        let named = |visible| TSSymbolMetadata {
            visible,
            named: visible,
            supertype: false,
        };
        match symbol {
            SYM_ERROR => named(true),
            SYM_ERROR_REPEAT => named(false),
            _ => at!(field!(self.symbol_metadata), usize::from(symbol)),
        }
    }

    /// `ts_language_public_symbol`.
    #[must_use]
    pub(crate) fn public_symbol(self, symbol: TSSymbol) -> TSSymbol {
        if symbol == SYM_ERROR {
            return symbol;
        }
        at!(field!(self.public_symbol_map), usize::from(symbol))
    }

    /// `ts_language_alias_sequence`. Null if the production has none.
    #[inline]
    #[must_use]
    pub(crate) fn alias_sequence(self, production: u16) -> *const TSSymbol {
        if production == 0 {
            return null();
        }
        let length = usize::from(field!(self.max_alias_sequence_length));
        field!(self.alias_sequences).wrapping_add(usize::from(production) * length)
    }

    /// The same as a slice, which is empty if there are no aliases.
    #[inline]
    #[must_use]
    pub(crate) fn alias_row<'a>(self, production: u16) -> &'a [TSSymbol] {
        let sequence = self.alias_sequence(production);
        if sequence.is_null() {
            return &[];
        }
        let length = usize::from(field!(self.max_alias_sequence_length));
        // SAFETY: the table has a row of this length for each production.
        unsafe { std::slice::from_raw_parts(sequence, length) }
    }

    /// `ts_language_alias_at`. An extra at the end of a node can have the index
    /// after the last one.
    #[inline]
    #[must_use]
    pub(crate) fn alias_at(self, production: u16, child: u32) -> TSSymbol {
        let sequence = self.alias_sequence(production);
        if sequence.is_null() || child >= u32::from(field!(self.max_alias_sequence_length)) {
            return 0;
        }
        at!(sequence, child as usize)
    }

    /// `ts_language_field_map`.
    #[must_use]
    pub(crate) fn field_map<'a>(self, production: u16) -> &'a [TSFieldMapEntry] {
        if self.field_count() == 0 {
            return &[];
        }
        let slice = at!(field!(self.field_map_slices), usize::from(production));
        let start = field!(self.field_map_entries).wrapping_add(usize::from(slice.index));
        if slice.length == 0 {
            return &[];
        }
        // SAFETY: the slice is inside the map, see `Lang`.
        unsafe { std::slice::from_raw_parts(start, usize::from(slice.length)) }
    }

    /// `ts_language_enabled_external_tokens`: one flag for each external token.
    /// Null if the scanner has nothing to read.
    #[inline]
    #[must_use]
    pub(crate) fn enabled_external_tokens(self, external_lex_state: u16) -> *const bool {
        if external_lex_state == 0 {
            return null();
        }
        let row = self.external_token_count() as usize * usize::from(external_lex_state);
        field!(self.external_scanner.states).wrapping_add(row)
    }

    /// `ts_language_state_is_primary`.
    #[must_use]
    pub(crate) fn state_is_primary(self, state: TSStateId) -> bool {
        self.abi_version() < LANGUAGE_VERSION_WITH_PRIMARY_STATES
            || at!(field!(self.primary_state_ids), usize::from(state)) == state
    }
}
