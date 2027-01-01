//! Parses of a small language that only exists here: a file is any number of
//! words, and a word is made of small letters.

use super::{
    TSParser, ts_parser_delete, ts_parser_new, ts_parser_parse_string,
    ts_parser_parse_with_options, ts_parser_set_language,
};
use crate::abi::*;
use crate::cursor::*;
use crate::generated::{GeneratedLanguage, LexState, LexStep, LexTable};
use crate::language::Lang;
use crate::node::*;
use crate::tree::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::{c_char, c_void};
use std::ptr::null;

const WORD: TSSymbol = 1;
const SOURCE: TSSymbol = 2;
const WORDS: TSSymbol = 3;
const SYMBOLS: usize = 4;

thread_local! {
    static READ_TOKENS: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "C" fn lex(lexer: *mut TSLexer, _: TSStateId) -> bool {
    READ_TOKENS.set(READ_TOKENS.get() + 1);
    // SAFETY: the parser gives a valid lexer.
    unsafe {
        let next = || u8::try_from((*lexer).lookahead).unwrap_or(0);
        while matches!(next(), b' ' | b'\n') {
            ((*lexer).advance)(lexer, true);
        }
        let mut is_word = false;
        while next().is_ascii_lowercase() {
            ((*lexer).advance)(lexer, false);
            is_word = true;
        }
        (*lexer).result_symbol = if is_word { WORD } else { 0 };
        ((*lexer).mark_end)(lexer);
        is_word || ((*lexer).eof)(lexer)
    }
}

/// An external scanner that reads the words. They depend on their column then.
fn external_scanner() -> ExternalScanner {
    unsafe extern "C" fn scan(_: *mut c_void, lexer: *mut TSLexer, _: *const bool) -> bool {
        // SAFETY: the parser gives a valid lexer.
        unsafe {
            ((*lexer).get_column)(lexer);
            let is_word = lex(lexer, 0) && (*lexer).result_symbol == WORD;
            // The first one of its tokens.
            (*lexer).result_symbol = 0;
            is_word
        }
    }
    unsafe extern "C" fn serialize(_: *mut c_void, _: *mut c_char) -> u32 {
        0
    }
    unsafe extern "C" fn deserialize(_: *mut c_void, _: *const c_char, _: u32) {}
    ExternalScanner {
        states: leak(vec![false, true]),
        symbol_map: leak(vec![WORD]),
        create: None,
        destroy: None,
        scan: Some(scan),
        serialize: Some(serialize),
        deserialize: Some(deserialize),
    }
}

fn leak<T>(items: Vec<T>) -> *const T {
    items.leak().as_ptr()
}

fn language() -> TSLanguage {
    let count = |count| TSParseActionEntry {
        entry: EntryHeader {
            count,
            reusable: true,
        },
    };
    let shift = |state, repetition| TSParseActionEntry {
        action: TSParseAction {
            shift: ShiftAction {
                kind: ACTION_SHIFT,
                state,
                extra: false,
                repetition,
            },
        },
    };
    let reduce = |symbol, child_count| TSParseActionEntry {
        action: TSParseAction {
            reduce: ReduceAction {
                kind: ACTION_REDUCE,
                child_count,
                symbol,
                dynamic_precedence: 0,
                production_id: 0,
            },
        },
    };
    let accept = TSParseActionEntry {
        action: TSParseAction {
            kind: ACTION_ACCEPT,
        },
    };
    let metadata = |visible| TSSymbolMetadata {
        visible,
        named: visible,
        supertype: false,
    };
    let actions = vec![
        count(0),
        count(1), // 1
        shift(2, false),
        count(1), // 3
        reduce(SOURCE, 0),
        count(1), // 5
        reduce(WORDS, 1),
        count(1), // 7
        accept,
        count(1), // 9
        reduce(SOURCE, 1),
        count(1), // 11
        reduce(WORDS, 2),
        count(2), // 13
        reduce(WORDS, 2),
        shift(2, true),
    ];
    let table: Vec<[u16; SYMBOLS]> = vec![
        [0, 0, 0, 0],
        [3, 1, 3, 4],
        [5, 5, 0, 0],
        [7, 0, 0, 0],
        [9, 1, 0, 5],
        [11, 13, 0, 0],
    ];
    let names = [c"end", c"word", c"source", c"source_repeat1"];
    // SAFETY: null pointers and zeros are valid for all fields.
    let mut language: TSLanguage = unsafe { std::mem::zeroed() };
    language.abi_version = TREE_SITTER_LANGUAGE_VERSION;
    language.symbol_count = SYMBOLS as u32;
    language.token_count = 2;
    language.state_count = table.len() as u32;
    language.large_state_count = language.state_count;
    language.production_id_count = 1;
    language.max_alias_sequence_length = 2;
    let lex_mode = TSLexerMode {
        lex_state: 0,
        external_lex_state: 0,
        reserved_word_set_id: 0,
    };
    language.lex_modes = leak(vec![lex_mode; table.len()]).cast();
    language.parse_table = leak(table).cast::<u16>();
    language.parse_actions = leak(actions);
    language.symbol_names = leak(names.iter().map(|name| name.as_ptr()).collect());
    language.symbol_metadata = leak([false, true, true, false].map(metadata).to_vec());
    language.public_symbol_map = leak((0..SYMBOLS as TSSymbol).collect());
    language.alias_map = leak(vec![0]);
    language.alias_sequences = leak(vec![0; 2]);
    language.field_map_slices = leak(vec![TSMapSlice {
        index: 0,
        length: 0,
    }]);
    language.primary_state_ids = leak((0..6).collect());
    language.lex_fn = Some(lex);
    language
}

/// The same language with the table for [`lex`].
fn generated_language() -> &'static GeneratedLanguage {
    const START: LexState = LexState {
        accept: LexState::NO_TOKEN,
        at_end: LexStep(2),
        invalid: LexStep::STOP,
        range_count: 0,
        first_range: 0,
    };
    let mut classes = [0; 128];
    classes[b'a'.into()..=b'z'.into()].fill(1);
    (classes[usize::from(b' ')], classes[usize::from(b'\n')]) = (2, 2);
    let accept = |accept| LexState {
        accept,
        at_end: LexStep::STOP,
        ..START
    };
    let table = LexTable {
        states: vec![START, accept(WORD), accept(0)].leak(),
        classes,
        class_count: 3,
        steps: vec![
            [LexStep::STOP, LexStep(1), LexStep(1 << 15)],
            [LexStep::STOP, LexStep(1), LexStep::STOP],
            [LexStep::STOP; 3],
        ]
        .leak()
        .as_flattened(),
        ranges: &[],
    };
    Box::leak(Box::new(GeneratedLanguage {
        language: language(),
        lexer: Box::leak(Box::new(table)),
        keyword_lexer: None,
    }))
}

struct Tree(*mut TSTree);

impl Drop for Tree {
    fn drop(&mut self) {
        // SAFETY: it comes from the parser.
        unsafe { ts_tree_delete(self.0) };
    }
}

struct Parser(*mut TSParser);

impl Parser {
    fn new() -> Self {
        Self::with(language())
    }

    fn with(language: TSLanguage) -> Self {
        // SAFETY: the parser is new, and the language lives forever.
        unsafe {
            let parser = ts_parser_new();
            assert!(ts_parser_set_language(
                parser,
                Box::leak(Box::new(language))
            ));
            Self(parser)
        }
    }

    /// The tree and the number of tokens that the lexer read for it.
    fn parse(&self, old: Option<&Tree>, text: &str) -> (Tree, u32) {
        READ_TOKENS.set(0);
        let old = old.map_or(null(), |tree| tree.0.cast_const());
        // SAFETY: all of them are valid.
        let tree =
            unsafe { ts_parser_parse_string(self.0, old, text.as_ptr().cast(), text.len() as u32) };
        assert!(!tree.is_null());
        (Tree(tree), READ_TOKENS.get())
    }
}

impl Drop for Parser {
    fn drop(&mut self) {
        // SAFETY: nobody uses it again.
        unsafe { ts_parser_delete(self.0) };
    }
}

type Facts = (TSSymbol, u32, u32, TSStateId, u32, bool);

/// All nodes, with their parse states only on demand.
fn nodes(tree: &Tree, with_states: bool) -> Vec<Facts> {
    let mut result = Vec::new();
    // SAFETY: the tree lives longer than the cursor.
    unsafe {
        let mut cursor = ts_tree_cursor_new(ts_tree_root_node(tree.0));
        'all: loop {
            let node = ts_tree_cursor_current_node(&cursor);
            result.push((
                ts_node_symbol(node),
                ts_node_start_byte(node),
                ts_node_end_byte(node),
                if with_states {
                    ts_node_parse_state(node)
                } else {
                    0
                },
                ts_node_descendant_count(node),
                ts_node_has_error(node),
            ));
            if ts_tree_cursor_goto_first_child(&mut cursor) {
                continue;
            }
            while !ts_tree_cursor_goto_next_sibling(&mut cursor) {
                if !ts_tree_cursor_goto_parent(&mut cursor) {
                    break 'all;
                }
            }
        }
        ts_tree_cursor_delete(&mut cursor);
    }
    result
}

/// Put `new` in place of some bytes of the text, which has only one line.
fn replace(tree: &Tree, text: &mut String, start: usize, old_length: usize, new: &str) {
    text.replace_range(start..start + old_length, new);
    let point = |byte: usize| TSPoint {
        row: 0,
        column: byte as u32,
    };
    let edit = TSInputEdit {
        start_byte: start as u32,
        old_end_byte: (start + old_length) as u32,
        new_end_byte: (start + new.len()) as u32,
        start_point: point(start),
        old_end_point: point(start + old_length),
        new_end_point: point(start + new.len()),
    };
    // SAFETY: both are valid.
    unsafe { ts_tree_edit(tree.0, &edit) };
}

fn check_edits(exact: bool) {
    let parser = Parser::new();
    // SAFETY: the parser is valid, and nobody else has it.
    unsafe { &mut *parser.0 }.set_exact_reuse(exact);
    let mut text = "ab cde f ".repeat(3000);
    let (mut tree, all_tokens) = parser.parse(None, &text);
    assert_eq!(nodes(&tree, true).len(), 9001);
    assert!(!nodes(&tree, true).iter().any(|facts| facts.5), "a mistake");
    assert!(all_tokens <= 9001);
    for (start, old_length, new) in [
        (0, 0, "x"),
        (13_500, 1, ""),
        (13_500, 3, " x y z "),
        (20_000, 2, "1"),
        (20_000, 1, "q"),
        (26_990, 0, " end"),
        (5, 9_000, ""),
        (3, 0, "\u{2028}"),
        (7, 2, "z"),
    ] {
        replace(&tree, &mut text, start, old_length, new);
        let (new_tree, read_tokens) = parser.parse(Some(&tree), &text);
        let (fresh, _) = parser.parse(None, &text);
        assert!(
            nodes(&new_tree, !exact) == nodes(&fresh, !exact),
            "edit at {start}"
        );
        assert!(read_tokens < 40, "{read_tokens} tokens after {start}");
        tree = new_tree;
    }
}

#[test]
fn a_tree_after_an_edit_is_like_a_fresh_one() {
    check_edits(false);
}

#[test]
fn exact_reuse_gives_the_same_nodes() {
    check_edits(true);
}

/// C takes over a word if an edit changes only a later byte of the character
/// behind it.
#[test]
fn a_token_depends_on_the_whole_next_character() {
    let parser = Parser::new();
    let text = "ab\u{e9}";
    let (tree, _) = parser.parse(None, text);
    let mut point = TSPoint { row: 0, column: 3 };
    let mut edit = TSInputEdit {
        start_byte: 3,
        old_end_byte: 4,
        new_end_byte: 4,
        start_point: point,
        old_end_point: point,
        new_end_point: point,
    };
    point.column = 4;
    (edit.old_end_point, edit.new_end_point) = (point, point);
    let word_has_mark = |tree: &Tree| {
        // SAFETY: the tree is valid.
        unsafe {
            ts_tree_edit(tree.0, &edit);
            let root = ts_tree_root_node(tree.0);
            let word = ts_node_descendant_for_byte_range(root, 0, 1);
            assert_eq!(ts_node_symbol(word), WORD);
            ts_node_has_changes(word)
        }
    };
    // Nobody sees more than in C.
    assert!(!word_has_mark(&tree));
    // SAFETY: both are valid, and nobody else has the parser.
    let (parser, tree) = unsafe { (&mut *parser.0, &*tree.0) };
    let mut word = tree.root;
    while let Some(&child) = word.children().first() {
        word = child;
    }
    parser.edits.clone_from(&tree.edits);
    assert!(parser.has_changes(word, 0));
    parser.set_exact_reuse(true);
    assert!(!parser.has_changes(word, 0));
}

#[test]
fn the_table_of_a_lexer_gives_the_same_tokens() {
    let text = " ab\ncde f  x1y \u{e9} zz\n ";
    let (expected, calls) = Parser::new().parse(None, text);
    assert!(calls > 0);
    let parser = Parser::new();
    // SAFETY: the parser is valid, nobody else has it, and the language is whole.
    assert!(unsafe { (*parser.0).set_generated_language(generated_language()) });
    let (tree, calls) = parser.parse(None, text);
    assert_eq!(calls, 0);
    assert_eq!(nodes(&tree, true), nodes(&expected, true));
}

/// The size of each node, also of the hidden ones.
fn shape(tree: &Tree) -> Vec<(TSSymbol, u32)> {
    let mut result = Vec::new();
    // SAFETY: the tree is valid.
    let mut pending = vec![unsafe { &*tree.0 }.root];
    while let Some(node) = pending.pop() {
        result.push((node.symbol(), node.size().bytes));
        pending.extend(node.children().iter().copied());
    }
    result
}

/// In a list whose elements depend on their column, the shape decides what a
/// later edit marks.
#[test]
fn a_list_that_depends_on_columns_has_the_shape_of_a_fresh_one() {
    fn all_nodes(tree: &Tree) -> HashSet<u64> {
        // SAFETY: the tree is valid.
        let mut pending = vec![unsafe { &*tree.0 }.root];
        let mut nodes = HashSet::new();
        while let Some(node) = pending.pop() {
            nodes.insert(node.address());
            pending.extend(node.children().iter().copied());
        }
        nodes
    }
    let mut language = language();
    language.external_token_count = 1;
    language.external_scanner = external_scanner();
    let lex_mode = TSLexerMode {
        lex_state: 0,
        external_lex_state: 1,
        reserved_word_set_id: 0,
    };
    language.lex_modes = leak(vec![lex_mode; 6]).cast();
    let parser = Parser::with(language);
    for count in [2, 3, 7, 100, 1001, 1024] {
        let unit = "ab\ncde\nf\n";
        let (mut text, size) = (unit.repeat(count), unit.len());
        let (mut tree, _) = parser.parse(None, &text);
        let facts = nodes(&tree, true);
        assert!(facts.len() == 3 * count + 1 && !facts.iter().any(|facts| facts.5));
        let places = [
            0,
            3,
            size * (count / 2),
            size * (count - 1),
            size * count - 2,
        ];
        let edits = places.map(|place| [(place, 0, "x"), (place, 1, "")]);
        let others = [(0, 1, "x y"), (size * (count / 2), 0, "ab\n"), (0, 6, "")];
        for (start, old_length, new) in edits.into_iter().flatten().chain(others) {
            let point = |byte: usize| {
                let text = text.get(..byte).unwrap_or_default();
                TSPoint {
                    row: text.matches('\n').count() as u32,
                    column: (byte - text.rfind('\n').map_or(0, |at| at + 1)) as u32,
                }
            };
            let (start_point, old_end_point) = (point(start), point(start + old_length));
            text.replace_range(start..start + old_length, new);
            let edit = TSInputEdit {
                start_byte: start as u32,
                old_end_byte: (start + old_length) as u32,
                new_end_byte: (start + new.len()) as u32,
                start_point,
                old_end_point,
                new_end_point: TSPoint {
                    row: start_point.row + new.matches('\n').count() as u32,
                    column: match new.rfind('\n') {
                        Some(at) => (new.len() - at - 1) as u32,
                        None => start_point.column + new.len() as u32,
                    },
                },
            };
            // SAFETY: both are valid.
            unsafe { ts_tree_edit(tree.0, &edit) };
            let (new_tree, _) = parser.parse(Some(&tree), &text);
            let (fresh, _) = parser.parse(None, &text);
            assert!(nodes(&new_tree, true) == nodes(&fresh, true), "{start}");
            assert!(shape(&new_tree) == shape(&fresh), "{count} at {start}");
            if new.len() + old_length == 1 {
                let old = all_nodes(&tree);
                let is_new = |node: &&u64| !old.contains(*node);
                let made = all_nodes(&new_tree).iter().filter(is_new).count();
                assert!(made < 50, "{made} new nodes, {count} at {start}");
            }
            tree = new_tree;
        }
    }
}

/// A scanner that asks for the column and then leaves the token to the lexer.
#[test]
fn a_token_depends_on_a_column_that_a_scan_in_vain_asked_for() {
    /// Words in an even column are single letters.
    unsafe extern "C" fn scan(_: *mut c_void, lexer: *mut TSLexer, _: *const bool) -> bool {
        // SAFETY: the parser gives a valid lexer.
        unsafe {
            while (*lexer).lookahead == i32::from(b' ') {
                ((*lexer).advance)(lexer, true);
            }
            let is_letter = ((*lexer).get_column)(lexer).is_multiple_of(2)
                && u8::try_from((*lexer).lookahead).is_ok_and(|it| it.is_ascii_lowercase());
            if is_letter {
                ((*lexer).advance)(lexer, false);
                (*lexer).result_symbol = 0;
            }
            is_letter
        }
    }
    let mut language = language();
    language.external_token_count = 1;
    language.external_scanner = external_scanner();
    language.external_scanner.scan = Some(scan);
    let lex_mode = TSLexerMode {
        lex_state: 0,
        external_lex_state: 1,
        reserved_word_set_id: 0,
    };
    language.lex_modes = leak(vec![lex_mode; 6]).cast();
    let parser = Parser::with(language);
    let mut text = " abc de ".repeat(20);
    let (tree, _) = parser.parse(None, &text);
    assert!(!nodes(&tree, true).iter().any(|facts| facts.5));
    replace(&tree, &mut text, 9, 0, "x");
    let (new_tree, _) = parser.parse(Some(&tree), &text);
    let (fresh, _) = parser.parse(None, &text);
    assert!(nodes(&new_tree, true) == nodes(&fresh, true));
}

#[test]
fn a_stop_while_it_balances_does_not_change_the_shape() {
    unsafe extern "C" fn stop(_: *mut TSParseState) -> bool {
        true
    }
    unsafe extern "C" fn read(
        text: *mut c_void,
        at: u32,
        _: TSPoint,
        length: *mut u32,
    ) -> *const c_char {
        // SAFETY: the test passes the text, and the parser a place for the
        // length.
        unsafe {
            let rest = (*text.cast::<String>()).get(at as usize..).unwrap_or("");
            *length = rest.len() as u32;
            rest.as_ptr().cast()
        }
    }
    let parser = Parser::new();
    let mut stops = 0;
    for count in (1..400).step_by(3) {
        let mut text = "ab ".repeat(count);
        let (old, _) = parser.parse(None, &text);
        // What the exact way makes from another tree is of no use to the
        // default way, which begins at the start then.
        // SAFETY: the parser is valid, and nobody else has it.
        unsafe { &mut *parser.0 }.set_exact_reuse(true);
        replace(&old, &mut text, 0, 1, "x");
        let (exact, _) = parser.parse(Some(&old), &text);
        // SAFETY: as above.
        unsafe { &mut *parser.0 }.set_exact_reuse(false);
        let input = TSInput {
            payload: (&raw mut text).cast(),
            read: Some(read),
            encoding: ENCODING_UTF8,
            decode: None,
        };
        let options = TSParseOptions {
            payload: std::ptr::null_mut(),
            progress_callback: Some(stop),
        };
        let tree = loop {
            // SAFETY: all of them are valid.
            let tree = unsafe { ts_parser_parse_with_options(parser.0, exact.0, input, options) };
            if !tree.is_null() {
                break Tree(tree);
            }
            stops += 1;
        };
        let (fresh, _) = parser.parse(None, &text);
        assert!(shape(&tree) == shape(&fresh), "{count} words");
    }
    assert!(stops > 100, "{stops}");
}

#[test]
fn a_symbol_that_the_language_does_not_have_is_harmless() {
    // SAFETY: the language is whole and lives forever.
    let language = unsafe { Lang::new(&raw const generated_language().language) };
    for symbol in [500, TSSymbol::MAX - 2] {
        assert!(!language.metadata(symbol).visible);
        assert_eq!(crate::view::name_of(language, symbol), "");
    }
    assert!(language.metadata(WORD).visible);
}

#[test]
fn an_old_tree_of_another_text_does_no_harm() {
    // SAFETY: as above.
    let language = unsafe { Lang::new(&raw const generated_language().language) };
    let texts = [
        "ab cd ef gh\nij kl",
        "",
        "x",
        "\u{e9}",
        "zz yy xx ww vv uu tt",
    ];
    let edit = TSInputEdit {
        start_byte: 7,
        old_end_byte: 3,
        new_end_byte: u32::MAX,
        ..TSInputEdit::default()
    };
    for old in texts {
        for text in texts {
            let tree = crate::view::parse(language, old, None).expect("the version is known");
            let edited = tree.edited(&[edit]);
            for old in [&tree, &edited] {
                let new = crate::view::parse(language, text, Some(old));
                assert!(new.is_some_and(|new| new.root().end_byte() >= new.root().start_byte()));
            }
        }
    }
}

#[test]
fn a_tree_can_move_after_somebody_listed_its_nodes() {
    use crate::view::{Shape, parse};
    // SAFETY: as above.
    let language = unsafe { Lang::new(&raw const generated_language().language) };
    let tree = Box::new(parse(language, "ab cd ef", None).expect("the version is known"));
    let shapes = [Shape::Raw, Shape::Rules, Shape::Visible];
    for shape in shapes {
        assert_eq!(tree.node_at(shape, 0), Some(tree.root()));
        assert_eq!(tree.number_of(shape, tree.root()), Some(0));
    }
    let before = std::ptr::from_ref(&*tree).addr();
    let moved = *tree;
    assert_ne!(before, std::ptr::from_ref(&moved).addr());
    for shape in shapes {
        assert_eq!(moved.node_at(shape, 0), Some(moved.root()));
        assert_eq!(moved.number_of(shape, moved.root()), Some(0));
    }
}

#[test]
fn a_search_stays_in_the_tree_of_its_node() {
    use crate::view::{Limits, Query, Shape, parse};
    // SAFETY: as above.
    let language = unsafe { Lang::new(&raw const generated_language().language) };
    let query = Query::new(language, "(_) @all").expect("the query is right");
    let limits = Limits {
        range: None,
        only_root: false,
        open_matches: 64,
        passed: (&[], &[]),
    };
    let tree = parse(language, "ab", None).expect("the version is known");
    let other = parse(language, "ab cd ef gh", None).expect("the version is known");
    let mut count = 0;
    tree.search(&query, other.root(), &limits, |_, nodes| {
        for (node, _) in nodes {
            assert!(std::ptr::eq(node.tree(), &raw const other));
            count += 1;
        }
    });
    assert_eq!(count, other.root().children(Shape::Visible).count() + 1);
}
