//! The types of Tree-sitter's C interface, `api.h` and `parser.h`.

#![allow(
    non_snake_case,
    missing_docs,
    reason = "the names are those of the C headers, which document them"
)]

use crate::tree::Edits;
use std::ffi::{c_char, c_int, c_void};

pub type TSSymbol = u16;
pub type TSStateId = u16;
pub type TSFieldId = u16;

/// `ts_builtin_sym_error`.
pub const SYM_ERROR: TSSymbol = u16::MAX;
/// `ts_builtin_sym_error_repeat`.
pub const SYM_ERROR_REPEAT: TSSymbol = SYM_ERROR - 1;
/// `ts_builtin_sym_end`.
pub const SYM_END: TSSymbol = 0;
pub const TREE_SITTER_LANGUAGE_VERSION: u32 = 15;
pub const TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION: u32 = 13;
pub const LANGUAGE_VERSION_WITH_RESERVED_WORDS: u32 = 15;
pub const LANGUAGE_VERSION_WITH_PRIMARY_STATES: u32 = 14;
pub const TREE_SITTER_SERIALIZATION_BUFFER_SIZE: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TSPoint {
    pub row: u32,
    pub column: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TSRange {
    pub start_point: TSPoint,
    pub end_point: TSPoint,
    pub start_byte: u32,
    pub end_byte: u32,
}

pub type TSDecodeFunction = unsafe extern "C" fn(*const u8, u32, *mut i32) -> u32;
pub type TSReadFunction =
    unsafe extern "C" fn(*mut c_void, u32, TSPoint, *mut u32) -> *const c_char;

/// `TSInputEncoding`.
pub type TSInputEncoding = u32;
pub const ENCODING_UTF8: TSInputEncoding = 0;
pub const ENCODING_UTF16LE: TSInputEncoding = 1;
pub const ENCODING_UTF16BE: TSInputEncoding = 2;
pub const ENCODING_CUSTOM: TSInputEncoding = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSInput {
    pub payload: *mut c_void,
    pub read: Option<TSReadFunction>,
    pub encoding: TSInputEncoding,
    pub decode: Option<TSDecodeFunction>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSParseState {
    pub payload: *mut c_void,
    pub current_byte_offset: u32,
    pub has_error: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSParseOptions {
    pub payload: *mut c_void,
    pub progress_callback: Option<unsafe extern "C" fn(*mut TSParseState) -> bool>,
}

/// `TSLogType`.
pub type TSLogType = u32;
pub const LOG_PARSE: TSLogType = 0;
pub const LOG_LEX: TSLogType = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSLogger {
    pub payload: *mut c_void,
    pub log: Option<unsafe extern "C" fn(*mut c_void, TSLogType, *const c_char)>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TSInputEdit {
    pub start_byte: u32,
    pub old_end_byte: u32,
    pub new_end_byte: u32,
    pub start_point: TSPoint,
    pub old_end_point: TSPoint,
    pub new_end_point: TSPoint,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSNode {
    pub context: [u32; 4],
    pub id: *const c_void,
    pub tree: *const TSTree,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSTreeCursor {
    pub tree: *const c_void,
    pub id: *const c_void,
    pub context: [u32; 3],
}

/// `TSTree`. A caller sees only the pointer.
pub struct TSTree {
    /// The root. The tree owns one reference to it.
    pub(crate) root: crate::subtree::Subtree,
    pub(crate) language: *const TSLanguage,
    pub(crate) included_ranges: Vec<TSRange>,
    /// Where the text is another one than that of the parse, in order. A node
    /// can depend on a place that is not in its [`lookahead_bytes`], which
    /// decide where [`ts_tree_edit`] marks nodes.
    ///
    /// [`lookahead_bytes`]: crate::subtree::Subtree::lookahead_bytes
    /// [`ts_tree_edit`]: crate::tree::ts_tree_edit
    pub(crate) edits: Edits,
    /// Where the nodes of this tree live.
    pub(crate) arena: crate::arena::SharedArena,
    /// Whether this is the tree of a parse from the start without a stop. The
    /// default way to parse after an edit uses no others.
    pub(crate) is_from_start: bool,
    /// Whether the parser used the exact way, see
    /// [`TSParser::set_exact_reuse`](crate::parser::TSParser::set_exact_reuse).
    pub(crate) is_exact: bool,
}

impl TSTree {
    /// Whether the default way can use this as an old tree. The exact way does
    /// not look at what the scanner saves.
    pub(crate) fn is_useful(&self) -> bool {
        self.is_from_start && !self.is_exact
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TSLanguageMetadata {
    pub major_version: u8,
    pub minor_version: u8,
    pub patch_version: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TSFieldMapEntry {
    pub field_id: TSFieldId,
    pub child_index: u8,
    pub inherited: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TSMapSlice {
    pub index: u16,
    pub length: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TSSymbolMetadata {
    pub visible: bool,
    pub named: bool,
    pub supertype: bool,
}

#[repr(C)]
pub struct TSLexer {
    pub lookahead: i32,
    pub result_symbol: TSSymbol,
    pub advance: unsafe extern "C" fn(*mut TSLexer, bool),
    pub mark_end: unsafe extern "C" fn(*mut TSLexer),
    pub get_column: unsafe extern "C" fn(*mut TSLexer) -> u32,
    pub is_at_included_range_start: unsafe extern "C" fn(*const TSLexer) -> bool,
    pub eof: unsafe extern "C" fn(*const TSLexer) -> bool,
    /// `void (*log)(const TSLexer *, const char *, ...)`. Rust cannot define a
    /// function with variable arguments, so this is only a pointer.
    pub log: *const c_void,
}

pub const ACTION_SHIFT: u8 = 0;
pub const ACTION_REDUCE: u8 = 1;
pub const ACTION_ACCEPT: u8 = 2;
pub const ACTION_RECOVER: u8 = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ShiftAction {
    pub kind: u8,
    pub state: TSStateId,
    pub extra: bool,
    pub repetition: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ReduceAction {
    pub kind: u8,
    pub child_count: u8,
    pub symbol: TSSymbol,
    pub dynamic_precedence: i16,
    pub production_id: u16,
}

/// `TSParseAction`. The first byte tells which one it is.
#[repr(C)]
#[derive(Clone, Copy)]
pub union TSParseAction {
    pub shift: ShiftAction,
    pub reduce: ReduceAction,
    pub kind: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EntryHeader {
    pub count: u8,
    pub reusable: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union TSParseActionEntry {
    pub action: TSParseAction,
    pub entry: EntryHeader,
}

/// `TSLexMode`, for languages before version 15.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TSLexMode {
    pub lex_state: u16,
    pub external_lex_state: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TSLexerMode {
    pub lex_state: u16,
    pub external_lex_state: u16,
    pub reserved_word_set_id: u16,
}

pub type LexFn = unsafe extern "C" fn(*mut TSLexer, TSStateId) -> bool;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ExternalScanner {
    pub states: *const bool,
    pub symbol_map: *const TSSymbol,
    pub create: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    pub scan: Option<unsafe extern "C" fn(*mut c_void, *mut TSLexer, *const bool) -> bool>,
    pub serialize: Option<unsafe extern "C" fn(*mut c_void, *mut c_char) -> u32>,
    pub deserialize: Option<unsafe extern "C" fn(*mut c_void, *const c_char, u32)>,
}

/// `TSLanguage`. A language of version 14 ends after `primary_state_ids`, so
/// never make a reference to the whole of it: read single fields.
#[repr(C)]
pub struct TSLanguage {
    pub abi_version: u32,
    pub symbol_count: u32,
    pub alias_count: u32,
    pub token_count: u32,
    pub external_token_count: u32,
    pub state_count: u32,
    pub large_state_count: u32,
    pub production_id_count: u32,
    pub field_count: u32,
    pub max_alias_sequence_length: u16,
    pub parse_table: *const u16,
    pub small_parse_table: *const u16,
    pub small_parse_table_map: *const u32,
    pub parse_actions: *const TSParseActionEntry,
    pub symbol_names: *const *const c_char,
    pub field_names: *const *const c_char,
    pub field_map_slices: *const TSMapSlice,
    pub field_map_entries: *const TSFieldMapEntry,
    pub symbol_metadata: *const TSSymbolMetadata,
    pub public_symbol_map: *const TSSymbol,
    pub alias_map: *const u16,
    pub alias_sequences: *const TSSymbol,
    pub lex_modes: *const c_void,
    pub lex_fn: Option<LexFn>,
    pub keyword_lex_fn: Option<LexFn>,
    pub keyword_capture_token: TSSymbol,
    pub external_scanner: ExternalScanner,
    pub primary_state_ids: *const TSStateId,
    pub name: *const c_char,
    pub reserved_words: *const TSSymbol,
    pub max_reserved_word_set_size: u16,
    pub supertype_count: u32,
    pub supertype_symbols: *const TSSymbol,
    pub supertype_map_slices: *const TSMapSlice,
    pub supertype_map_entries: *const TSSymbol,
    pub metadata: TSLanguageMetadata,
}

/// A C `int`, for file descriptors.
pub type Fd = c_int;
