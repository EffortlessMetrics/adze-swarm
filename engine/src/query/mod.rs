//! Queries: patterns over trees, and the cursor that finds them.
//!
//! This follows Tree-sitter's `query.c`. A [`TSQuery`] holds the patterns as a
//! list of steps. A [`TSQueryCursor`] walks a tree and moves states through
//! these steps.

mod analysis;
mod cursor;
mod parse;
mod tables;
#[cfg(test)]
mod tests;
mod walk;

pub use cursor::*;

use crate::abi::*;
use crate::language::Lang;
use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};
use tables::SymbolTable;

/// `TSQueryError`.
pub type TSQueryError = u32;
/// `TSQueryErrorNone`.
pub const QUERY_ERROR_NONE: TSQueryError = 0;
/// `TSQueryErrorSyntax`.
pub const QUERY_ERROR_SYNTAX: TSQueryError = 1;
/// `TSQueryErrorNodeType`.
pub const QUERY_ERROR_NODE_TYPE: TSQueryError = 2;
/// `TSQueryErrorField`.
pub const QUERY_ERROR_FIELD: TSQueryError = 3;
/// `TSQueryErrorCapture`.
pub const QUERY_ERROR_CAPTURE: TSQueryError = 4;
/// `TSQueryErrorStructure`.
pub const QUERY_ERROR_STRUCTURE: TSQueryError = 5;
/// `TSQueryErrorLanguage`.
pub const QUERY_ERROR_LANGUAGE: TSQueryError = 6;

/// `TSQuantifier`.
pub type TSQuantifier = u32;

/// `TSQueryPredicateStepType`.
pub type TSQueryPredicateStepType = u32;
/// `TSQueryPredicateStepTypeDone`.
pub const PREDICATE_STEP_DONE: TSQueryPredicateStepType = 0;
/// `TSQueryPredicateStepTypeCapture`.
pub const PREDICATE_STEP_CAPTURE: TSQueryPredicateStepType = 1;
/// `TSQueryPredicateStepTypeString`.
pub const PREDICATE_STEP_STRING: TSQueryPredicateStepType = 2;

/// `TSQueryPredicateStep`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TSQueryPredicateStep {
    /// What `value_id` counts.
    pub kind: TSQueryPredicateStepType,
    /// The capture or the string.
    pub value_id: u32,
}

/// `TSQueryCapture`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSQueryCapture {
    /// The node.
    pub node: TSNode,
    /// The capture name.
    pub index: u32,
}

/// `TSQueryMatch`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSQueryMatch {
    /// For `ts_query_cursor_remove_match`.
    pub id: u32,
    /// The pattern.
    pub pattern_index: u16,
    /// Number of captures.
    pub capture_count: u16,
    /// The captures. They stay valid until the next call with the cursor.
    pub captures: *const TSQueryCapture,
}

/// `TSQueryCursorState`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSQueryCursorState {
    /// The payload from the options.
    pub payload: *mut c_void,
    /// Where the cursor is.
    pub current_byte_offset: u32,
}

/// `TSQueryCursorOptions`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TSQueryCursorOptions {
    /// Handed to the callback.
    pub payload: *mut c_void,
    /// Called from time to time. `true` stops the query.
    pub progress_callback: Option<unsafe extern "C" fn(*mut TSQueryCursorState) -> bool>,
}

/// No step, no capture.
const NONE: u16 = u16::MAX;
/// The depth of the step behind a pattern.
const PATTERN_DONE: u16 = u16::MAX;
/// The symbol of a step that takes any node.
const WILDCARD: TSSymbol = 0;
const MAX_STEP_CAPTURES: usize = 3;

/// Facts about a [`Step`], one bit each. The names are those of `QueryStep`.
mod flag {
    pub const NAMED: u16 = 1;
    pub const IMMEDIATE: u16 = 1 << 1;
    pub const LAST_CHILD: u16 = 1 << 2;
    pub const PASS_THROUGH: u16 = 1 << 3;
    pub const DEAD_END: u16 = 1 << 4;
    pub const INSIDE_ALTERNATION: u16 = 1 << 5;
    pub const CONTAINS_CAPTURES: u16 = 1 << 6;
    pub const ROOT_GUARANTEED: u16 = 1 << 7;
    pub const PARENT_GUARANTEED: u16 = 1 << 8;
    pub const MISSING: u16 = 1 << 9;
    pub const ALTERNATIVE_IS_SKIP: u16 = 1 << 10;
    /// `ts_query__step_is_fallible`, computed when the query is ready.
    pub const FALLIBLE: u16 = 1 << 11;
}

/// `QueryStep`: one node of a pattern, or a jump between steps.
#[derive(Clone, Copy, Debug)]
struct Step {
    symbol: TSSymbol,
    supertype: TSSymbol,
    field: TSFieldId,
    /// Captures, and [`NONE`] behind the last one.
    captures: [u16; MAX_STEP_CAPTURES],
    /// Depth in the pattern. The root has zero.
    depth: u16,
    alternative: u16,
    negated_fields: u16,
    flags: u16,
}

impl Step {
    /// `query_step__new`.
    const fn new(symbol: TSSymbol, depth: u16, is_immediate: bool) -> Self {
        Self {
            symbol,
            supertype: 0,
            field: 0,
            captures: [NONE; MAX_STEP_CAPTURES],
            depth,
            alternative: NONE,
            negated_fields: 0,
            flags: if is_immediate { flag::IMMEDIATE } else { 0 },
        }
    }

    const fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }

    /// `query_step__add_capture`. A fourth one is lost, as in Tree-sitter.
    fn add_capture(&mut self, capture: u16) {
        if let Some(place) = self.captures.iter_mut().find(|place| **place == NONE) {
            *place = capture;
        }
    }

    /// `query_step__remove_capture`.
    fn remove_capture(&mut self, capture: u16) {
        let index = self.captures.iter().position(|other| *other == capture);
        if let Some(behind) = index.and_then(|index| self.captures.get_mut(index..)) {
            behind.rotate_left(1);
            if let Some(last) = behind.last_mut() {
                *last = NONE;
            }
        }
    }

    /// Whether the step has any capture.
    const fn is_captured(&self) -> bool {
        let [first, ..] = self.captures;
        first != NONE
    }
}

/// What [`step_at`] gives for a place without a step.
const NO_STEP: Step = Step::new(WILDCARD, PATTERN_DONE, false);

/// The step at a place. Behind the last step of a finished query lies nothing
/// that any other step leads to.
#[inline]
fn step_at(steps: &[Step], index: impl Into<usize>) -> &Step {
    steps.get(index.into()).unwrap_or_else(|| no_step())
}

#[cold]
fn no_step() -> &'static Step {
    debug_assert!(false, "no such step");
    &NO_STEP
}

/// A part of one of the arrays of the query.
#[derive(Clone, Copy, Debug, Default)]
struct Slice {
    offset: u32,
    length: u32,
}

/// `PatternEntry`: where a pattern can begin.
#[derive(Clone, Copy, Debug)]
struct PatternEntry {
    step_index: u16,
    pattern_index: u16,
    is_rooted: bool,
}

/// `QueryPattern`.
#[derive(Clone, Copy, Debug)]
struct Pattern {
    steps: Slice,
    predicate_steps: Slice,
    start_byte: u32,
    end_byte: u32,
    is_non_local: bool,
}

/// `StepOffset`: the place of a step in the text of the query.
#[derive(Clone, Copy, Debug)]
struct StepOffset {
    byte_offset: u32,
    step_index: u16,
}

/// What the cursor has to know about a symbol of the tree.
#[derive(Clone, Copy, Debug, Default)]
struct SymbolInfo {
    /// `public_symbol_map` for this symbol.
    symbol: TSSymbol,
    /// The first entry of the pattern map whose pattern begins with it.
    first_entry: u16,
    /// Number of these entries.
    entry_count: u16,
    /// Whether the grammar names it.
    is_named: bool,
    /// Whether any pattern can begin here, also one that begins with a
    /// wildcard.
    is_interesting: bool,
    /// Whether all patterns that can begin here consist of one plain node, so
    /// that they match at once.
    is_simple: bool,
}

/// `TSQuery`: patterns, ready for a [`TSQueryCursor`].
#[derive(Clone)]
pub struct TSQuery {
    language: Lang,
    captures: SymbolTable,
    predicate_values: SymbolTable,
    /// For each pattern and capture, how often it can occur.
    capture_quantifiers: Vec<Vec<u8>>,
    steps: Vec<Step>,
    /// Sorted by the symbol of the first step. Those with a wildcard come
    /// first.
    pattern_map: Vec<PatternEntry>,
    predicate_steps: Vec<TSQueryPredicateStep>,
    patterns: Vec<Pattern>,
    step_offsets: Vec<StepOffset>,
    /// Lists of fields, each with a zero behind it.
    negated_fields: Vec<TSFieldId>,
    /// Sorted.
    repeat_symbols_with_rootless_patterns: Vec<TSSymbol>,
    /// Number of entries at the start of `pattern_map`.
    wildcard_root_pattern_count: u16,
    /// For each symbol of the language, and the last one for an error.
    symbols: Vec<SymbolInfo>,
    /// Whether a state can split forever, as with `((a)*)+`.
    has_endless_splits: bool,
}

impl TSQuery {
    /// Whether a search might never end.
    pub(crate) fn has_endless_splits(&self) -> bool {
        self.has_endless_splits
    }

    fn empty(language: Lang) -> Self {
        Self {
            language,
            captures: SymbolTable::default(),
            predicate_values: SymbolTable::default(),
            capture_quantifiers: Vec::new(),
            steps: Vec::new(),
            pattern_map: Vec::new(),
            predicate_steps: Vec::new(),
            patterns: Vec::new(),
            step_offsets: Vec::new(),
            negated_fields: vec![0],
            repeat_symbols_with_rootless_patterns: Vec::new(),
            wildcard_root_pattern_count: 0,
            symbols: Vec::new(),
            has_endless_splits: false,
        }
    }

    /// The entries that a cursor tries on each node. They begin with a
    /// wildcard, except after `ts_query_disable_pattern`, which in Tree-sitter
    /// does not count them again.
    fn wildcard_entries(&self) -> &[PatternEntry] {
        let count = usize::from(self.wildcard_root_pattern_count);
        self.pattern_map.get(..count).unwrap_or(&self.pattern_map)
    }

    /// The entries behind [`Self::wildcard_entries`].
    fn other_entries(&self) -> &[PatternEntry] {
        let count = usize::from(self.wildcard_root_pattern_count);
        self.pattern_map.get(count..).unwrap_or_default()
    }

    /// The step where the pattern of an entry begins.
    #[inline]
    fn first_step(&self, entry: &PatternEntry) -> &Step {
        step_at(&self.steps, entry.step_index)
    }

    /// The patterns that can begin with a symbol of the tree.
    #[inline]
    fn entries_for(&self, info: &SymbolInfo) -> &[PatternEntry] {
        let start = usize::from(info.first_entry);
        let end = start + usize::from(info.entry_count);
        self.pattern_map.get(start..end).unwrap_or_default()
    }

    /// Change the step at a place.
    fn edit_step(&mut self, index: usize, change: impl FnOnce(&mut Step)) {
        let step = self.steps.get_mut(index);
        debug_assert!(step.is_some(), "no such step");
        if let Some(step) = step {
            change(step);
        }
    }

    /// `ts_query__pattern_map_search`: the first entry for the symbol, or the
    /// place for a new one.
    fn pattern_map_search(&self, symbol: TSSymbol) -> usize {
        let base = self.wildcard_entries().len();
        let others = self.other_entries();
        base + others.partition_point(|entry| self.first_step(entry).symbol < symbol)
    }

    /// `ts_query__pattern_map_insert`.
    fn pattern_map_insert(&mut self, symbol: TSSymbol, new: PatternEntry) {
        let mut index = self.pattern_map_search(symbol);
        while let Some(entry) = self.pattern_map.get(index)
            && self.first_step(entry).symbol == symbol
            && entry.pattern_index < new.pattern_index
        {
            index += 1;
        }
        self.pattern_map.insert(index, new);
    }

    /// Derive what only the cursor uses from the finished steps.
    fn finish(&mut self) {
        for index in 0..self.steps.len() {
            let fallible = flag::FALLIBLE * u16::from(self.step_is_fallible(index));
            self.edit_step(index, |step| {
                step.flags = step.flags & !flag::FALLIBLE | fallible;
            });
        }
        self.symbols = self.symbol_infos(self.language);
        self.has_endless_splits = self.find_endless_splits();
    }

    /// Look for a way from a step back to itself that matches no node.
    fn find_endless_splits(&self) -> bool {
        let next = |index: usize| {
            let step = step_at(&self.steps, index);
            let behind = step.has(flag::PASS_THROUGH).then_some(index + 1);
            let alternative = (step.alternative != NONE).then(|| step.alternative.into());
            (behind.into_iter().chain(alternative)).filter(|next| *next < self.steps.len())
        };
        // Take away all steps that nothing leads to, again and again.
        let mut counts = vec![0_u32; self.steps.len()];
        for index in (0..self.steps.len()).flat_map(next) {
            if let Some(count) = counts.get_mut(index) {
                *count += 1;
            }
        }
        let mut free: Vec<usize> = (counts.iter().enumerate())
            .filter(|(_, count)| **count == 0)
            .map(|(index, _)| index)
            .collect();
        let mut left = counts.len();
        while let Some(index) = free.pop() {
            left -= 1;
            for next in next(index) {
                if let Some(count) = counts.get_mut(next) {
                    *count -= 1;
                    if *count == 0 {
                        free.push(next);
                    }
                }
            }
        }
        left > 0
    }

    /// `ts_query__step_is_fallible`.
    fn step_is_fallible(&self, index: usize) -> bool {
        let step = step_at(&self.steps, index);
        let behind = self.steps.get(index + 1..).unwrap_or_default();
        let next = behind.iter().find(|step| !step.has(flag::PASS_THROUGH));
        next.is_some_and(|next| {
            next.depth != PATTERN_DONE
                && (next.depth > step.depth
                    || next.depth == step.depth && next.has(flag::IMMEDIATE))
                && (!next.has(flag::PARENT_GUARANTEED) || step.symbol == WILDCARD)
        })
    }

    /// Whether a state that begins here and matches one node is finished then,
    /// and never splits.
    fn is_simple(&self, entry: PatternEntry) -> bool {
        let index = usize::from(entry.step_index);
        let step = self.first_step(&entry);
        let plain = flag::CONTAINS_CAPTURES
            | flag::ROOT_GUARANTEED
            | flag::PARENT_GUARANTEED
            | flag::FALLIBLE
            | flag::INSIDE_ALTERNATION
            | flag::NAMED;
        if !entry.is_rooted
            || step.depth != 0
            || step.symbol == WILDCARD
            || step.supertype != 0
            || step.negated_fields != 0
            || step.flags & !plain != 0
        {
            return false;
        }
        let mut next = index + 1;
        // Each jump goes forward, so this ends.
        while let Some(step) = self.steps.get(next)
            && step.has(flag::DEAD_END)
            && usize::from(step.alternative) > next
        {
            next = usize::from(step.alternative);
        }
        (self.steps.get(next))
            .is_some_and(|step| step.depth == PATTERN_DONE && step.alternative == NONE)
    }

    /// The table for the cursor, for trees of this language.
    fn symbol_infos(&self, language: Lang) -> Vec<SymbolInfo> {
        let wildcards = self.wildcard_entries();
        let others = self.other_entries();
        let symbol_of = |entry: &PatternEntry| self.first_step(entry).symbol;
        let mut is_simple = vec![true; self.patterns.len()];
        for entry in &self.pattern_map {
            if let Some(is_simple) = is_simple.get_mut(usize::from(entry.pattern_index)) {
                *is_simple &= self.is_simple(*entry);
            }
        }
        let is_simple = |entry: &PatternEntry| {
            let is_simple = is_simple.get(usize::from(entry.pattern_index));
            is_simple.is_some_and(|is_simple| *is_simple)
        };
        let info = |symbol: TSSymbol, is_named: bool| {
            let start = others.partition_point(|entry| symbol_of(entry) < symbol);
            let entries = others.get(start..).unwrap_or_default();
            let count = entries.partition_point(|entry| symbol_of(entry) == symbol);
            let entries = entries.get(..count).unwrap_or_default();
            let rising =
                entries.is_sorted_by(|left, right| left.pattern_index < right.pattern_index);
            SymbolInfo {
                symbol,
                first_entry: (wildcards.len() + start) as u16,
                entry_count: count as u16,
                is_named,
                is_interesting: count > 0 || !wildcards.is_empty(),
                is_simple: wildcards.is_empty() && rising && entries.iter().all(is_simple),
            }
        };
        let count = tables::symbol_count(language);
        (0..count)
            .map(|symbol| {
                let symbol = symbol as TSSymbol;
                info(
                    language.public_symbol(symbol),
                    language.symbol_metadata(symbol).named,
                )
            })
            .chain([info(SYM_ERROR, true)])
            .collect()
    }
}

/// # Safety
///
/// The pointer is null or leads to a valid query that nobody changes meanwhile.
unsafe fn query<'a>(query: *const TSQuery) -> Option<&'a TSQuery> {
    // SAFETY: see above.
    unsafe { query.as_ref() }
}

/// # Safety
///
/// The pointer is null or can be written.
unsafe fn store<T>(target: *mut T, value: T) {
    if !target.is_null() {
        // SAFETY: see above.
        unsafe { target.write(value) };
    }
}

/// `ts_query_new`: read the patterns. On an error, null and its kind and place.
///
/// # Safety
///
/// `language` is null or valid for as long as the query is in use. `source`
/// has `length` bytes. The other pointers can be written.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_new(
    language: *const TSLanguage,
    source: *const c_char,
    length: u32,
    error_offset: *mut u32,
    error_type: *mut TSQueryError,
) -> *mut TSQuery {
    let versions = TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION..=TREE_SITTER_LANGUAGE_VERSION;
    // SAFETY: the caller vouches for the pointers.
    unsafe {
        let lang = Lang::new(language);
        if language.is_null() || !versions.contains(&lang.abi_version()) {
            store(error_type, QUERY_ERROR_LANGUAGE);
            return null_mut();
        }
        let text = if source.is_null() || length == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(source.cast::<u8>(), length as usize)
        };
        match parse::parse(lang, text) {
            Ok(query) => {
                // Tree-sitter writes it behind each pattern.
                if !query.patterns.is_empty() {
                    store(error_type, QUERY_ERROR_NONE);
                }
                Box::into_raw(Box::new(query))
            }
            Err((kind, offset)) => {
                store(error_type, kind);
                store(error_offset, offset);
                null_mut()
            }
        }
    }
}

/// `ts_query_delete`.
///
/// # Safety
///
/// The pointer is null or comes from `ts_query_new` or `ts_query_copy`, and
/// nobody uses the query any more.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_delete(self_: *mut TSQuery) {
    if !self_.is_null() {
        // SAFETY: see above.
        drop(unsafe { Box::from_raw(self_) });
    }
}

/// `ts_query_copy`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_copy(self_: *const TSQuery) -> *mut TSQuery {
    // SAFETY: see above.
    unsafe { query(self_) }.map_or(null_mut(), |query| Box::into_raw(Box::new(query.clone())))
}

/// `ts_query_pattern_count`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_pattern_count(self_: *const TSQuery) -> u32 {
    // SAFETY: see above.
    unsafe { query(self_) }.map_or(0, |query| query.patterns.len() as u32)
}

/// `ts_query_capture_count`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_capture_count(self_: *const TSQuery) -> u32 {
    // SAFETY: see above.
    unsafe { query(self_) }.map_or(0, |query| query.captures.len())
}

/// `ts_query_string_count`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_string_count(self_: *const TSQuery) -> u32 {
    // SAFETY: see above.
    unsafe { query(self_) }.map_or(0, |query| query.predicate_values.len())
}

/// # Safety
///
/// `length` is null or can be written.
unsafe fn name(table: Option<&SymbolTable>, index: u32, length: *mut u32) -> *const c_char {
    let name = table.and_then(|table| table.name(index));
    // SAFETY: see above.
    unsafe { store(length, name.map_or(0, |name| name.len() as u32)) };
    name.map_or(null(), |name| name.as_ptr().cast())
}

/// `ts_query_capture_name_for_id`.
///
/// # Safety
///
/// The first pointer is null or leads to a valid query, and `length` can be
/// written.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_capture_name_for_id(
    self_: *const TSQuery,
    index: u32,
    length: *mut u32,
) -> *const c_char {
    // SAFETY: see above.
    unsafe { name(query(self_).map(|query| &query.captures), index, length) }
}

/// `ts_query_string_value_for_id`.
///
/// # Safety
///
/// As for [`ts_query_capture_name_for_id`].
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_string_value_for_id(
    self_: *const TSQuery,
    index: u32,
    length: *mut u32,
) -> *const c_char {
    // SAFETY: see above.
    unsafe {
        let values = query(self_).map(|query| &query.predicate_values);
        name(values, index, length)
    }
}

/// `ts_query_capture_quantifier_for_id`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_capture_quantifier_for_id(
    self_: *const TSQuery,
    pattern_index: u32,
    capture_index: u32,
) -> TSQuantifier {
    // SAFETY: see above.
    let query = unsafe { query(self_) };
    query
        .and_then(|query| query.capture_quantifiers.get(pattern_index as usize))
        // Tree-sitter takes 16 bits of the index.
        .and_then(|quantifiers| quantifiers.get(usize::from(capture_index as u16)))
        .map_or(0, |quantifier| (*quantifier).into())
}

/// `ts_query_predicates_for_pattern`.
///
/// # Safety
///
/// The first pointer is null or leads to a valid query, and `step_count` can
/// be written.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_predicates_for_pattern(
    self_: *const TSQuery,
    pattern_index: u32,
    step_count: *mut u32,
) -> *const TSQueryPredicateStep {
    // SAFETY: see above.
    unsafe {
        let steps = query(self_).and_then(|query| {
            let slice = query.patterns.get(pattern_index as usize)?.predicate_steps;
            let start = slice.offset as usize;
            query
                .predicate_steps
                .get(start..start + slice.length as usize)
        });
        let steps = steps.unwrap_or_default();
        store(step_count, steps.len() as u32);
        if steps.is_empty() {
            return null();
        }
        steps.as_ptr()
    }
}

/// # Safety
///
/// The pointer is null or leads to a valid query.
unsafe fn pattern(self_: *const TSQuery, index: u32) -> Option<Pattern> {
    // SAFETY: see above.
    unsafe { query(self_) }.and_then(|query| query.patterns.get(index as usize).copied())
}

/// `ts_query_start_byte_for_pattern`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_start_byte_for_pattern(
    self_: *const TSQuery,
    pattern_index: u32,
) -> u32 {
    // SAFETY: see above.
    unsafe { pattern(self_, pattern_index) }.map_or(0, |pattern| pattern.start_byte)
}

/// `ts_query_end_byte_for_pattern`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_end_byte_for_pattern(
    self_: *const TSQuery,
    pattern_index: u32,
) -> u32 {
    // SAFETY: see above.
    unsafe { pattern(self_, pattern_index) }.map_or(0, |pattern| pattern.end_byte)
}

/// `ts_query_is_pattern_rooted`: whether the pattern has one root node.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_is_pattern_rooted(
    self_: *const TSQuery,
    pattern_index: u32,
) -> bool {
    // SAFETY: see above.
    let entries = unsafe { query(self_) }.map(|query| query.pattern_map.as_slice());
    (entries.unwrap_or_default().iter())
        .filter(|entry| u32::from(entry.pattern_index) == pattern_index)
        .all(|entry| entry.is_rooted)
}

/// `ts_query_is_pattern_non_local`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_is_pattern_non_local(
    self_: *const TSQuery,
    pattern_index: u32,
) -> bool {
    // SAFETY: see above.
    unsafe { pattern(self_, pattern_index) }.is_some_and(|pattern| pattern.is_non_local)
}

/// `ts_query_is_pattern_guaranteed_at_step`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_is_pattern_guaranteed_at_step(
    self_: *const TSQuery,
    byte_offset: u32,
) -> bool {
    // SAFETY: see above.
    let Some(query) = (unsafe { query(self_) }) else {
        return false;
    };
    (query.step_offsets.iter())
        .take_while(|step| step.byte_offset <= byte_offset)
        .last()
        .and_then(|step| query.steps.get(usize::from(step.step_index)))
        .is_some_and(|step| step.has(flag::ROOT_GUARANTEED))
}

/// `ts_query_disable_capture`.
///
/// # Safety
///
/// The first pointer is null or leads to a valid query that nobody else uses
/// meanwhile. `name` has `length` bytes.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_disable_capture(
    self_: *mut TSQuery,
    name: *const c_char,
    length: u32,
) {
    // SAFETY: see above.
    let (query, name) = unsafe {
        let Some(query) = self_.as_mut() else { return };
        let name = if name.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(name.cast::<u8>(), length as usize)
        };
        (query, name)
    };
    if let Some(id) = query.captures.id(name) {
        for step in &mut query.steps {
            step.remove_capture(id);
        }
    }
}

/// `ts_query_disable_pattern`.
///
/// # Safety
///
/// The pointer is null or leads to a valid query that nobody else uses
/// meanwhile.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_disable_pattern(self_: *mut TSQuery, pattern_index: u32) {
    // SAFETY: see above.
    if let Some(query) = unsafe { self_.as_mut() } {
        (query.pattern_map).retain(|entry| u32::from(entry.pattern_index) != pattern_index);
        query.symbols = query.symbol_infos(query.language);
    }
}
