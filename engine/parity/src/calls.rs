// The text of the modules `c` and `engine`. It has the C functions in scope.

use crate::{Answer, Change, Found, Grammar, Input, Limits, Seen, Stop};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};

fn language() -> *const TSLanguage {
    // SAFETY: the function of a grammar has no conditions.
    unsafe { tree_sitter_json::LANGUAGE.into_raw()().cast() }
}

fn text(name: *const c_char) -> String {
    // SAFETY: the libraries give names that end with a zero and stay.
    unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned()
}

fn point((row, column): (u32, u32)) -> TSPoint {
    TSPoint { row, column }
}

/// A parser, with the JSON grammar if there is no other.
pub struct Parser(*mut TSParser);

/// A tree.
pub struct Tree(*mut TSTree);

/// A query for the JSON grammar.
struct Query(*mut TSQuery);

impl Drop for Parser {
    fn drop(&mut self) {
        // SAFETY: nobody uses it any more.
        unsafe { ts_parser_delete(self.0) };
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // SAFETY: nobody uses it any more.
        unsafe { ts_tree_delete(self.0) };
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: nobody uses it any more.
        unsafe { ts_query_delete(self.0) };
    }
}

/// The text of a parser that reads it in pieces.
struct Pieces<'a> {
    text: &'a [u8],
    size: usize,
}

/// `TSInput::read`.
unsafe extern "C" fn read_piece(
    payload: *mut c_void,
    byte: u32,
    _: TSPoint,
    size: *mut u32,
) -> *const c_char {
    // SAFETY: the payload is what `Parser::parse` gives.
    let pieces = unsafe { &*payload.cast::<Pieces<'_>>() };
    let rest = pieces.text.get(byte as usize..).unwrap_or_default();
    // SAFETY: the parser wants the size there.
    unsafe { size.write(rest.len().min(pieces.size) as u32) };
    rest.as_ptr().cast()
}

/// When a parse stops, and where it did.
struct Stops {
    stop: Stop,
    calls: u32,
    places: Vec<u32>,
}

/// `TSParseOptions::progress_callback`.
unsafe extern "C" fn stop(state: *mut TSParseState) -> bool {
    // SAFETY: the payload is what `Parser::parse_with_stops` gives.
    let (stops, place) = unsafe {
        let state = &*state;
        (&mut *state.payload.cast::<Stops>(), state.current_byte_offset)
    };
    stops.calls += 1;
    let is_here = match stops.stop {
        Stop::At(call) => stops.calls == call,
        Stop::Always => true,
    };
    if is_here {
        stops.places.push(place);
    }
    is_here
}

impl Default for Parser {
    fn default() -> Self {
        // SAFETY: the language is valid.
        unsafe { Self::new(language()) }
    }
}

impl Parser {
    /// A parser for another grammar.
    pub fn for_grammar(grammar: Grammar) -> Self {
        // SAFETY: the language is valid.
        unsafe { Self::new(grammar.language().cast()) }
    }

    /// # Safety
    ///
    /// The language is valid and stays.
    unsafe fn new(language: *const TSLanguage) -> Self {
        // SAFETY: the parser is new, and the caller vouches for the language.
        unsafe {
            let parser = ts_parser_new();
            assert!(ts_parser_set_language(parser, language));
            Self(parser)
        }
    }

    /// A parser that gives C's own tree after an edit.
    pub fn with_exact_reuse() -> Self {
        let parser = Self::default();
        // SAFETY: the parser is valid.
        unsafe { exact_reuse(parser.0) };
        parser
    }

    /// A parser for a language that a test makes.
    ///
    /// # Safety
    ///
    /// It points to a whole `TSLanguage` that lives as long as all trees.
    pub unsafe fn with_language(language: *const c_void) -> Self {
        // SAFETY: the parser is new, and the caller vouches for the language.
        unsafe {
            let parser = ts_parser_new();
            assert!(ts_parser_set_language(parser, language.cast()));
            Self(parser)
        }
    }

    /// Parse the text. An old tree has the edits that lead to this text.
    pub fn parse(&mut self, text: &[u8], input: Input, old: Option<&Tree>) -> Tree {
        let old = old.map_or(null_mut(), |tree| tree.0);
        let length = text.len() as u32;
        // SAFETY: the parser, the tree and the text are valid.
        let tree = unsafe {
            match input {
                Input::Whole => ts_parser_parse_string(self.0, old, text.as_ptr().cast(), length),
                Input::Utf16 => {
                    ts_parser_parse_string_encoding(self.0, old, text.as_ptr().cast(), length, 1)
                }
                Input::Pieces(size) => {
                    let mut pieces = Pieces { text, size };
                    let input = TSInput {
                        payload: (&raw mut pieces).cast(),
                        read: Some(read_piece),
                        encoding: 0,
                        decode: None,
                    };
                    ts_parser_parse(self.0, old, input)
                }
            }
        };
        assert!(!tree.is_null());
        Tree(tree)
    }

    /// Parse the text, and go on after each stop. Returns also the bytes at which
    /// it stopped.
    pub fn parse_with_stops(
        &mut self,
        text: &[u8],
        old: Option<&Tree>,
        stop_when: Stop,
    ) -> (Tree, Vec<u32>) {
        let old = old.map_or(null_mut(), |tree| tree.0);
        let size = text.len();
        let mut pieces = Pieces { text, size };
        let mut stops = Stops {
            stop: stop_when,
            calls: 0,
            places: Vec::new(),
        };
        let payload = (&raw mut stops).cast();
        loop {
            let input = TSInput {
                payload: (&raw mut pieces).cast(),
                read: Some(read_piece),
                encoding: 0,
                decode: None,
            };
            let options = TSParseOptions {
                payload,
                progress_callback: Some(stop),
            };
            // SAFETY: the parser, the tree, the text and the payload are valid.
            let tree = unsafe { ts_parser_parse_with_options(self.0, old, input, options) };
            if !tree.is_null() {
                return (Tree(tree), stops.places);
            }
        }
    }

    /// Look only at these bytes of a text with one line. Returns whether the
    /// parser takes them.
    pub fn include(&mut self, ranges: &[(u32, u32)]) -> bool {
        let ranges: Vec<_> = (ranges.iter())
            .map(|(start, end)| TSRange {
                start_point: point((0, *start)),
                end_point: point((0, *end)),
                start_byte: *start,
                end_byte: *end,
            })
            .collect();
        // SAFETY: the parser and the ranges are valid.
        unsafe { ts_parser_set_included_ranges(self.0, ranges.as_ptr(), ranges.len() as u32) }
    }
}

impl Tree {
    /// `ts_tree_edit`.
    pub fn edit(&mut self, change: &Change) {
        let edit = TSInputEdit {
            start_byte: change.start,
            old_end_byte: change.old_end,
            new_end_byte: change.new_end,
            start_point: point(change.start_place),
            old_end_point: point(change.old_end_place),
            new_end_point: point(change.new_end_place),
        };
        // SAFETY: the tree is valid.
        unsafe { ts_tree_edit(self.0, &edit) };
    }

    /// The bytes in which the trees differ. This one is the older.
    pub fn changed_ranges(&self, new: &Self) -> Vec<[u32; 4]> {
        let mut count = 0;
        // SAFETY: the trees are valid. The memory is from `malloc`.
        unsafe {
            let ranges = ts_tree_get_changed_ranges(self.0, new.0, &mut count);
            if ranges.is_null() {
                return Vec::new();
            }
            let result = (std::slice::from_raw_parts(ranges, count as usize).iter())
                .map(|range| {
                    let (start, end) = (range.start_point, range.end_point);
                    [range.start_byte, range.end_byte, start.column, end.column]
                })
                .collect();
            free(ranges.cast());
            result
        }
    }

    fn root(&self) -> TSNode {
        // SAFETY: the tree is valid.
        unsafe { ts_tree_root_node(self.0) }
    }

    /// Walk over all nodes, and count them.
    pub fn count(&self) -> u32 {
        // SAFETY: the tree outlives the cursor.
        unsafe {
            let mut cursor = ts_tree_cursor_new(self.root());
            let mut count = 1;
            loop {
                let node = ts_tree_cursor_current_node(&cursor);
                count += u32::from(ts_node_symbol(node) != 0);
                if ts_tree_cursor_goto_first_child(&mut cursor) {
                    continue;
                }
                while !ts_tree_cursor_goto_next_sibling(&mut cursor) {
                    if !ts_tree_cursor_goto_parent(&mut cursor) {
                        ts_tree_cursor_delete(&mut cursor);
                        return count;
                    }
                }
            }
        }
    }

    /// All nodes, in the order of the text.
    pub fn nodes(&self) -> Vec<Seen> {
        let mut nodes = Vec::new();
        // SAFETY: the tree outlives the cursor.
        unsafe {
            let mut cursor = ts_tree_cursor_new(self.root());
            loop {
                let field = ts_tree_cursor_current_field_name(&cursor);
                nodes.push(Seen {
                    depth: ts_tree_cursor_current_depth(&cursor),
                    field: (!field.is_null()).then(|| text(field)),
                    ..seen(ts_tree_cursor_current_node(&cursor))
                });
                if ts_tree_cursor_goto_first_child(&mut cursor) {
                    continue;
                }
                while !ts_tree_cursor_goto_next_sibling(&mut cursor) {
                    if !ts_tree_cursor_goto_parent(&mut cursor) {
                        ts_tree_cursor_delete(&mut cursor);
                        return nodes;
                    }
                }
            }
        }
    }

    /// The S-expression of the tree.
    pub fn expression(&self) -> String {
        // SAFETY: the tree is valid. The memory is from `malloc`.
        unsafe {
            let expression = ts_node_string(self.root());
            let result = text(expression);
            free(expression.cast());
            result
        }
    }

    /// Where the functions of nodes lead from each of the nodes: parent,
    /// siblings, first child from a byte on, and the smallest node around it.
    pub fn neighbours(&self) -> Vec<[Option<[u32; 3]>; 8]> {
        let mut found = Vec::new();
        let mut open = vec![self.root()];
        while let Some(node) = open.pop() {
            // SAFETY: the tree is valid, and the node is not null.
            unsafe {
                let (start, end) = (ts_node_start_byte(node), ts_node_end_byte(node));
                let middle = start + (end - start) / 2;
                let id = |node| {
                    (!ts_node_is_null(node)).then(|| {
                        let symbol = ts_node_symbol(node);
                        let (start, end) = (ts_node_start_byte(node), ts_node_end_byte(node));
                        [symbol.into(), start, end]
                    })
                };
                found.push([
                    id(ts_node_parent(node)),
                    id(ts_node_next_sibling(node)),
                    id(ts_node_prev_sibling(node)),
                    id(ts_node_next_named_sibling(node)),
                    id(ts_node_prev_named_sibling(node)),
                    id(ts_node_first_child_for_byte(node, middle)),
                    id(ts_node_descendant_for_byte_range(node, middle, end)),
                    id(ts_node_named_descendant_for_byte_range(self.root(), start, middle)),
                ]);
                let count = ts_node_child_count(node);
                open.extend((0..count).rev().map(|index| ts_node_child(node, index)));
            }
        }
        found
    }

    /// The result of a query for this tree.
    pub fn query(&self, source: &str, limits: Limits) -> Answer {
        let query = match Query::new(source) {
            Ok(query) => query,
            Err((offset, kind)) => return Answer::Mistake(offset, kind),
        };
        let mut matches = Vec::new();
        let mut captures = Vec::new();
        // SAFETY: the tree and the query outlive the cursor.
        unsafe {
            let cursor = ts_query_cursor_new();
            if let Some((start, end)) = limits.bytes {
                ts_query_cursor_set_byte_range(cursor, start, end);
            }
            if let Some((start, end)) = limits.inside {
                ts_query_cursor_set_containing_byte_range(cursor, start, end);
            }
            if let Some(limit) = limits.matches {
                ts_query_cursor_set_match_limit(cursor, limit);
            }
            if let Some(depth) = limits.depth {
                ts_query_cursor_set_max_start_depth(cursor, depth);
            }
            let mut found = TSQueryMatch {
                id: 0,
                pattern_index: 0,
                capture_count: 0,
                captures: null(),
            };
            ts_query_cursor_exec(cursor, query.0, self.root());
            while ts_query_cursor_next_match(cursor, &mut found) {
                matches.push(match_of(&found));
            }
            let mut index = 0;
            ts_query_cursor_exec(cursor, query.0, self.root());
            while ts_query_cursor_next_capture(cursor, &mut found, &mut index) {
                captures.push((match_of(&found), index));
            }
            let too_many = ts_query_cursor_did_exceed_match_limit(cursor);
            ts_query_cursor_delete(cursor);
            Answer::Found(matches, captures, too_many)
        }
    }

    /// Run a query a few times, and count all matches.
    pub fn count_matches(&self, source: &str, rounds: u32) -> u32 {
        let query = Query::new(source).expect("the query is valid");
        let mut count = 0;
        // SAFETY: the tree and the query outlive the cursor.
        unsafe {
            let cursor = ts_query_cursor_new();
            let mut found = TSQueryMatch {
                id: 0,
                pattern_index: 0,
                capture_count: 0,
                captures: null(),
            };
            for _ in 0..rounds {
                ts_query_cursor_exec(cursor, query.0, self.root());
                while ts_query_cursor_next_match(cursor, &mut found) {
                    count += 1;
                }
            }
            ts_query_cursor_delete(cursor);
        }
        count
    }
}

impl Query {
    fn new(source: &str) -> Result<Self, (u32, u32)> {
        let (mut offset, mut kind) = (0, 0);
        // SAFETY: the language and the text are valid.
        let query = unsafe {
            let (start, length) = (source.as_ptr().cast(), source.len() as u32);
            ts_query_new(language(), start, length, &mut offset, &mut kind)
        };
        if query.is_null() {
            Err((offset, kind))
        } else {
            Ok(Self(query))
        }
    }
}

/// # Safety
///
/// The node is not null, and its tree is alive.
unsafe fn seen(node: TSNode) -> Seen {
    // SAFETY: see above.
    unsafe {
        let (start, end) = (ts_node_start_point(node), ts_node_end_point(node));
        Seen {
            depth: 0,
            kinds: [text(ts_node_type(node)), text(ts_node_grammar_type(node))],
            field: None,
            bytes: [ts_node_start_byte(node), ts_node_end_byte(node)],
            places: [(start.row, start.column), (end.row, end.column)],
            states: [ts_node_parse_state(node), ts_node_next_parse_state(node)],
            flags: [
                ts_node_is_named(node),
                ts_node_is_extra(node),
                ts_node_is_missing(node),
                ts_node_is_error(node),
                ts_node_has_error(node),
                ts_node_has_changes(node),
            ],
            counts: [
                ts_node_child_count(node),
                ts_node_named_child_count(node),
                ts_node_descendant_count(node),
            ],
        }
    }
}

/// # Safety
///
/// The match is from a cursor that has not moved on, and its tree is alive.
unsafe fn match_of(found: &TSQueryMatch) -> Found {
    let count = found.capture_count.into();
    let captures = if count == 0 {
        &[]
    } else {
        // SAFETY: the match has so many captures.
        unsafe { std::slice::from_raw_parts(found.captures, count) }
    };
    Found {
        id: found.id,
        pattern: found.pattern_index,
        captures: (captures.iter())
            .map(|capture| {
                // SAFETY: a captured node is not null.
                let seen = unsafe { seen(capture.node) };
                let [kind, _] = seen.kinds;
                (capture.index, kind, seen.bytes)
            })
            .collect(),
    }
}

/// What the functions for languages say about the JSON grammar.
pub fn language_facts() -> Vec<String> {
    let language = language();
    // SAFETY: the language is valid, and so are all symbols and states.
    unsafe {
        let mut facts = vec![format!(
            "version {} symbols {} states {} fields {}",
            ts_language_abi_version(language),
            ts_language_symbol_count(language),
            ts_language_state_count(language),
            ts_language_field_count(language),
        )];
        for symbol in 0..ts_language_symbol_count(language) as u16 {
            let name = text(ts_language_symbol_name(language, symbol));
            let kind = ts_language_symbol_type(language, symbol);
            let start = name.as_ptr().cast();
            let named =
                ts_language_symbol_for_name(language, start, name.len() as u32, kind == 0);
            facts.push(format!("symbol {symbol} {name} {kind} {named}"));
        }
        for field in 1..=ts_language_field_count(language) as u16 {
            facts.push(text(ts_language_field_name_for_id(language, field)));
        }
        for state in 0..ts_language_state_count(language) as u16 {
            let iterator = ts_lookahead_iterator_new(language, state);
            let mut symbols = Vec::new();
            while ts_lookahead_iterator_next(iterator) {
                let symbol = ts_lookahead_iterator_current_symbol(iterator);
                symbols.push((symbol, ts_language_next_state(language, state, symbol)));
            }
            ts_lookahead_iterator_delete(iterator);
            facts.push(format!("state {state} {symbols:?}"));
        }
        facts
    }
}

unsafe extern "C" {
    fn free(block: *mut c_void);
}
