#![cfg(all(
    feature = "pure-rust",
    feature = "ts-compat",
    feature = "with-grammars"
))]

use adze::document::{AdzeDocument, AdzeNode, ParseOutcome};
use adze::ts_compat::{InputEdit, Language, Node, Parser, Point, Range, Tree};
use adze_example::json_like::grammar;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tree_sitter_runtime_standard as upstream;

#[path = "support/shown_children.rs"]
mod shown_children;
use shown_children::shown_children;

fn parse_upstream(source: &str) -> upstream::Tree {
    let mut parser = upstream::Parser::new();
    parser
        .set_language(&tree_sitter_json::LANGUAGE.into())
        .unwrap();
    parser.parse(source, None).unwrap()
}

fn json_language() -> Arc<Language> {
    Arc::new(
        Language::from_generated(
            grammar::GRAMMAR_NAME,
            &grammar::LANGUAGE_DESCRIPTOR_V2,
            &grammar::START_IDENTITY,
        )
        .unwrap(),
    )
}

// Exercise the public navigation surface, including edges that are absent
// from the S-expression. These are bounded fixtures (at most six levels).
fn same_node(a: Option<AdzeNode<'_>>, b: Option<Node<'_>>) {
    assert_eq!(
        a.map(|n| (n.kind_id().0, n.grammar_id().0, n.byte_range())),
        b.map(|n| (n.kind_id(), n.grammar_id(), n.byte_range())),
    );
}

fn assert_subtree(native: AdzeNode<'_>, node: Node<'_>, text: &str) -> usize {
    same_node(Some(native), Some(node));
    assert_eq!(native.kind_name(), Some(node.kind()));
    assert_eq!(native.grammar_name(), Some(node.grammar_name()));
    assert_eq!(node.start_position(), native.point_range().start.into());
    assert_eq!(node.end_position(), native.point_range().end.into());
    assert_eq!(
        node.utf8_text(text.as_bytes()).unwrap(),
        native.utf8_text().unwrap()
    );
    assert_eq!(node.is_named(), native.is_named(), "{}", node.kind());
    assert_eq!(node.is_extra(), native.is_extra());
    assert_eq!(node.is_error(), native.is_error() && !native.is_missing());
    assert_eq!(node.is_missing(), native.is_missing());
    assert_eq!(node.has_error(), native.has_error());
    let shown = shown_children(&native);
    assert_eq!(node.child_count(), shown.len());
    let mut cursor = node.walk();
    assert_eq!(cursor.goto_first_child(), node.child_count() != 0);
    let mut reused = node.walk();
    let children: Vec<_> = node.children(&mut reused).collect();
    assert_eq!(children.len(), shown.len());
    let named_children: Vec<_> = node.named_children(&mut reused).collect();
    let mut named = 0;
    let mut size = 1;
    for (i, &(child, edge)) in shown.iter().enumerate() {
        let shown_child = node.child(i).unwrap();
        let sibling = |index: Option<usize>| Some(shown.get(index?)?.0);
        assert_eq!(shown_child.field_name(), edge.field_name());
        assert_eq!(children[i], shown_child);
        assert_ne!(shown_child.id(), node.id());
        assert_eq!(node.child_with_descendant(shown_child), Some(shown_child));
        if let Some(deeper) = shown_child.child(shown_child.child_count().wrapping_sub(1)) {
            assert_eq!(node.child_with_descendant(deeper), Some(shown_child));
        }
        assert_eq!(shown_child.child_with_descendant(node), None);
        same_node(Some(native), shown_child.parent());
        same_node(sibling(Some(i + 1)), shown_child.next_sibling());
        same_node(sibling(i.checked_sub(1)), shown_child.prev_sibling());
        same_node(Some(child), Some(cursor.node()));
        assert_eq!(cursor.descendant_index(), size);
        assert_eq!(cursor.field_name(), edge.field_name());
        assert_eq!(node.field_name_for_child(i), edge.field_name());
        assert_eq!(cursor.field_id(), node.field_id_for_child(i));
        assert_eq!(
            cursor.field_id().map(|id| id.get()),
            edge.field_id().map(|id| id.get())
        );
        if let Some(field) = edge.field_name() {
            let id = node.language().field_id_for_name(field).unwrap();
            assert_eq!(cursor.field_id(), Some(id));
            assert_eq!(node.language().field_name_for_id(id.get()), Some(field));
            let first = shown
                .iter()
                .find(|(_, edge)| edge.field_name() == Some(field))
                .map(|(child, _)| *child);
            same_node(first, node.child_by_field_name(field));
            same_node(first, node.child_by_field_id(id.get()));
            let expected: Vec<_> = (0..shown.len())
                .filter(|&at| shown[at].1.field_name() == Some(field))
                .map(|at| children[at])
                .collect();
            let by_name = node.children_by_field_name(field, &mut reused);
            assert_eq!(by_name.collect::<Vec<_>>(), expected);
            let by_id = node.children_by_field_id(id, &mut reused);
            assert_eq!(by_id.collect::<Vec<_>>(), expected);
        }
        if child.is_named() {
            same_node(Some(child), node.named_child(named));
            assert_eq!(named_children[named], shown_child);
            assert_eq!(
                node.field_name_for_named_child(named as u32),
                edge.field_name()
            );
            named += 1;
        }
        size += assert_subtree(child, shown_child, text);
        assert_eq!(cursor.goto_next_sibling(), i + 1 < node.child_count());
    }
    assert_eq!(node.named_child_count(), named);
    assert_eq!(named_children.len(), named);
    assert_eq!(node.field_name_for_named_child(named as u32), None);
    assert_eq!(node.child_with_descendant(node), None);
    assert_eq!(
        node.children_by_field_name("no such field", &mut reused)
            .count(),
        0
    );
    assert!(node.named_child(named).is_none());
    assert!(node.child(shown.len()).is_none());
    assert_eq!(cursor.goto_parent(), !shown.is_empty());
    same_node(Some(native), Some(cursor.node()));
    assert_eq!(node.descendant_count(), size);
    size
}

fn compare_paths(
    language: Arc<Language>,
    document: &AdzeDocument,
    source: &str,
    old: &str,
) -> Tree {
    let projected = Tree::from_document(language.clone(), document);
    let mut parser = Parser::new();
    parser.set_language(&language).unwrap();
    assert!(std::ptr::eq(
        &parser.language().unwrap().table,
        &language.table
    ));
    let previous = parser.parse(old, None).unwrap();
    let fresh = parser.parse(source, None).unwrap();
    let with_old = parser.parse(source, Some(&previous)).unwrap();
    for tree in [&projected, &fresh, &with_old] {
        assert!(std::ptr::eq(&tree.language().table, &language.table));
        assert_eq!(tree.has_errors(), document.tree().has_errors());
        let root = tree.root_node();
        assert_eq!(root.to_sexp(), projected.root_node().to_sexp());
        same_node(None, root.parent());
        same_node(None, root.next_sibling());
        same_node(None, root.prev_sibling());
        assert_eq!(root.field_name(), None);
        assert_subtree(document.tree().root(), root, source);
    }
    fresh
}

#[test]
// The hash and the equality use the node's number only, which cannot change.
#[allow(clippy::mutable_key_type)]
fn nodes_are_keys_that_belong_to_one_document() {
    let source = r#"{"a": 1, "b": {"a": 1}}"#;
    let mut parser = Parser::new();
    parser.set_language(json_language()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let twin = parser.parse(source, None).unwrap();
    let copy = tree.clone();

    let mut parents = HashMap::new();
    let mut ids = HashSet::new();
    let mut stack = vec![tree.root_node()];
    let mut cursor = tree.walk();
    while let Some(node) = stack.pop() {
        assert!(ids.insert(node.id()));
        for child in node.children(&mut cursor) {
            assert_eq!(parents.insert(child, node), None);
            stack.push(child);
        }
    }
    assert_eq!(ids.len(), tree.root_node().descendant_count());
    assert!(parents.iter().all(|(node, up)| node.parent() == Some(*up)));

    // A clone has the same nodes. Another parse of the same text does not.
    assert_eq!(copy.root_node(), tree.root_node());
    assert!(!ids.contains(&twin.root_node().id()));
    let first = |tree| Tree::root_node(tree).child(0).unwrap();
    assert_eq!(first(&copy), first(&tree));
    assert_ne!(first(&twin), first(&tree));
    let of_twin = first(&twin);
    assert_eq!(tree.root_node().child_with_descendant(of_twin), None);
}

#[test]
fn bytes_that_are_not_utf8_keep_all_positions() {
    // One wrong byte, and a character that is cut off.
    for wrong in [&b"\xff"[..], b"\xe2\x82"] {
        let source = [&b"{\"a\": 1, \"b"[..], wrong, b"c\": 22}"].concat();
        let upstream = {
            let mut parser = upstream::Parser::new();
            let language = tree_sitter_json::LANGUAGE.into();
            parser.set_language(&language).unwrap();
            parser.parse(&source, None).unwrap()
        };
        let mut parser = Parser::new();
        parser.set_language(json_language()).unwrap();
        let tree = parser.parse(&source, None).unwrap();
        assert!(!tree.has_errors() && !upstream.root_node().has_error());
        let end = source.len();
        assert_eq!(tree.root_node().byte_range(), 0..end);
        assert_eq!(upstream.root_node().byte_range(), 0..end);
        let at = end - 3;
        let ours = tree.root_node().descendant_for_byte_range(at, at + 1);
        let theirs = upstream.root_node().descendant_for_byte_range(at, at + 1);
        let (ours, theirs) = (ours.unwrap(), theirs.unwrap());
        assert_eq!(ours.byte_range(), theirs.byte_range());
        assert_eq!(ours.start_position().column, theirs.start_position().column);
        assert!(ours.utf8_text(&source).is_ok());
        assert!(tree.root_node().utf8_text(&source).is_err());
    }
}

#[test]
fn a_cloned_language_shares_its_tables_until_it_changes() {
    let language = json_language();
    let mut copy = Language::clone(&language);
    assert!(std::ptr::eq(&copy.table, &language.table));
    copy.name.push_str("-2");
    assert!(!std::ptr::eq(&copy.table, &language.table));
    assert_eq!(copy.name, format!("{}-2", language.name));
}

#[test]
fn debug_output_names_the_kind_and_the_place() {
    let root_debug = |source: &str| {
        let mut parser = Parser::new();
        parser.set_language(json_language()).unwrap();
        format!("{:?}", parser.parse(source, None).unwrap().root_node())
    };
    let upstream = format!("{:?}", parse_upstream("{}").root_node());
    assert_eq!(upstream, "{Node document (0, 0) - (0, 2)}");
    let ours = root_debug("{}");
    assert!(ours.starts_with("{Node "), "{ours}");
    assert!(ours.ends_with(" (0, 0) - (0, 2)}"), "{ours}");
}

/// The one edit that turns `old` into `new`.
fn edit_between(old: &str, new: &str) -> InputEdit {
    let same = |pair: &(u8, u8)| pair.0 == pair.1;
    let start_byte = old.bytes().zip(new.bytes()).take_while(same).count();
    let (old_rest, new_rest) = (&old[start_byte..], &new[start_byte..]);
    let back = old_rest.bytes().rev().zip(new_rest.bytes().rev());
    let back = back.take_while(same).count();
    let (old_end_byte, new_end_byte) = (old.len() - back, new.len() - back);
    let point = |text: &str, at: usize| {
        let line = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
        (text[..at].matches('\n').count(), at - line).into()
    };
    InputEdit {
        start_byte,
        old_end_byte,
        new_end_byte,
        start_position: point(old, start_byte),
        old_end_position: point(old, old_end_byte),
        new_end_position: point(new, new_end_byte),
    }
}

/// The kinds of the nodes around each byte, from the root down.
fn kinds_around(tree: &Tree, len: usize) -> Vec<Vec<String>> {
    let mut around = vec![Vec::new(); len];
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        for kinds in &mut around[node.byte_range()] {
            kinds.push(node.kind().to_string());
        }
        stack.extend(node.children(&mut node.walk()));
    }
    around
}

#[test]
fn changed_ranges_hold_every_other_kind() {
    use adze_example::{operator_levels, statements};
    macro_rules! language {
        ($grammar:path) => {{
            use $grammar as grammar;
            Language::from_generated(
                grammar::GRAMMAR_NAME,
                &grammar::LANGUAGE_DESCRIPTOR_V2,
                &grammar::START_IDENTITY,
            )
            .unwrap()
        }};
    }
    let json = [
        "{}",
        "{\"a\": 1}",
        "{\"a\": 1,\n \"bc\": 2}\n",
        "{\"a\": 1, 2}",
    ];
    let levels = ["1", "x", "1+x", "1 +\n 2*x", "(1+2) * x", "1 + + x", " x "];
    let program = [
        "let a = 1;",
        "let a = 1; print 2;",
        "print 1 + 2;\nprint 3;\n",
        "let bc = 1 + 2 + 3;\n\nprint 3;",
        "let = 1; print 3;",
    ];
    let mut compared = 0;
    for (language, sources) in [
        (language!(grammar), &json[..]),
        (language!(operator_levels::grammar), &levels),
        (language!(statements::grammar), &program),
    ] {
        let mut parser = Parser::new();
        parser.set_language(&language).unwrap();
        for old in sources {
            for new in sources {
                let Some(mut tree) = parser.parse(old, None) else {
                    continue;
                };
                let edit = edit_between(old, new);
                tree.edit(&edit);
                let Some(newer) = parser.parse(new, Some(&tree)) else {
                    continue;
                };
                let ranges: Vec<_> = tree.changed_ranges(&newer).collect();
                assert!(old != new || ranges.is_empty(), "{old:?}: {ranges:?}");
                for range in &ranges {
                    assert!(range.end_byte <= new.len(), "{new:?}: {range:?}");
                    let text = &new[..range.start_byte];
                    assert_eq!(range.start_point.row, text.matches('\n').count());
                }
                let before = kinds_around(&tree, old.len());
                let after = kinds_around(&newer, new.len());
                let moved = |at: usize| match at < edit.start_byte {
                    true => Some(at),
                    false => (at + edit.new_end_byte).checked_sub(edit.old_end_byte),
                };
                for (at, kinds) in before.iter().enumerate() {
                    let is_replaced = (edit.start_byte..edit.old_end_byte).contains(&at);
                    let is_space = old.as_bytes()[at].is_ascii_whitespace();
                    let now = moved(at).filter(|_| !is_replaced && !is_space);
                    let Some(now) = now else { continue };
                    let is_reported = ranges
                        .iter()
                        .any(|range| (range.start_byte..range.end_byte).contains(&now));
                    assert!(
                        is_reported || *kinds == after[now],
                        "byte {at} of {old:?}, now {new:?}: {ranges:?}"
                    );
                    compared += 1;
                }
            }
        }
    }
    assert!(compared > 250, "compared only {compared} bytes");
}

#[test]
fn changed_ranges_are_places_in_the_new_text() {
    let changes = |old: &str, texts: &[&str]| {
        let mut parser = Parser::new();
        parser.set_language(json_language()).unwrap();
        let mut tree = parser.parse(old, None).unwrap();
        let mut last = old;
        for text in texts {
            tree.edit(&edit_between(last, text));
            last = text;
        }
        let newer = parser.parse(last, Some(&tree)).unwrap();
        tree.changed_ranges(&newer).collect::<Vec<_>>()
    };
    let old = "{\n  \"a\": 1\n}\n";
    // Another number and another name are no other syntax.
    let renamed = "{\n  \"bcd\": 1\n}\n";
    assert_eq!(changes(old, &[renamed, "{\n  \"bcd\": 234\n}\n"]), []);
    // Without an edit the trees are taken as they are.
    assert_eq!(changes(old, &[]), []);
    let expected = |shift: usize| Range {
        start_byte: 10 + shift,
        end_byte: 18 + shift,
        start_point: Point::new(1, 8 + shift),
        end_point: Point::new(1, 16 + shift),
    };
    let longer = "{\n  \"a\": 1, \"b\": 2\n}\n";
    assert_eq!(changes(old, &[longer]), [expected(0)]);
    // Two edits, and the second moves what the first one wrote.
    let both = "{\n  \"abc\": 1, \"b\": 2\n}\n";
    assert_eq!(changes(old, &[longer, both]), [expected(2)]);
}

#[test]
fn changed_ranges_accept_any_edit_and_damaged_text() {
    let mut parser = Parser::new();
    parser.set_language(json_language()).unwrap();
    let sources = ["", "[1, 2]", "[1, ", "{\"a\" 1}", "]", "\n\n[1]\n"];
    let far = usize::MAX;
    for old in sources {
        for new in sources {
            let tree = parser.parse(new, None);
            let Some((mut old, new)) = parser.parse(old, None).zip(tree) else {
                continue;
            };
            for (start_byte, old_end_byte, new_end_byte) in [
                (0, 0, 0),
                (1, 3, 2),
                (3, 1, 0),
                (0, far, 1),
                (1, 1, far),
                (far, far, far),
            ] {
                old.edit(&InputEdit {
                    start_byte,
                    old_end_byte,
                    new_end_byte,
                    start_position: (start_byte, far).into(),
                    old_end_position: (old_end_byte, 0).into(),
                    new_end_position: (new_end_byte, 1).into(),
                });
                let ranges: Vec<_> = old.changed_ranges(&new).collect();
                assert!(ranges.iter().all(|range| range.start_byte < range.end_byte));
                assert!(ranges.is_sorted_by(|a, b| a.end_byte < b.start_byte));
            }
        }
    }
}

// Positions are byte columns on both sides (including after non-ASCII keys).
fn same_span(
    source: &str,
    adze: Node<'_>,
    ts: upstream::Node<'_>,
    expected: std::ops::Range<usize>,
) {
    assert_eq!(adze.byte_range(), expected);
    assert_eq!(ts.byte_range(), expected);
    let bytes = source.as_bytes();
    assert_eq!(adze.utf8_text(bytes).unwrap(), ts.utf8_text(bytes).unwrap());
    for (byte, a, b) in [
        (expected.start, adze.start_position(), ts.start_position()),
        (expected.end, adze.end_position(), ts.end_position()),
    ] {
        let prefix = &source[..byte];
        let point = (
            prefix.matches('\n').count(),
            prefix.rsplit('\n').next().unwrap().len(),
        );
        assert_eq!((a.row, a.column), point);
        assert_eq!((b.row, b.column), point);
    }
}

#[test]
fn repeated_fields_keep_both_edges_even_for_equal_text() {
    let pair = "(pair key: (string (string_content)) value: (number))";
    for (source, data, extras) in [
        ("{}", vec![], 0),
        (
            "{\"a\":1,\"a\":1}",
            vec![("a", 1, 1..4, 5..6), ("a", 1, 7..10, 11..12)],
            0,
        ),
        (
            "{\n \"é\": 1,\n \"東京\": 22\n}",
            vec![("é", 1, 3..7, 9..10), ("東京", 22, 13..21, 23..25)],
            7,
        ),
    ] {
        let reference = parse_upstream(source);
        let document = grammar::parse_document(source).unwrap();
        let tree = compare_paths(json_language(), &document, source, "{\"old\":0}");
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        let ad = tree.root_node();
        let ts = reference.root_node();
        assert!(!ad.has_error() && !ts.has_error());
        let ad_sexp = format!(
            "(source_file (Object{}))",
            " entries: (Entry)".repeat(data.len())
        );
        let ts_sexp = format!(
            "(document (object{}))",
            format!(" {pair}").repeat(data.len())
        );
        assert_eq!(ad.to_sexp(), ad_sexp);
        assert_eq!(ts.to_sexp(), ts_sexp);
        same_span(source, ad, ts, 0..source.len());
        let object = ad.named_child(0).unwrap();
        let other = ts.named_child(0).unwrap();
        same_span(source, object, other, 0..source.len());
        assert_eq!(object.named_child_count(), data.len());
        assert_eq!(other.named_child_count(), data.len());
        assert_eq!(
            object
                .child_by_field_name("entries")
                .map(|n| n.byte_range()),
            data.first().map(|(_, _, k, v)| k.start..v.end)
        );
        let mut extra_count = 0;
        let mut stack = vec![ad];
        while let Some(node) = stack.pop() {
            if node.is_extra() {
                assert!(!node.is_named());
                assert!(matches!(
                    node.utf8_text(source.as_bytes()).unwrap(),
                    " " | "\n"
                ));
                extra_count += 1;
            }
            stack.extend((0..node.child_count()).map(|i| node.child(i).unwrap()));
        }
        assert_eq!(extra_count, extras);
        // Braces, commas, and the entry order are shared. The Adze grammar
        // keeps whitespace extras and gives names to punctuation fields.
        let shared: Vec<_> = (0..object.child_count())
            .map(|i| object.child(i).unwrap())
            .filter(|n| !n.is_extra())
            .collect();
        assert_eq!(shared.len(), other.child_count());
        for (i, child) in shared.iter().copied().enumerate() {
            let sibling = other.child(i).unwrap();
            assert_eq!(child.is_named(), sibling.is_named());
            if !child.is_named() {
                assert_eq!(child.kind(), sibling.kind());
                same_span(source, child, sibling, sibling.byte_range());
            }
        }
        let ast = grammar::parse(source).unwrap();
        assert_eq!(ast.entries.len(), data.len());
        for (i, (key, value, k, v)) in data.into_iter().enumerate() {
            assert_eq!(
                (ast.entries[i].key.as_str(), ast.entries[i].value),
                (key, value)
            );
            let entry = object.named_child(i).unwrap();
            let pair = other.named_child(i).unwrap();
            let bytes = k.start..v.end;
            assert_eq!((entry.kind(), pair.kind()), ("Entry", "pair"));
            assert_eq!(entry.field_name(), Some("entries"));
            assert!(entry.is_named() && pair.is_named());
            same_span(source, entry, pair, bytes.clone());
            for (node, expected) in [(entry, "Entry"), (object, "Object")] {
                let lang = node.language();
                assert_eq!(lang.node_kind_for_id(node.kind_id()), Some(expected));
                assert_eq!(lang.id_for_node_kind(expected, true), node.kind_id());
                assert!(lang.node_kind_is_named(node.kind_id()));
                assert!(lang.node_kind_is_visible(node.kind_id()));
                assert!(!lang.node_kind_is_supertype(node.kind_id()));
            }
            let is_next = |node: Option<Node<'_>>| node.map(|n| n.byte_range());
            assert_eq!(
                is_next(entry.next_named_sibling()),
                pair.next_named_sibling().map(|n| n.byte_range())
            );
            assert_eq!(
                is_next(entry.prev_named_sibling()),
                pair.prev_named_sibling().map(|n| n.byte_range())
            );
            assert_eq!(
                is_next(ad.named_descendant_for_byte_range(bytes.start, bytes.end)),
                Some(bytes.clone())
            );
            assert_eq!(
                is_next(ad.named_descendant_for_point_range(
                    entry.start_position(),
                    entry.end_position()
                )),
                Some(bytes.clone())
            );
            assert_eq!(
                ts.named_descendant_for_byte_range(bytes.start, bytes.end)
                    .unwrap(),
                pair
            );
            assert_eq!(
                ts.named_descendant_for_point_range(pair.start_position(), pair.end_position())
                    .unwrap(),
                pair
            );
            let mut cursor = pair.walk();
            assert!(cursor.goto_first_child());
            for (field, expected_kind, span) in
                [("key", "string", k.clone()), ("value", "number", v)]
            {
                let leaf = entry.child_by_field_name(field).unwrap();
                let ts_leaf = pair.child_by_field_name(field).unwrap();
                let id = pair.language().field_id_for_name(field).unwrap();
                assert_eq!(pair.child_by_field_id(id.get()), Some(ts_leaf));
                assert_eq!(cursor.field_name(), Some(field));
                assert_eq!(cursor.field_id(), Some(id));
                assert_eq!(cursor.node(), ts_leaf);
                assert_eq!(ts_leaf.kind(), expected_kind);
                // The generated Adze grammar uses anonymous regex leaves.
                assert!(!leaf.is_named() && ts_leaf.is_named());
                same_span(source, leaf, ts_leaf, span);
                if field == "key" {
                    assert!(cursor.goto_next_sibling());
                    let colon = entry.child_by_field_name("_colon").unwrap();
                    assert_eq!((colon.kind(), cursor.node().kind()), (":", ":"));
                    assert!(!cursor.node().is_named() && !colon.is_named());
                    same_span(source, colon, cursor.node(), k.end..k.end + 1);
                    assert!(cursor.goto_next_sibling());
                }
            }
            assert!(!cursor.goto_next_sibling());
            assert!(cursor.goto_parent());
            assert_eq!(cursor.node(), pair);
        }
    }
}

#[test]
fn missing_and_unexpected_tokens_have_explicit_recovery_differences() {
    for (source, missing, spans, up, selected) in [
        (
            r#"{"a":1"#,
            true,
            std::iter::once(6..6).collect::<Vec<_>>(),
            r#"(document (object (pair key: (string (string_content)) value: (number)) (MISSING "}")))"#,
            "(source_file (Object entries: (Object_entries_vec_contents Object_entries_vec_element: (Entry)) _close: (MISSING)))",
        ),
        (
            r#"{"a":@}"#,
            false,
            std::iter::once(5..6).collect(),
            "(document (object (ERROR (string (string_content)) (UNEXPECTED '@'))))",
            "(source_file (Object entries: (Object_entries_vec_contents Object_entries_vec_element: (Entry (ERROR) value: (MISSING)))))",
        ),
    ] {
        let ts = parse_upstream(source);
        let document = grammar::parse_document(source).unwrap();
        let tree = compare_paths(json_language(), &document, source, "{}");
        assert_eq!(document.outcome(), ParseOutcome::Recovered);
        assert_eq!(
            document
                .diagnostics()
                .iter()
                .map(|e| e.byte_span())
                .collect::<Vec<_>>(),
            spans
        );
        assert!(grammar::parse(source).is_err());
        let root = tree.root_node();
        assert!(root.has_error() && ts.root_node().has_error());
        assert_eq!(root.to_sexp(), selected);
        assert_eq!(ts.root_node().to_sexp(), up);
        // The first error in source order. The first case has no other.
        let mut error = root;
        while !error.is_error() && !error.is_missing() {
            error = (0..error.child_count())
                .filter_map(|index| error.child(index))
                .find(|child| child.is_error() || child.has_error())
                .unwrap();
        }
        assert_eq!(error.is_error(), !missing);
        assert_eq!(error.is_missing(), missing);
        assert_eq!(error.byte_range(), spans[0]);
        let object = ts.root_node().named_child(0).unwrap();
        // Both retain the pair and the missing brace. For the unexpected
        // token, upstream wraps the pair in an error, and Adze keeps the pair
        // with a missing value.
        if missing {
            let close = object.child(object.child_count() - 1).unwrap();
            assert_eq!(close.kind(), "}");
            assert!(close.is_missing() && !close.is_error());
            same_span(source, error, close, 6..6);
        } else {
            let context = object.named_child(0).unwrap();
            assert!(context.is_error());
            let token = context.child(context.child_count() - 1).unwrap();
            assert!(token.is_error());
            same_span(source, error, token, 5..6);
        }
    }
}

#[test]
fn comment_extra_is_an_upstream_only_grammar_capability() {
    let source = r#"{"a":1/*note*/}"#;
    let reference = parse_upstream(source);
    let root = reference.root_node();
    assert!(!root.has_error());
    assert_eq!(
        root.to_sexp(),
        "(document (object (pair key: (string (string_content)) value: (number)) (comment)))"
    );
    let comment = root.named_child(0).unwrap().named_child(1).unwrap();
    assert!(comment.is_extra() && comment.is_named());
    assert_eq!(comment.byte_range(), 6..14);
    let document = grammar::parse_document(source).unwrap();
    let tree = compare_paths(json_language(), &document, source, "{}");
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    assert_eq!(
        document
            .diagnostics()
            .iter()
            .map(|e| e.byte_span())
            .collect::<Vec<_>>(),
        std::slice::from_ref(&(6..14))
    );
    assert!(tree.has_errors());
    assert!(grammar::parse(source).is_err());
}

#[test]
fn generated_metadata_requires_the_correct_versions_and_language() {
    let desc = &grammar::LANGUAGE_DESCRIPTOR_V2;
    let identity = &grammar::START_IDENTITY;
    let mut invalid = *identity;
    invalid.version = u32::MAX;
    assert!(
        Language::from_generated("json_like", desc, &invalid)
            .unwrap_err()
            .contains("UnsupportedVersion")
    );
    let unrelated = &adze_example::arithmetic::grammar::START_IDENTITY;
    assert!(
        Language::from_generated("json_like", desc, unrelated)
            .unwrap_err()
            .contains("LanguageMismatch")
    );
    static INVALID: adze::generated_schema::GeneratedLanguageDescriptorV2 = {
        let mut descriptor = grammar::LANGUAGE_DESCRIPTOR_V2;
        descriptor.field_schema.format_version = u32::MAX;
        descriptor
    };
    assert!(
        Language::from_generated("json_like", &INVALID, identity)
            .unwrap_err()
            .contains("field-schema format")
    );
    static INVALID_PROJECTION: adze::generated_schema::GeneratedLanguageDescriptorV2 = {
        let mut descriptor = grammar::LANGUAGE_DESCRIPTOR_V2;
        let mut projection = descriptor.field_projection.unwrap();
        projection.projection_revision = u32::MAX;
        descriptor.field_projection = Some(projection);
        descriptor
    };
    assert!(Language::from_generated("json_like", &INVALID_PROJECTION, identity).is_err());
    // The root and its child are both present in the public symbol map,
    // but that does not make the root a declared supertype.
    static FALSE_SUPERTYPE: adze::generated_schema::GeneratedLanguageDescriptorV2 = {
        let mut descriptor = grammar::LANGUAGE_DESCRIPTOR_V2;
        const ROOT: adze::generated_schema::GeneratedChildFact =
            grammar::LANGUAGE_DESCRIPTOR_V2.field_schema.children[0];
        descriptor.field_schema.subtypes = &[adze::generated_schema::GeneratedSubtypeFact {
            supertype: ROOT.owner,
            targets: ROOT.targets,
        }];
        descriptor
    };
    assert!(
        Language::from_generated("json_like", &FALSE_SUPERTYPE, identity)
            .unwrap_err()
            .contains("supertype")
    );
    let mut invalid = *identity;
    invalid.document_start = invalid.public_symbols[0];
    assert!(
        Language::from_generated("json_like", desc, &invalid)
            .unwrap_err()
            .contains("InvalidStart")
    );
    // Older callers still have native lexing from the raw ABI.
    let raw = Arc::new(Language::from_ts_language("json_like", grammar::language()));
    let mut parser = Parser::new();
    parser.set_language(&raw).unwrap();
    assert_eq!(
        parser.parse("{}", None).unwrap().root_node().to_sexp(),
        "(source_file (Object))"
    );
}

#[test]
fn generated_arithmetic_respects_the_typed_precedence_tree() {
    use adze_example::arithmetic::grammar::{
        self as arithmetic,
        Expression::{Mul, Number, Sub},
    };
    let language = Arc::new(
        Language::from_generated(
            arithmetic::GRAMMAR_NAME,
            &arithmetic::LANGUAGE_DESCRIPTOR_V2,
            &arithmetic::START_IDENTITY,
        )
        .unwrap(),
    );
    let text = "1 - 2 * 3";
    let document = arithmetic::parse_document(text).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    let tree = compare_paths(language, &document, text, "4");
    assert_eq!(
        arithmetic::parse(text).unwrap(),
        Sub(
            Box::new(Number(1)),
            (),
            Box::new(Mul(Box::new(Number(2)), (), Box::new(Number(3))))
        )
    );
    let product = tree
        .root_node()
        .named_descendant_for_byte_range(4, 9)
        .unwrap();
    assert_eq!(product.byte_range(), 4..9);
    assert_eq!(product.utf8_text(text.as_bytes()).unwrap(), "2 * 3");
}

#[cfg(feature = "glr")]
#[test]
fn selected_glr_path_matches_the_native_winner_without_exposing_the_forest() {
    use adze_example::reduce_reduce::grammar as rr;
    let language = Arc::new(
        Language::from_generated(
            rr::GRAMMAR_NAME,
            &rr::LANGUAGE_DESCRIPTOR_V2,
            &rr::START_IDENTITY,
        )
        .unwrap(),
    );
    let document = rr::parse_document("x").unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(!document.ambiguities().is_empty());
    let tree = compare_paths(language, &document, "x", "");
    assert_eq!(tree.root_node().byte_range(), 0..1);
    let sexp = tree.root_node().to_sexp();
    assert_ne!(sexp.contains("FromA"), sexp.contains("FromB"), "{sexp}");
    assert_eq!(
        document.ast::<rr::Choice>().unwrap(),
        rr::parse("x").unwrap()
    );
}

#[test]
fn generated_node_types_use_the_same_owner_fields_and_children() {
    use serde_json::{Value, json};
    let language = json_language();
    let types = language.node_types_json();
    assert_eq!(language.clone().node_types_json(), types);
    let nodes: Vec<Value> = serde_json::from_str(&types).unwrap();
    let row = |name: &str| {
        nodes
            .iter()
            .find(|v| v["type"] == name)
            .unwrap_or_else(|| panic!("no {name} in {types}"))
    };
    let object = row("Object");
    assert_eq!(
        object["fields"]["entries"],
        json!({
            "required":false,"multiple":true,"types":[{"type":"Entry","named":true}]
        })
    );
    assert_eq!(
        row("source_file")["children"],
        json!({
            "required":true,"multiple":false,"types":[{"type":"Object","named":true}]
        })
    );
    let schema = &grammar::LANGUAGE_DESCRIPTOR_V2.field_schema;
    for fact in schema.facts {
        if !language.node_kind_is_visible(fact.owner) {
            continue;
        }
        let owner = language.node_kind_for_id(fact.owner).unwrap();
        let rendered = &row(owner)["fields"][fact.name];
        assert_eq!(rendered["multiple"], fact.multiple);
        assert_eq!(rendered["required"], fact.required);
        let targets = rendered["types"].as_array().unwrap();
        assert_eq!(targets.len(), fact.targets.len());
        for &id in fact.targets {
            assert!(targets.contains(&json!({"type":language.node_kind_for_id(id).unwrap(),"named":language.node_kind_is_named(id)})));
        }
    }
}
