//! Names of the query, and what the analysis needs from the language.

use super::Slice;
use crate::abi::*;
use crate::language::Lang;
use std::cmp::Ordering;
use std::ffi::CStr;

/// `SymbolTable`: names with ids.
#[derive(Clone, Default)]
pub(super) struct SymbolTable {
    /// The names, each with a zero behind it.
    characters: Vec<u8>,
    slices: Vec<Slice>,
}

impl SymbolTable {
    pub fn len(&self) -> u32 {
        self.slices.len() as u32
    }

    /// `symbol_table_name_for_id`.
    pub fn name(&self, id: u32) -> Option<&[u8]> {
        let slice = self.slices.get(id as usize)?;
        let start = slice.offset as usize;
        self.characters.get(start..start + slice.length as usize)
    }

    /// `symbol_table_id_for_name`. Tree-sitter compares up to the first zero.
    pub fn id(&self, name: &[u8]) -> Option<u16> {
        fn until_zero(text: &[u8]) -> &[u8] {
            text.split(|byte| *byte == 0).next().unwrap_or_default()
        }
        let is_same = |slice: &Slice| {
            let start = slice.offset as usize;
            slice.length as usize == name.len()
                && (self.characters.get(start..start + name.len()))
                    .is_some_and(|own| until_zero(own) == until_zero(name))
        };
        self.slices.iter().position(is_same).map(|id| id as u16)
    }

    /// `symbol_table_insert_name`.
    pub fn insert(&mut self, name: &[u8]) -> u16 {
        if let Some(id) = self.id(name) {
            return id;
        }
        let slice = Slice {
            offset: self.characters.len() as u32,
            length: name.len() as u32,
        };
        self.characters.extend_from_slice(name);
        self.characters.push(0);
        self.slices.push(slice);
        (self.slices.len() - 1) as u16
    }
}

macro_rules! field {
    ($lang:ident . $name:ident) => {
        // SAFETY: the language is valid, see `Lang`. A read of one field does
        // not touch those that an older language lacks.
        unsafe { (&raw const (*$lang.as_ptr()).$name).read() }
    };
}

macro_rules! at {
    ($pointer:expr, $index:expr) => {{
        let (table, index): (*const _, usize) = ($pointer, $index);
        // SAFETY: the table is valid and long enough, see `Lang`.
        unsafe { table.add(index).read() }
    }};
}

/// `ts_language_symbol_count`.
pub(super) fn symbol_count(lang: Lang) -> u32 {
    lang.symbol_count() + lang.alias_count()
}

/// # Safety
///
/// The pointer leads to text with a zero at the end that lives as long as the
/// language.
unsafe fn text<'a>(pointer: *const std::ffi::c_char) -> &'a [u8] {
    if pointer.is_null() {
        return &[];
    }
    // SAFETY: see above.
    unsafe { CStr::from_ptr(pointer) }.to_bytes()
}

/// `ts_language_symbol_for_name`. Zero if there is none.
pub(super) fn symbol_for_name(lang: Lang, name: &[u8], is_named: bool) -> TSSymbol {
    if is_named && name == b"ERROR" {
        return SYM_ERROR;
    }
    let names = field!(lang.symbol_names);
    (0..symbol_count(lang) as u16)
        .find(|symbol| {
            let metadata = lang.symbol_metadata(*symbol);
            let symbol_name = at!(names, usize::from(*symbol));
            (metadata.visible || metadata.supertype)
                && metadata.named == is_named
                // SAFETY: each symbol has a name.
                && unsafe { text(symbol_name) } == name
        })
        .map_or(0, |symbol| lang.public_symbol(symbol))
}

/// `ts_language_field_id_for_name`. Zero if there is none.
pub(super) fn field_for_name(lang: Lang, name: &[u8]) -> TSFieldId {
    let names = field!(lang.field_names);
    (1..=lang.field_count() as u16)
        .find(|field| {
            let field_name = at!(names, usize::from(*field));
            // SAFETY: each field has a name.
            unsafe { text(field_name) == name }
        })
        .unwrap_or(0)
}

/// `ts_language_subtypes`.
pub(super) fn subtypes<'a>(lang: Lang, supertype: TSSymbol) -> &'a [TSSymbol] {
    if lang.abi_version() < LANGUAGE_VERSION_WITH_RESERVED_WORDS
        || u32::from(supertype) >= symbol_count(lang)
        || !lang.symbol_metadata(supertype).supertype
    {
        return &[];
    }
    let slice = at!(field!(lang.supertype_map_slices), usize::from(supertype));
    if slice.length == 0 {
        return &[];
    }
    let start = field!(lang.supertype_map_entries).wrapping_add(usize::from(slice.index));
    // SAFETY: the slice is inside the map, see `Lang`.
    unsafe { std::slice::from_raw_parts(start, usize::from(slice.length)) }
}

/// For each symbol of the grammar, call `each` with the symbols that its nodes
/// can have in the tree, as `ts_language_aliases_for_symbol` does.
pub(super) fn for_each_alias(lang: Lang, mut each: impl FnMut(TSSymbol, TSSymbol)) {
    let map = field!(lang.alias_map);
    let mut index = 0;
    let mut mapped = at!(map, 0);
    for symbol in 0..lang.symbol_count() as u16 {
        // The map is sorted by symbol.
        while mapped != 0 && mapped < symbol {
            index += 2 + usize::from(at!(map, index + 1));
            mapped = at!(map, index);
        }
        if mapped == symbol && symbol != 0 {
            for place in 0..usize::from(at!(map, index + 1)) {
                each(symbol, at!(map, index + 2 + place));
            }
        } else {
            each(symbol, lang.public_symbol(symbol));
        }
    }
}

/// What a state does with a symbol.
#[derive(Clone, Copy)]
pub(super) enum Lookahead<'a> {
    /// For a token.
    Actions(&'a [TSParseAction]),
    /// For any other symbol.
    Next(TSStateId),
}

/// The loop over `ts_language_lookaheads`.
pub(super) fn for_each_lookahead(
    lang: Lang,
    state: TSStateId,
    mut each: impl FnMut(TSSymbol, Lookahead<'_>),
) {
    let tokens = lang.token_count();
    let mut last = (0, Lookahead::Actions(&[]));
    lang.for_each_in_state(state, |symbol, value| {
        // Symbols with the same value follow each other, and a value never
        // stands for both kinds of symbol at once.
        if u32::from(symbol) >= tokens {
            each(symbol, Lookahead::Next(value));
            return;
        }
        if last.0 != value {
            last = (value, Lookahead::Actions(lang.entry_at(value).as_slice()));
        }
        each(symbol, last.1);
    });
}

/// `array_search_sorted_with`: the place of an item, or `Err` with the place
/// where it belongs.
pub(super) fn search_sorted<T>(
    items: &[T],
    mut compare: impl FnMut(&T) -> Ordering,
) -> Result<usize, usize> {
    let mut size = items.len();
    let mut index = 0;
    while size > 1 {
        let half = size / 2;
        if (items.get(index + half)).is_some_and(|item| compare(item) != Ordering::Greater) {
            index += half;
        }
        size -= half;
    }
    let Some(item) = items.get(index) else {
        return Err(0);
    };
    match compare(item) {
        Ordering::Equal => Ok(index),
        Ordering::Less => Err(index + 1),
        Ordering::Greater => Err(index),
    }
}

/// `array_insert_sorted_by`.
pub(super) fn insert_sorted<T: Ord + Copy>(items: &mut Vec<T>, item: T) {
    if let Err(index) = search_sorted(items, |other| other.cmp(&item)) {
        items.insert(index, item);
    }
}
