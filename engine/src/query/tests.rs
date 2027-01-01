//! Queries for a small language that only exists here: a call is a word and two
//! arguments, which are numbers or calls. The text of the tree is `f 1 g 2 3`.

use super::*;
use crate::arena::SharedArena;
use crate::length::Length;
use crate::subtree::{Leaf, Subtree};
use crate::tree::{ts_tree_edit, ts_tree_root_node};

const NUMBER: TSSymbol = 1;
const WORD: TSSymbol = 2;
const CALL: TSSymbol = 3;

const WHOLE: TSRange = TSRange {
    start_point: TSPoint { row: 0, column: 0 },
    end_point: TSPoint {
        row: u32::MAX,
        column: u32::MAX,
    },
    start_byte: 0,
    end_byte: u32::MAX,
};

const NO_MATCH: TSQueryMatch = TSQueryMatch {
    id: 0,
    pattern_index: 0,
    capture_count: 0,
    captures: null(),
};

fn leak<T>(items: Vec<T>) -> *const T {
    items.leak().as_ptr()
}

fn language() -> Lang {
    // SAFETY: null pointers and zeros are valid for all fields.
    let mut language: TSLanguage = unsafe { std::mem::zeroed() };
    language.abi_version = TREE_SITTER_LANGUAGE_VERSION;
    language.symbol_count = 4;
    language.token_count = 3;
    language.field_count = 2;
    language.state_count = 6;
    language.large_state_count = 6;
    language.max_alias_sequence_length = 3;
    let names = [c"end", c"number", c"word", c"call"];
    language.symbol_names = leak(names.iter().map(|name| name.as_ptr()).collect());
    let metadata = |visible| TSSymbolMetadata {
        visible,
        named: visible,
        supertype: false,
    };
    language.symbol_metadata = leak((0..4).map(|symbol| metadata(symbol != 0)).collect());
    language.public_symbol_map = leak((0..4).collect());
    language.alias_map = leak(vec![0]);
    language.alias_sequences = leak(vec![0; 6]);
    language.primary_state_ids = leak((0..6).collect());
    language.field_names = leak(vec![null(), c"argument".as_ptr(), c"name".as_ptr()]);
    let slice = |index, length| TSMapSlice { index, length };
    language.field_map_slices = leak(vec![slice(0, 0), slice(0, 3)]);
    let field = |field_id, child_index| TSFieldMapEntry {
        field_id,
        child_index,
        inherited: false,
    };
    language.field_map_entries = leak(vec![field(1, 1), field(1, 2), field(2, 0)]);

    let header = |count| TSParseActionEntry {
        entry: EntryHeader {
            count,
            reusable: true,
        },
    };
    let shift = |state| TSParseActionEntry {
        action: TSParseAction {
            shift: ShiftAction {
                kind: ACTION_SHIFT,
                state,
                extra: false,
                repetition: false,
            },
        },
    };
    let reduce = TSParseActionEntry {
        action: TSParseAction {
            reduce: ReduceAction {
                kind: ACTION_REDUCE,
                child_count: 3,
                symbol: CALL,
                dynamic_precedence: 0,
                production_id: 1,
            },
        },
    };
    language.parse_actions = leak(vec![
        header(0),
        header(1),
        shift(2),
        header(1),
        shift(3),
        header(1),
        shift(4),
        header(1),
        reduce,
    ]);
    let rows = [
        [0, 0, 0, 0],
        [0, 0, 1, 5],
        [0, 3, 1, 3],
        [0, 5, 1, 4],
        [7, 7, 7, 0],
        [0, 0, 0, 0],
    ];
    language.parse_table = leak(rows.concat());
    // SAFETY: the tables have all that queries and trees read.
    unsafe { Lang::new(Box::leak(Box::new(language))) }
}

fn tree(language: Lang) -> TSTree {
    let arena = SharedArena::default();
    let root = {
        let mut nodes = arena.lock();
        let nodes = &mut *nodes;
        let mut leaf = |symbol, padding| {
            let leaf = Leaf {
                symbol,
                padding: Length::new(padding, 0, padding),
                size: Length::new(1, 0, 1),
                lookahead_bytes: 1,
                parse_state: 1,
                flags: 0,
            };
            Subtree::new_leaf(nodes, leaf, language.symbol_metadata(symbol))
        };
        let (f, one) = (leaf(WORD, 0), leaf(NUMBER, 1));
        let inner = [leaf(WORD, 1), leaf(NUMBER, 1), leaf(NUMBER, 1)];
        let inner = Subtree::new_node(nodes, CALL, &inner, 1, language);
        Subtree::new_node(nodes, CALL, &[f, one, inner], 1, language)
    };
    TSTree::new(root, language, vec![WHOLE], arena)
}

/// A tree, a query for it and a cursor. Nothing of it moves.
struct Run {
    tree: Box<TSTree>,
    query: Box<TSQuery>,
    cursor: Box<TSQueryCursor>,
}

fn query(language: Lang, text: &str) -> Result<Box<TSQuery>, (TSQueryError, u32)> {
    let (mut offset, mut error) = (0, QUERY_ERROR_NONE);
    // SAFETY: all pointers are valid, and the query is ours.
    unsafe {
        let query = ts_query_new(
            language.as_ptr(),
            text.as_ptr().cast(),
            text.len() as u32,
            &raw mut offset,
            &raw mut error,
        );
        if query.is_null() {
            return Err((error, offset));
        }
        Ok(Box::from_raw(query))
    }
}

impl Run {
    fn new(text: &str) -> Self {
        let language = language();
        let Ok(query) = query(language, text) else {
            panic!("{text} is no query");
        };
        // SAFETY: the cursor is ours.
        let cursor = unsafe { Box::from_raw(ts_query_cursor_new()) };
        Self {
            tree: Box::new(tree(language)),
            query,
            cursor,
        }
    }

    fn start(&mut self) {
        // SAFETY: all of this lives as long as the cursor.
        unsafe {
            let root = ts_tree_root_node(&raw const *self.tree);
            ts_query_cursor_exec(&raw mut *self.cursor, &raw const *self.query, root);
        }
    }

    fn next_match(&mut self) -> Option<TSQueryMatch> {
        let mut result = NO_MATCH;
        // SAFETY: the cursor is in use, and the result can be written.
        let is_match =
            unsafe { ts_query_cursor_next_match(&raw mut *self.cursor, &raw mut result) };
        is_match.then_some(result)
    }

    fn next_capture(&mut self) -> Option<(TSQueryMatch, u32)> {
        let (mut result, mut index) = (NO_MATCH, 0);
        // SAFETY: the cursor is in use, and the results can be written.
        let is_match = unsafe {
            ts_query_cursor_next_capture(&raw mut *self.cursor, &raw mut result, &raw mut index)
        };
        is_match.then_some((result, index))
    }

    /// The name and start of a capture.
    fn show_capture(&self, result: TSQueryMatch, index: u32) -> String {
        let mut length = 0;
        // SAFETY: the match is the latest one, and the name has this length.
        unsafe {
            let capture = *result.captures.add(index as usize);
            let name =
                ts_query_capture_name_for_id(&raw const *self.query, capture.index, &mut length);
            let name = std::slice::from_raw_parts(name.cast::<u8>(), length as usize);
            let name = String::from_utf8_lossy(name);
            format!("{name}{}", capture.node.context[0])
        }
    }

    fn show(&self, result: TSQueryMatch) -> String {
        let captures = (0..result.capture_count).map(|i| self.show_capture(result, i.into()));
        let captures: Vec<String> = captures.collect();
        format!("{}:{}", result.pattern_index, captures.join(","))
    }

    /// All matches, each as the pattern and its captures.
    fn matches(&mut self) -> String {
        self.start();
        let mut all = Vec::new();
        while let Some(result) = self.next_match() {
            all.push(self.show(result));
        }
        all.join(" ")
    }

    /// The names and starts of all captures.
    fn captures(&mut self) -> String {
        self.start();
        let mut all = Vec::new();
        while let Some((result, index)) = self.next_capture() {
            all.push(self.show_capture(result, index));
        }
        all.join(" ")
    }
}

fn matches(text: &str) -> String {
    Run::new(text).matches()
}

#[test]
fn errors_have_a_kind_and_a_place() {
    let language = language();
    for (text, kind, offset) in [
        ("(call", QUERY_ERROR_SYNTAX, 5),
        ("(call) )", QUERY_ERROR_SYNTAX, 7),
        ("(number) (nothing)", QUERY_ERROR_NODE_TYPE, 10),
        ("(call nothing: (word))", QUERY_ERROR_FIELD, 6),
        ("((word) @a (#eq? @b \"f\"))", QUERY_ERROR_CAPTURE, 18),
        ("(call (number) (word))", QUERY_ERROR_STRUCTURE, 15),
        ("(number (word))", QUERY_ERROR_STRUCTURE, 8),
    ] {
        assert_eq!(query(language, text).err(), Some((kind, offset)), "{text}");
    }
    assert!(query(language, "; nothing").is_ok());
}

#[test]
fn a_query_can_only_be_so_deep() {
    let nested = |depth: usize| format!("{}(word){}", "(".repeat(depth), ")".repeat(depth));
    let kind = |text: &str| query(language(), text).err().map(|(kind, _)| kind);
    assert_eq!(kind(&nested(900)), None);
    assert_eq!(kind(&nested(900).repeat(3)), None);
    assert_eq!(kind(&nested(100_000)), Some(QUERY_ERROR_SYNTAX));
    let branches = |depth: usize| format!("{}(word){}", "[".repeat(depth), "]".repeat(depth));
    assert_eq!(kind(&branches(100_000)), Some(QUERY_ERROR_SYNTAX));
}

#[test]
fn queries_know_their_patterns() {
    let text = "(call name: (word) @a) ((word) (number)) ((number) @b (#eq? @b \"1\"))";
    let Ok(query) = query(language(), text) else {
        panic!("no query");
    };
    let query = &raw const *query;
    let place = |text_of_step: &str| text.find(text_of_step).unwrap_or(0) as u32;
    // SAFETY: the query is valid, and so are the indices.
    unsafe {
        assert_eq!(ts_query_pattern_count(query), 3);
        assert_eq!(ts_query_capture_count(query), 2);
        assert_eq!(ts_query_string_count(query), 2);
        let rooted = [0, 1, 2].map(|pattern| ts_query_is_pattern_rooted(query, pattern));
        assert_eq!(rooted, [true, false, true]);
        assert_eq!(ts_query_start_byte_for_pattern(query, 1), place("((word)"));
        assert_eq!(ts_query_end_byte_for_pattern(query, 1), place("((number)"));
        // Each call begins with a word, but not each word comes before a number.
        assert!(ts_query_is_pattern_guaranteed_at_step(
            query,
            place("(word) @a")
        ));
        assert!(!ts_query_is_pattern_guaranteed_at_step(
            query,
            place("(number))")
        ));
        let mut count = 0;
        let steps = ts_query_predicates_for_pattern(query, 2, &raw mut count);
        let kinds: Vec<u32> = (0..count as usize).map(|i| (*steps.add(i)).kind).collect();
        assert_eq!(kinds, [2, 1, 2, 0]);
    }
}

#[test]
fn matches_come_in_the_order_of_their_ends() {
    assert_eq!(matches("(number) @n (call) @c"), "1:c0 0:n2 1:c4 0:n6 0:n8");
    assert_eq!(matches("(call (call) @i) @o"), "0:o0,i4");
    assert_eq!(
        matches("(call name: (word) @w argument: (number) @n) @c"),
        "0:c0,w0,n2 0:c4,w4,n6 0:c4,w4,n8"
    );
    assert_eq!(matches("(call (number)+ @n)"), "0:n2 0:n6,n8");
    assert_eq!(
        matches("(call . (word) @w . (number)? @n . (call) @c)"),
        "0:w0,n2,c4"
    );
    assert_eq!(matches("(call (number) @n .)"), "0:n8");
    assert_eq!(matches("[(word) (number)] @x"), "0:x0 0:x2 0:x4 0:x6 0:x8");
    assert_eq!(matches("(call !name) @c"), "");
    assert_eq!(matches("((number) @a . (number) @b)"), "0:a6,b8");
    assert_eq!(matches("(_ (word) @w) @p"), "0:p0,w0 0:p4,w4");
}

#[test]
fn captures_come_in_the_order_of_the_text() {
    let mut run = Run::new("(call (call) @i) @o (word) @w (number) @n");
    assert_eq!(run.captures(), "o0 w0 n2 i4 w4 n6 n8");
    // Without the match of `o`, its other capture does not come.
    run.start();
    let mut all = Vec::new();
    while let Some((result, index)) = run.next_capture() {
        let capture = run.show_capture(result, index);
        if capture == "o0" {
            // SAFETY: the cursor is in use.
            unsafe { ts_query_cursor_remove_match(&raw mut *run.cursor, result.id) };
        }
        all.push(capture);
    }
    assert_eq!(all.join(" "), "o0 w0 n2 w4 n6 n8");
}

#[test]
fn ranges_and_limits_leave_out_matches() {
    let mut run = Run::new("(number) @n (call) @c");
    // SAFETY: the cursor is valid.
    unsafe {
        assert!(ts_query_cursor_set_byte_range(&raw mut *run.cursor, 3, 7));
        assert!(!ts_query_cursor_set_byte_range(&raw mut *run.cursor, 7, 3));
        assert_eq!(run.matches(), "1:c0 1:c4 0:n6");
        assert!(ts_query_cursor_set_byte_range(&raw mut *run.cursor, 0, 0));
        assert!(ts_query_cursor_set_containing_byte_range(
            &raw mut *run.cursor,
            4,
            9
        ));
        assert_eq!(run.matches(), "1:c4 0:n6 0:n8");
        assert!(ts_query_cursor_set_containing_byte_range(
            &raw mut *run.cursor,
            0,
            0
        ));
        ts_query_cursor_set_max_start_depth(&raw mut *run.cursor, 1);
        assert_eq!(run.matches(), "1:c0 0:n2 1:c4");
        ts_query_cursor_set_max_start_depth(&raw mut *run.cursor, u32::MAX);
        assert_eq!(run.matches(), "1:c0 0:n2 1:c4 0:n6 0:n8");
        assert!(!ts_query_cursor_did_exceed_match_limit(
            &raw mut *run.cursor
        ));
    }

    let text = "(call (word) @w (number) @a (number) @b) (call (word) @w (call) @c)";
    assert_eq!(matches(text), "1:w0,c4 0:w4,a6,b8");
    let mut run = Run::new(text);
    // SAFETY: the cursor is valid.
    unsafe {
        ts_query_cursor_set_match_limit(&raw mut *run.cursor, 1);
        assert_eq!(ts_query_cursor_match_limit(&raw const *run.cursor), 1);
        run.matches();
        assert!(ts_query_cursor_did_exceed_match_limit(
            &raw const *run.cursor
        ));
    }
}

#[test]
fn patterns_and_captures_can_be_switched_off() {
    let mut run = Run::new("(number) @n (word) @w (call) @c");
    // SAFETY: the query is valid, and the name has one byte.
    unsafe {
        ts_query_disable_capture(&raw mut *run.query, c"w".as_ptr(), 1);
        assert_eq!(run.matches(), "2:c0 1: 0:n2 2:c4 1: 0:n6 0:n8");
        ts_query_disable_pattern(&raw mut *run.query, 0);
        assert_eq!(run.matches(), "2:c0 1: 2:c4 1:");
    }
}

#[test]
fn the_callback_can_stop_a_query() {
    unsafe extern "C" fn stop(state: *mut TSQueryCursorState) -> bool {
        // SAFETY: the payload counts the calls.
        unsafe { *(*state).payload.cast::<u32>() += 1 };
        true
    }
    let mut run = Run::new("(number) @n");
    let mut calls = 0_u32;
    let options = TSQueryCursorOptions {
        payload: (&raw mut calls).cast(),
        progress_callback: Some(stop),
    };
    // SAFETY: all of this lives as long as the cursor runs.
    unsafe {
        let root = ts_tree_root_node(&raw const *run.tree);
        let query = &raw const *run.query;
        ts_query_cursor_exec_with_options(&raw mut *run.cursor, query, root, &raw const options);
    }
    while run.next_match().is_some() {}
    // So small a tree is done before the first call.
    assert_eq!(calls, 0);
}

#[test]
fn repeated_repetitions_come_to_an_end() {
    // Tree-sitter itself never returns from these.
    for text in [
        "((number)*)+ @a",
        "(call ((number)*)+ @a)",
        "(call [(word) [(number) (call)]* @a]+)",
    ] {
        if query(language(), text).is_ok() {
            matches(text);
        }
    }
}

#[test]
fn edited_trees_can_be_searched() {
    let mut run = Run::new("(number) @n");
    let edit = TSInputEdit {
        start_byte: 0,
        old_end_byte: 0,
        new_end_byte: 2,
        start_point: TSPoint { row: 0, column: 0 },
        old_end_point: TSPoint { row: 0, column: 0 },
        new_end_point: TSPoint { row: 0, column: 2 },
    };
    // SAFETY: tree and edit are valid.
    unsafe { ts_tree_edit(&raw mut *run.tree, &raw const edit) };
    assert_eq!(run.matches(), "0:n4 0:n8 0:n10");
}
