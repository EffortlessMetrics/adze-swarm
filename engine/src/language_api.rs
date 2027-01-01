//! What callers can ask a language: Tree-sitter's `language.c`.
//!
//! # Safety
//!
//! For every C function here: a language is valid as a whole and stays so, a
//! symbol or state is one of the language where `api.h` does not say what
//! happens otherwise, and other pointers are valid as in C.

use crate::abi::*;
use crate::language::Lang;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null;

unsafe extern "C" {
    fn strncmp(left: *const c_char, right: *const c_char, length: usize) -> c_int;
    fn strlen(text: *const c_char) -> usize;
}

/// `TSSymbolType`.
pub type TSSymbolType = u32;
/// `TSSymbolTypeRegular`.
pub const SYMBOL_TYPE_REGULAR: TSSymbolType = 0;
/// `TSSymbolTypeAnonymous`.
pub const SYMBOL_TYPE_ANONYMOUS: TSSymbolType = 1;
/// `TSSymbolTypeSupertype`.
pub const SYMBOL_TYPE_SUPERTYPE: TSSymbolType = 2;
/// `TSSymbolTypeAuxiliary`.
pub const SYMBOL_TYPE_AUXILIARY: TSSymbolType = 3;

/// A field of the language, without touching the others: see [`TSLanguage`].
macro_rules! field {
    ($language:expr, $name:ident) => {
        // SAFETY: the language is valid, see `Lang`.
        unsafe { (&raw const (*$language).$name).read() }
    };
}

/// `ts_language_symbol_count`.
pub(crate) fn symbol_count(language: Lang) -> u32 {
    language.symbol_count().wrapping_add(language.alias_count())
}

/// `ts_language_symbol_name`. Null for an unknown symbol.
#[inline]
pub(crate) fn symbol_name(language: Lang, symbol: TSSymbol) -> *const c_char {
    match symbol {
        SYM_ERROR => c"ERROR".as_ptr(),
        SYM_ERROR_REPEAT => c"_ERROR".as_ptr(),
        _ if u32::from(symbol) < symbol_count(language) => {
            let names = field!(language.as_ptr(), symbol_names);
            // SAFETY: there is a name for each symbol.
            unsafe { *names.add(usize::from(symbol)) }
        }
        _ => null(),
    }
}

/// The name of a field that the language has.
#[inline]
pub(crate) fn field_name(language: Lang, field: TSFieldId) -> *const c_char {
    let names = field!(language.as_ptr(), field_names);
    // SAFETY: there is a name for each field.
    unsafe { *names.add(usize::from(field)) }
}

/// `ts_language_next_state`, for any symbol and state.
pub(crate) fn next_state(language: Lang, state: TSStateId, symbol: TSSymbol) -> TSStateId {
    let is_known =
        u32::from(symbol) < language.symbol_count() && u32::from(state) < language.state_count();
    if is_known {
        language.next_state(state, symbol)
    } else {
        0
    }
}

/// `ts_language_aliases_for_symbol`: all public symbols that nodes with this
/// symbol can have.
#[allow(dead_code, reason = "for queries")]
pub(crate) fn ts_language_aliases_for_symbol<'a>(
    language: Lang,
    original: TSSymbol,
) -> &'a [TSSymbol] {
    let map = field!(language.as_ptr(), alias_map);
    let public = field!(language.as_ptr(), public_symbol_map);
    // SAFETY: the map has groups of a symbol, a count and so many aliases, in
    // the order of the symbols, and then a zero. The other map has an entry
    // for each symbol.
    unsafe {
        let mut group = map;
        loop {
            let symbol = *group;
            if symbol == 0 || symbol > original {
                break;
            }
            let count = usize::from(*group.add(1));
            if symbol == original {
                return std::slice::from_raw_parts(group.add(2), count);
            }
            group = group.add(2 + count);
        }
        std::slice::from_raw_parts(public.add(usize::from(original)), 1)
    }
}

/// `LookaheadPhase`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Fresh,
    Positioned,
    Done,
}

/// `LookaheadIterator`: all symbols that a state has a use for. Callers of the
/// C functions know it as `TSLookaheadIterator`.
#[derive(Clone, Copy)]
pub struct LookaheadIterator {
    language: *const TSLanguage,
    data: *const u16,
    group_end: *const u16,
    table_value: u16,
    group_count: u16,
    is_small_state: bool,
    phase: Phase,
    /// The actions for a token.
    pub(crate) actions: *const TSParseAction,
    /// How many there are.
    pub(crate) action_count: u16,
    /// The current symbol.
    pub(crate) symbol: TSSymbol,
    /// The next state, for a symbol that is no token.
    pub(crate) next_state: TSStateId,
}

impl LookaheadIterator {
    /// `ts_language_lookaheads`. The state is one of the language.
    pub(crate) fn new(language: Lang, state: TSStateId) -> Self {
        let pointer = language.as_ptr();
        let large = language.large_state_count();
        let is_small_state = u32::from(state) >= large;
        let small_map = field!(pointer, small_parse_table_map);
        let small_table = field!(pointer, small_parse_table);
        let table = field!(pointer, parse_table);
        // SAFETY: the tables have a row for each state.
        let (data, group_end, group_count) = unsafe {
            if is_small_state {
                let row = (u32::from(state) - large) as usize;
                let index = *small_map.add(row);
                let data = small_table.add(index as usize);
                (data, data.add(1), *data)
            } else {
                let row = usize::from(state) * language.symbol_count() as usize;
                (table.add(row), null(), 0)
            }
        };
        Self {
            language: pointer,
            data,
            group_end,
            table_value: 0,
            group_count,
            is_small_state,
            phase: Phase::Fresh,
            actions: null(),
            action_count: 0,
            symbol: u16::MAX,
            next_state: 0,
        }
    }

    fn lang(&self) -> Lang {
        // SAFETY: whoever made the iterator had a valid language.
        unsafe { Lang::new(self.language) }
    }

    /// `ts_lookahead_iterator__next`.
    pub(crate) fn advance(&mut self) -> bool {
        if self.phase == Phase::Done {
            return false;
        }
        let language = self.lang();
        if self.is_small_state {
            // The symbols lie in groups with the same value.
            // SAFETY: the groups of a row lie behind each other, as many as
            // its first word says. Each has its value, the number of symbols,
            // and the symbols.
            unsafe {
                self.data = self.data.add(1);
                if self.data != self.group_end {
                    self.symbol = *self.data;
                    self.phase = Phase::Positioned;
                    return true;
                }
                if self.group_count == 0 {
                    self.phase = Phase::Done;
                    return false;
                }
                self.group_count -= 1;
                self.table_value = *self.data;
                let count = usize::from(*self.data.add(1));
                self.data = self.data.add(2);
                self.group_end = self.data.add(count);
                self.symbol = *self.data;
            }
        } else {
            let mut symbol = match self.phase {
                Phase::Fresh => 0,
                _ => u32::from(self.symbol) + 1,
            };
            let count = language.symbol_count();
            loop {
                if symbol >= count {
                    self.phase = Phase::Done;
                    return false;
                }
                // SAFETY: the row has a value for each symbol.
                self.table_value = unsafe { *self.data.add(symbol as usize) };
                if self.table_value != 0 {
                    break;
                }
                symbol += 1;
            }
            self.symbol = symbol as TSSymbol;
        }
        if u32::from(self.symbol) < language.token_count() {
            let entry = language.entry_at(self.table_value);
            self.action_count = entry.count as u16;
            self.actions = entry.actions;
            self.next_state = 0;
        } else {
            self.action_count = 0;
            self.next_state = self.table_value;
        }
        self.phase = Phase::Positioned;
        true
    }
}

/// A language that the caller of a C function gave.
macro_rules! lang {
    ($language:expr) => {
        // SAFETY: see above.
        unsafe { Lang::new($language) }
    };
}

fn has_supertypes(language: Lang) -> bool {
    language.abi_version() >= LANGUAGE_VERSION_WITH_RESERVED_WORDS
}

/// `ts_language_copy`. Languages are static, so this is the same one.
///
/// # Safety
///
/// None: this does not look at the language.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_copy(language: *const TSLanguage) -> *const TSLanguage {
    language
}

/// `ts_language_delete`. Languages are static, so there is nothing to do.
///
/// # Safety
///
/// None: this does not look at the language.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_delete(_language: *const TSLanguage) {}

/// `ts_language_is_parseable`. Whether the language has a lexer. Not if it is
/// null.
///
/// # Safety
///
/// The language is null or valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_is_parseable(language: *const TSLanguage) -> bool {
    !language.is_null() && field!(language, lex_fn).is_some()
}

/// `ts_language_symbol_count`. How many symbols there are, with aliases.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_symbol_count(language: *const TSLanguage) -> u32 {
    symbol_count(lang!(language))
}

/// `ts_language_state_count`. How many parse states there are.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_state_count(language: *const TSLanguage) -> u32 {
    field!(language, state_count)
}

/// `ts_language_supertypes`. The supertypes, and how many there are. Null
/// before version 15.
///
/// # Safety
///
/// The language is valid. The length can be written.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_supertypes(
    language: *const TSLanguage,
    length: *mut u32,
) -> *const TSSymbol {
    let (symbols, count) = if has_supertypes(lang!(language)) {
        let count = field!(language, supertype_count);
        (field!(language, supertype_symbols), count)
    } else {
        (null(), 0)
    };
    // SAFETY: see above.
    unsafe { length.write(count) };
    symbols
}

/// `ts_language_subtypes`. The symbols that a supertype stands for, and how
/// many there are. Null if the symbol is no supertype.
///
/// # Safety
///
/// The language is valid. The length can be written.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_subtypes(
    language: *const TSLanguage,
    supertype: TSSymbol,
    length: *mut u32,
) -> *const TSSymbol {
    let lang = lang!(language);
    let is_supertype = has_supertypes(lang)
        && u32::from(supertype) < symbol_count(lang)
        && lang.symbol_metadata(supertype).supertype;
    let (symbols, count) = if is_supertype {
        let slices = field!(language, supertype_map_slices);
        // SAFETY: there is a slice for each supertype.
        let slice = unsafe { *slices.add(usize::from(supertype)) };
        let entries = field!(language, supertype_map_entries);
        (entries.wrapping_add(slice.index.into()), slice.length)
    } else {
        (null(), 0)
    };
    // SAFETY: see above.
    unsafe { length.write(count.into()) };
    symbols
}

/// `ts_language_abi_version`. The version of the format of the tables.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_abi_version(language: *const TSLanguage) -> u32 {
    field!(language, abi_version)
}

/// `ts_language_metadata`. Null before version 15.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_metadata(
    language: *const TSLanguage,
) -> *const TSLanguageMetadata {
    if has_supertypes(lang!(language)) {
        // SAFETY: a language of this version has the field.
        unsafe { &raw const (*language).metadata }
    } else {
        null()
    }
}

/// `ts_language_name`. Null before version 15.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_name(language: *const TSLanguage) -> *const c_char {
    if has_supertypes(lang!(language)) {
        field!(language, name)
    } else {
        null()
    }
}

/// `ts_language_field_count`. How many fields there are.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_field_count(language: *const TSLanguage) -> u32 {
    field!(language, field_count)
}

/// `ts_language_symbol_name`. The name of a symbol. Null for an unknown one.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_symbol_name(
    language: *const TSLanguage,
    symbol: TSSymbol,
) -> *const c_char {
    symbol_name(lang!(language), symbol)
}

/// `ts_language_symbol_for_name`. The symbol with a name. Zero if there is
/// none.
///
/// # Safety
///
/// The language is valid. The name has at least this length, or ends with a
/// zero.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_symbol_for_name(
    language: *const TSLanguage,
    name: *const c_char,
    length: u32,
    is_named: bool,
) -> TSSymbol {
    let lang = lang!(language);
    let length = length as usize;
    // SAFETY: the texts end with a zero or after `length` bytes.
    let is_name = |text| unsafe { strncmp(text, name, length) == 0 && strlen(text) == length };
    if is_named && is_name(c"ERROR".as_ptr()) {
        return SYM_ERROR;
    }
    for symbol in 0..symbol_count(lang) as TSSymbol {
        let metadata = lang.symbol_metadata(symbol);
        if metadata.named == is_named
            && (metadata.visible || metadata.supertype)
            && is_name(symbol_name(lang, symbol))
        {
            return lang.public_symbol(symbol);
        }
    }
    0
}

/// `ts_language_symbol_type`. What kind of symbol this is.
///
/// # Safety
///
/// The language is valid. The symbol is one of the language, or the one for an
/// error.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_symbol_type(
    language: *const TSLanguage,
    symbol: TSSymbol,
) -> TSSymbolType {
    let metadata = lang!(language).symbol_metadata(symbol);
    match (metadata.visible, metadata.named, metadata.supertype) {
        (true, true, _) => SYMBOL_TYPE_REGULAR,
        (true, false, _) => SYMBOL_TYPE_ANONYMOUS,
        (false, _, true) => SYMBOL_TYPE_SUPERTYPE,
        (false, _, false) => SYMBOL_TYPE_AUXILIARY,
    }
}

/// `ts_language_field_name_for_id`. The name of a field. Null for an unknown
/// one.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_field_name_for_id(
    language: *const TSLanguage,
    field: TSFieldId,
) -> *const c_char {
    let language = lang!(language);
    let count = language.field_count();
    if count > 0 && u32::from(field) <= count {
        field_name(language, field)
    } else {
        null()
    }
}

/// `ts_language_field_id_for_name`. The field with a name. Zero if there is
/// none.
///
/// # Safety
///
/// The language is valid. The name has at least this length, or ends with a
/// zero.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_field_id_for_name(
    language: *const TSLanguage,
    name: *const c_char,
    length: u32,
) -> TSFieldId {
    let language = lang!(language);
    for field in 1..=language.field_count() as TSFieldId {
        let other = field_name(language, field);
        // SAFETY: the texts end with a zero or after `length` bytes.
        let (order, has_length) = unsafe {
            let order = strncmp(name, other, length as usize);
            (order, strlen(other) == length as usize)
        };
        match order {
            0 if has_length => return field,
            // The names are in order. C takes only this value as a sign that
            // the rest is greater.
            -1 => return 0,
            _ => {}
        }
    }
    0
}

/// `ts_language_next_state`. The state behind a symbol. Zero for an unknown
/// symbol or state.
///
/// # Safety
///
/// The language is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_next_state(
    language: *const TSLanguage,
    state: TSStateId,
    symbol: TSSymbol,
) -> TSStateId {
    next_state(lang!(language), state, symbol)
}

/// `ts_lookahead_iterator_new`. An iterator over the symbols that a state has a
/// use for. Null for an unknown state.
///
/// # Safety
///
/// The language is valid. It stays so for as long as the iterator is in use.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_new(
    language: *const TSLanguage,
    state: TSStateId,
) -> *mut LookaheadIterator {
    let language = lang!(language);
    if u32::from(state) >= language.state_count() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(LookaheadIterator::new(language, state)))
}

/// `ts_lookahead_iterator_delete`. Null does nothing.
///
/// # Safety
///
/// The iterator is null, or from `ts_lookahead_iterator_new` and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_delete(iterator: *mut LookaheadIterator) {
    if !iterator.is_null() {
        // SAFETY: `ts_lookahead_iterator_new` made it.
        drop(unsafe { Box::from_raw(iterator) });
    }
}

/// `ts_lookahead_iterator_reset_state`. Begin again with a state. False for an
/// unknown one.
///
/// # Safety
///
/// The iterator is from `ts_lookahead_iterator_new` and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_reset_state(
    iterator: *mut LookaheadIterator,
    state: TSStateId,
) -> bool {
    // SAFETY: see above.
    unsafe { ts_lookahead_iterator_reset(iterator, (*iterator).language, state) }
}

/// `ts_lookahead_iterator_reset`. Begin again with a language and a state.
/// False for an unknown one.
///
/// # Safety
///
/// The iterator is from `ts_lookahead_iterator_new` and not deleted. The
/// language is valid, and stays so for as long as the iterator is in use.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_reset(
    iterator: *mut LookaheadIterator,
    language: *const TSLanguage,
    state: TSStateId,
) -> bool {
    let language = lang!(language);
    if u32::from(state) >= language.state_count() {
        return false;
    }
    // SAFETY: see above.
    unsafe { iterator.write(LookaheadIterator::new(language, state)) };
    true
}

/// `ts_lookahead_iterator_language`. The language of the iterator.
///
/// # Safety
///
/// The iterator is from `ts_lookahead_iterator_new` and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_language(
    iterator: *const LookaheadIterator,
) -> *const TSLanguage {
    // SAFETY: see above.
    unsafe { (*iterator).language }
}

/// `ts_lookahead_iterator_next`. Go to the next symbol. False if there is none.
///
/// # Safety
///
/// The iterator is from `ts_lookahead_iterator_new` and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_next(iterator: *mut LookaheadIterator) -> bool {
    // SAFETY: see above.
    unsafe { &mut *iterator }.advance()
}

/// `ts_lookahead_iterator_current_symbol`. The current symbol.
///
/// # Safety
///
/// The iterator is from `ts_lookahead_iterator_new` and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_current_symbol(
    iterator: *const LookaheadIterator,
) -> TSSymbol {
    // SAFETY: see above.
    unsafe { (*iterator).symbol }
}

/// `ts_lookahead_iterator_current_symbol_name`. The name of the current symbol.
/// Null if there is none.
///
/// # Safety
///
/// The iterator is from `ts_lookahead_iterator_new` and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_lookahead_iterator_current_symbol_name(
    iterator: *const LookaheadIterator,
) -> *const c_char {
    // SAFETY: see above.
    let iterator = unsafe { &*iterator };
    if iterator.phase == Phase::Positioned {
        symbol_name(iterator.lang(), iterator.symbol)
    } else {
        null()
    }
}

// A C library that is built without support for WebAssembly has just these two
// functions for it, besides those of the parser.

/// `ts_language_is_wasm`: always false.
///
/// # Safety
///
/// None: this does not look at the language.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_language_is_wasm(_language: *const TSLanguage) -> bool {
    false
}

/// `ts_wasm_store_delete`: does nothing.
///
/// # Safety
///
/// None: this does not look at the store.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_wasm_store_delete(_store: *mut c_void) {}
