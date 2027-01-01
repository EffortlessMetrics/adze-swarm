//! Trees from a small language that only exists here. The text of the tree is
//! `f 1 22 # c` and a second line with `333`.

use crate::abi::*;
use crate::changed_ranges::{edit_range, included_range_differences};
use crate::cursor::*;
use crate::language::Lang;
use crate::language_api::*;
use crate::length::Length;
use crate::node::*;
use crate::subtree::{Leaf, Subtree, flag};
use crate::tree::*;
use std::ffi::{CStr, c_char};

const NUMBER: TSSymbol = 1;
const WORD: TSSymbol = 2;
const COMMENT: TSSymbol = 3;
const CALL: TSSymbol = 4;
const LIST: TSSymbol = 5;
/// Only an alias of a number.
const LAST: TSSymbol = 6;
const FIELD_NAME: TSFieldId = 1;
const FIELD_ARGUMENT: TSFieldId = 2;

fn leak<T>(items: Vec<T>) -> *const T {
    items.leak().as_ptr()
}

fn language() -> Lang {
    let metadata = |visible| TSSymbolMetadata {
        visible,
        named: visible,
        supertype: false,
    };
    let entry = |field_id, child_index, inherited| TSFieldMapEntry {
        field_id,
        child_index,
        inherited,
    };
    let names = [
        c"end", c"number", c"word", c"comment", c"call", c"_list", c"last",
    ];
    // SAFETY: null pointers and zeros are valid for all fields.
    let mut language: TSLanguage = unsafe { std::mem::zeroed() };
    language.abi_version = TREE_SITTER_LANGUAGE_VERSION;
    language.symbol_count = 6;
    language.alias_count = 1;
    language.token_count = 4;
    language.field_count = 2;
    language.max_alias_sequence_length = 2;
    language.symbol_names = leak(names.iter().map(|name| name.as_ptr()).collect());
    language.symbol_metadata = leak(
        (0..7)
            .map(|symbol| metadata(symbol != LIST && symbol != 0))
            .collect(),
    );
    language.public_symbol_map = leak((0..7).collect());
    language.alias_map = leak(vec![NUMBER, 2, NUMBER, LAST, 0]);
    // The second child of production 2 is the last number.
    language.alias_sequences = leak(vec![0, 0, 0, 0, 0, LAST, 0, 0]);
    let field_names: Vec<*const c_char> =
        vec![std::ptr::null(), c"name".as_ptr(), c"argument".as_ptr()];
    language.field_names = leak(field_names);
    let slice = |index, length| TSMapSlice { index, length };
    language.field_map_slices = leak(vec![slice(0, 0), slice(0, 2), slice(2, 2), slice(4, 2)]);
    language.field_map_entries = leak(vec![
        entry(FIELD_NAME, 0, false),
        entry(FIELD_ARGUMENT, 1, true),
        entry(FIELD_ARGUMENT, 0, true),
        entry(FIELD_ARGUMENT, 1, false),
        entry(FIELD_ARGUMENT, 0, false),
        entry(FIELD_ARGUMENT, 1, false),
    ]);
    // SAFETY: the tables have all that the functions under test read.
    unsafe { Lang::new(Box::leak(Box::new(language))) }
}

/// `(call name: (word) argument: (number) argument: (number) (comment)
/// argument: (last))`, with the numbers and the comment in hidden nodes.
fn tree() -> TSTree {
    let language = language();
    let arena = crate::arena::SharedArena::default();
    let root = {
        let mut nodes = arena.lock();
        let nodes = &mut *nodes;
        let mut leaf = |symbol, padding, size| {
            let leaf = Leaf {
                symbol,
                padding,
                size: Length::new(size, 0, size),
                lookahead_bytes: 1,
                parse_state: 1,
                flags: 0,
            };
            Subtree::new_leaf(nodes, leaf, language.symbol_metadata(symbol))
        };
        let space = Length::new(1, 0, 1);
        let word = leaf(WORD, Length::ZERO, 1);
        let one = leaf(NUMBER, space, 1);
        let two = leaf(NUMBER, space, 2);
        let comment = leaf(COMMENT, space, 3);
        let three = leaf(NUMBER, Length::new(1, 1, 0), 3);
        // SAFETY: the node is inline.
        let comment = unsafe { comment.with_flag(flag::EXTRA, true) };
        let inner = Subtree::new_node(nodes, LIST, &[one, two], 3, language);
        let list = Subtree::new_node(nodes, LIST, &[inner, comment, three], 2, language);
        Subtree::new_node(nodes, CALL, &[word, list], 1, language)
    };
    let range = TSRange {
        start_byte: 0,
        end_byte: u32::MAX,
        start_point: TSPoint::default(),
        end_point: TSPoint {
            row: u32::MAX,
            column: u32::MAX,
        },
    };
    TSTree::new(root, language, vec![range], arena)
}

fn name(text: *const c_char) -> String {
    if text.is_null() {
        return "-".into();
    }
    // SAFETY: the names of the language end with a zero.
    let text = unsafe { CStr::from_ptr(text) };
    text.to_string_lossy().into_owned()
}

fn show(node: TSNode) -> String {
    // SAFETY: the tree of the node is alive, and null is caught first.
    unsafe {
        if ts_node_is_null(node) {
            return "-".into();
        }
        let (start, end) = (ts_node_start_byte(node), ts_node_end_byte(node));
        format!("{} {start}..{end}", name(ts_node_type(node)))
    }
}

fn insertion(at: TSPoint, byte: u32) -> TSInputEdit {
    TSInputEdit {
        start_byte: byte,
        old_end_byte: byte,
        new_end_byte: byte + 1,
        start_point: at,
        old_end_point: at,
        new_end_point: TSPoint {
            row: at.row,
            column: at.column + 1,
        },
    }
}

#[test]
fn nodes_skip_hidden_ones() {
    let tree = tree();
    // SAFETY: the tree outlives its nodes.
    unsafe {
        let root = ts_tree_root_node(&tree);
        assert_eq!(show(root), "call 0..14");
        assert_eq!(ts_node_end_point(root), TSPoint { row: 1, column: 3 });
        assert_eq!(ts_node_child_count(root), 5);
        assert_eq!(ts_node_descendant_count(root), 6);
        let children: Vec<_> = (0..6).map(|index| ts_node_child(root, index)).collect();
        let shown: Vec<_> = children.iter().map(|child| show(*child)).collect();
        assert_eq!(
            shown,
            [
                "word 0..1",
                "number 2..3",
                "number 4..6",
                "comment 7..10",
                "last 11..14",
                "-"
            ]
        );
        for pair in children[..5].windows(2) {
            assert!(ts_node_eq(ts_node_next_sibling(pair[0]), pair[1]));
            assert!(ts_node_eq(ts_node_prev_sibling(pair[1]), pair[0]));
            assert!(ts_node_eq(ts_node_parent(pair[0]), root));
        }
        assert!(ts_node_is_null(ts_node_parent(root)));
        let fields = (0..5).map(|index| name(ts_node_field_name_for_child(root, index)));
        let fields: Vec<_> = fields.collect();
        assert_eq!(fields, ["name", "argument", "argument", "-", "argument"]);
        let argument = ts_node_child_by_field_name(root, c"argument".as_ptr(), 8);
        assert_eq!(show(argument), "number 2..3");
        assert_eq!(show(ts_node_first_child_for_byte(root, 6)), "comment 7..10");
        let point = TSPoint { row: 1, column: 1 };
        let found = ts_node_descendant_for_point_range(root, point, point);
        assert_eq!(show(found), "last 11..14");
        let text = ts_node_string(root);
        assert_eq!(
            name(text),
            "(call name: (word) argument: (number) argument: (number) (comment) argument: (last))"
        );
        crate::alloc_c::release(text.cast());
    }
}

#[test]
fn a_cursor_goes_both_ways() {
    let tree = tree();
    // SAFETY: the tree outlives the cursors.
    unsafe {
        let mut cursor = ts_tree_cursor_new(ts_tree_root_node(&tree));
        let here = |cursor: &TSTreeCursor| {
            let field = name(ts_tree_cursor_current_field_name(cursor));
            let node = show(ts_tree_cursor_current_node(cursor));
            let index = ts_tree_cursor_current_descendant_index(cursor);
            format!("{index} {field} {node}")
        };
        assert!(!ts_tree_cursor_goto_next_sibling(&mut cursor));
        assert!(ts_tree_cursor_goto_first_child(&mut cursor));
        let mut forward = vec![here(&cursor)];
        while ts_tree_cursor_goto_next_sibling(&mut cursor) {
            assert_eq!(ts_tree_cursor_current_depth(&cursor), 1);
            forward.push(here(&cursor));
        }
        assert_eq!(
            forward,
            [
                "1 name word 0..1",
                "2 argument number 2..3",
                "3 argument number 4..6",
                "4 - comment 7..10",
                "5 argument last 11..14"
            ]
        );
        let mut back = vec![here(&cursor)];
        while ts_tree_cursor_goto_previous_sibling(&mut cursor) {
            back.push(here(&cursor));
        }
        back.reverse();
        // As in C, the step back over the comment loses the field.
        assert_eq!(back.len(), forward.len());
        let places = |list: &[String]| -> Vec<String> {
            let place = |text: &String| text.rsplit(' ').next().map(str::to_owned);
            list.iter().filter_map(place).collect()
        };
        assert_eq!(places(&back), places(&forward));
        // That never leads to a place behind the tables.
        ts_tree_cursor_goto_descendant(&mut cursor, 3);
        for _ in 0..1000 {
            assert!(ts_tree_cursor_goto_next_sibling(&mut cursor));
            assert!(ts_tree_cursor_goto_previous_sibling(&mut cursor));
        }
        assert_eq!(here(&cursor), forward[2]);

        ts_tree_cursor_goto_descendant(&mut cursor, 3);
        assert!(here(&cursor).ends_with("number 4..6"));
        ts_tree_cursor_reset(&mut cursor, ts_tree_root_node(&tree));
        ts_tree_cursor_goto_descendant(&mut cursor, 3);
        let mut copy = ts_tree_cursor_copy(&cursor);
        assert!(ts_tree_cursor_goto_parent(&mut cursor));
        assert!(!ts_tree_cursor_goto_parent(&mut cursor));
        assert_eq!(here(&copy), forward[2]);
        ts_tree_cursor_reset_to(&mut copy, &cursor);
        assert_eq!(here(&copy), "0 - call 0..14");
        assert_eq!(ts_tree_cursor_goto_first_child_for_byte(&mut copy, 8), 3);
        ts_tree_cursor_delete(&mut copy);
        ts_tree_cursor_delete(&mut cursor);
    }
}

#[test]
fn a_cursor_tells_queries_about_a_node() {
    let tree = tree();
    // SAFETY: the tree outlives the cursor.
    let mut cursor = TreeCursor::new(unsafe { ts_tree_root_node(&tree) });
    assert_eq!(cursor.goto_first_child_internal(), TreeCursorStep::Visible);
    assert_eq!(cursor.goto_next_sibling_internal(), TreeCursorStep::Hidden);
    assert_eq!(cursor.current_subtree().symbol(), LIST);
    assert!(cursor.goto_first_child());
    let status = cursor.current_status(&mut []);
    let expected = CursorStatus {
        field_id: FIELD_ARGUMENT,
        has_later_siblings: true,
        has_later_named_siblings: true,
        can_have_later_siblings_with_this_field: true,
        supertype_count: 0,
    };
    assert_eq!(status, expected);
    assert_eq!(show(cursor.parent_node()), "call 0..14");
}

#[test]
fn an_edit_leaves_copies_alone() {
    let mut tree = tree();
    let old = tree.copy();
    let at = TSPoint { row: 0, column: 5 };
    tree.edit(&insertion(at, 5));
    // SAFETY: the trees outlive their nodes.
    unsafe {
        let (root, old_root) = (ts_tree_root_node(&tree), ts_tree_root_node(&old));
        let list = |root| -> Vec<(String, bool)> {
            let child = |index| ts_node_child(root, index);
            (0..5)
                .map(|index| (show(child(index)), ts_node_has_changes(child(index))))
                .collect()
        };
        let show_all = |list: &[(&str, bool)]| -> Vec<(String, bool)> {
            (list
                .iter()
                .map(|(text, changed)| (text.to_string(), *changed)))
            .collect()
        };
        assert!(ts_node_has_changes(root) && !ts_node_has_changes(old_root));
        assert_eq!(
            list(root),
            show_all(&[
                ("word 0..1", false),
                ("number 2..3", false),
                ("number 4..7", true),
                ("comment 8..11", false),
                ("last 12..15", false),
            ])
        );
        assert_eq!(
            list(old_root),
            show_all(&[
                ("word 0..1", false),
                ("number 2..3", false),
                ("number 4..6", false),
                ("comment 7..10", false),
                ("last 11..14", false),
            ])
        );
        let last = ts_node_child(root, 4);
        assert_eq!(ts_node_start_point(last), TSPoint { row: 1, column: 0 });
    }
    assert_eq!(tree.included_ranges, old.included_ranges);
    drop(tree);
    // The nodes that both had are still there.
    assert_eq!(old.root.children()[1].children().len(), 3);
}

#[test]
fn an_edit_can_outgrow_the_inline_size() {
    let mut tree = tree();
    let mut edit = insertion(TSPoint { row: 0, column: 5 }, 5);
    edit.new_end_byte = 5 + 1000;
    edit.new_end_point.column = 5 + 1000;
    tree.edit(&edit);
    // SAFETY: the tree outlives the node.
    unsafe {
        let node = ts_node_child(ts_tree_root_node(&tree), 2);
        assert_eq!(show(node), "number 4..1006");
        assert!(ts_node_has_changes(node) && !ts_node_is_extra(node));
        assert_eq!(ts_node_parse_state(node), 1);
    }
}

#[test]
fn equal_trees_have_no_changed_ranges() {
    let tree = tree();
    let (mut other, mut length) = (tree.copy(), 9);
    // SAFETY: both trees are alive.
    unsafe {
        let ranges = ts_tree_get_changed_ranges(&tree, &other, &mut length);
        assert!(ranges.is_null() && length == 0);
    }
    // The end of the file moves, and the node at the edit has another size.
    other.edit(&insertion(TSPoint { row: 1, column: 3 }, 14));
    // SAFETY: as above.
    unsafe {
        let ranges = ts_tree_get_changed_ranges(&tree, &other, &mut length);
        assert_eq!(length, 1);
        assert_eq!(((*ranges).start_byte, (*ranges).end_byte), (14, 15));
        crate::alloc_c::release(ranges.cast());
    }
}

fn range(start_byte: u32, end_byte: u32) -> TSRange {
    let point = |column| TSPoint { row: 0, column };
    TSRange {
        start_byte,
        end_byte,
        start_point: point(start_byte),
        end_point: point(end_byte),
    }
}

#[test]
fn ranges_differ_where_only_one_list_has_them() {
    let old = [range(0, 10), range(20, 30)];
    let new = [range(5, 10), range(20, 25), range(28, 35)];
    assert_eq!(
        included_range_differences(&old, &new),
        [range(0, 5), range(25, 28), range(30, 35)]
    );
    assert_eq!(included_range_differences(&old, &old), []);
}

#[test]
fn places_move_with_an_edit() {
    let edit = insertion(TSPoint { row: 0, column: 5 }, 5);
    let mut moved = range(2, 8);
    edit_range(&mut moved, &edit);
    assert_eq!(moved, range(2, 9));
    let mut open = range(7, u32::MAX);
    edit_range(&mut open, &edit);
    assert_eq!(
        open,
        TSRange {
            start_byte: 8,
            start_point: range(8, 8).start_point,
            ..open
        }
    );
    assert_eq!(open.end_byte, u32::MAX);

    let (mut point, mut byte) = (TSPoint { row: 0, column: 6 }, 6);
    // SAFETY: the pointers are valid.
    unsafe { ts_point_edit(&mut point, &mut byte, &edit) };
    assert_eq!((point.column, byte), (7, 7));
}

#[test]
fn a_language_knows_its_names() {
    let language = language();
    let pointer = language.as_ptr();
    // SAFETY: the language has all that these functions read.
    unsafe {
        let number = ts_language_symbol_for_name(pointer, c"number".as_ptr(), 6, true);
        assert_eq!(number, NUMBER);
        assert_eq!(
            ts_language_symbol_for_name(pointer, c"ERROR".as_ptr(), 5, true),
            SYM_ERROR
        );
        assert_eq!(
            ts_language_symbol_for_name(pointer, c"_list".as_ptr(), 5, false),
            0
        );
        assert_eq!(
            ts_language_field_id_for_name(pointer, c"name?".as_ptr(), 4),
            FIELD_NAME
        );
        assert_eq!(name(ts_language_symbol_name(pointer, LAST)), "last");
        assert!(ts_language_symbol_name(pointer, 7).is_null());
        assert_eq!(
            ts_language_symbol_type(pointer, LIST),
            SYMBOL_TYPE_AUXILIARY
        );
    }
    assert_eq!(
        ts_language_aliases_for_symbol(language, NUMBER),
        [NUMBER, LAST]
    );
    assert_eq!(ts_language_aliases_for_symbol(language, WORD), [WORD]);
}

/// Against a text in which each byte tells whether it is new.
#[test]
fn edits_cover_all_that_is_new() {
    let mut seed = 7u32;
    let mut next = |below: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % below
    };
    for count in [1, 3, 20, 2 * Edits::MAX] {
        let mut text = vec![false; 2000];
        let mut edits = Edits::default();
        for _ in 0..count {
            let start = next(text.len() as u32 - 20);
            let (old_end, new_end) = (start + next(3), start + next(3));
            let new = vec![true; (new_end - start) as usize];
            text.splice(start as usize..old_end as usize, new);
            edits.add(start, old_end, new_end);
            assert!(edits.touch(start.saturating_sub(1), start + 1));
        }
        assert!(edits.0.len() <= Edits::MAX);
        assert!(edits.0.is_sorted_by(|one, other| one.1 < other.0));
        for (at, _) in text.iter().enumerate().filter(|(_, is_new)| **is_new) {
            assert!(edits.touch(at as u32, at as u32));
        }
        if count == 1 {
            assert!(!edits.touch(edits.0[0].1, 2000));
        }
    }
}
