//! `Parser::reparse` gives the tree and errors of a fresh parse.
//!
//! `incremental_equals_full_parse` compares thousands of random edits made with
//! `IncrementalParser`. The cases here go through the public method of `Parser`
//! and state what each text contains, so that two equal but wrong results also
//! fail. Many of them start or end with an empty text.
#![cfg(feature = "pure-rust")]

use adze::pure_incremental::{Edit, IncrementalParser, Point, Tree};
use adze::pure_parser::{ParseResult, ParsedNode, Parser, TSLanguage};

fn parser(language: &'static TSLanguage) -> Parser {
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    parser
}

fn numbers() -> &'static TSLanguage {
    adze_example::repetitions::grammar2::language()
}

/// Every public fact of the errors and nodes, in source order.
fn facts(result: &ParseResult) -> Vec<String> {
    let mut facts = Vec::new();
    for error in &result.errors {
        facts.push(format!(
            "error {} {:?} {:?} {}",
            error.position, error.point, error.expected, error.found
        ));
    }
    let mut pending: Vec<&ParsedNode> = result.root.iter().collect();
    while let Some(node) = pending.pop() {
        facts.push(format!(
            "{} {} {:?} {}..{} {:?} {:?} {:?} {}",
            node.symbol,
            node.kind(),
            node.field_id,
            node.start_byte,
            node.end_byte,
            node.start_point,
            node.end_point,
            (node.is_extra, node.is_error, node.is_missing, node.is_named),
            node.children.len(),
        ));
        pending.extend(node.children.iter().rev());
    }
    facts
}

/// The texts of the leaves that hold a digit.
fn digits<'a>(result: &ParseResult, source: &'a str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut pending: Vec<&ParsedNode> = result.root.iter().collect();
    while let Some(node) = pending.pop() {
        let text = &source[node.start_byte..node.end_byte];
        if node.children.is_empty() && text.contains(|c: char| c.is_ascii_digit()) {
            found.push(text);
        }
        pending.extend(node.children.iter().rev());
    }
    found
}

fn point(source: &str, byte: usize) -> Point {
    let head = &source[..byte];
    Point {
        row: head.matches('\n').count() as u32,
        column: (head.len() - head.rfind('\n').map_or(0, |at| at + 1)) as u32,
    }
}

/// The smallest edit between two texts.
fn edit(old: &str, new: &str) -> Edit {
    let same = |pairs: &mut dyn Iterator<Item = (char, char)>| {
        pairs
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>()
    };
    let start = same(&mut old.chars().zip(new.chars()));
    let (old_tail, new_tail) = (&old[start..], &new[start..]);
    let end = same(&mut old_tail.chars().rev().zip(new_tail.chars().rev()));
    let (old_end, new_end) = (old.len() - end, new.len() - end);
    Edit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_point: point(old, start),
        old_end_point: point(old, old_end),
        new_end_point: point(new, new_end),
    }
}

/// Reparse each text from the tree of the one before it. `None` expects errors.
fn check(language: &'static TSLanguage, steps: &[(&str, Option<&[&str]>)]) {
    let mut reused = parser(language);
    let mut old: Option<(Tree, &str)> = None;
    for (source, expected) in steps {
        let fresh = parser(language).parse_string(source);
        let result = match &old {
            Some((tree, before)) => reused.reparse(source, tree, &edit(before, source)),
            None => reused.parse_string_with_tree(source, None),
        };
        assert_eq!(facts(&result), facts(&fresh), "{source:?}");
        assert_eq!(result.errors.is_empty(), expected.is_some(), "{source:?}");
        if let Some(expected) = expected {
            let root = result.root.as_ref().unwrap();
            assert!(root.start_byte <= root.end_byte && root.end_byte <= source.len());
            assert_eq!(digits(&result, source), *expected, "{source:?}");
        }
        // Without a new tree, the next step starts from the last one, as in an
        // editor whose text does not parse for a while.
        if let Some(root) = result.root {
            old = Some((Tree::new(root, language, source.as_bytes()), source));
        }
    }
}

#[test]
fn test_fresh_equals_incremental_insert() {
    check(
        numbers(),
        &[
            ("1 2", Some(&["1", "2"])),
            ("1 72", Some(&["1", "72"])),
            ("0 1 72", Some(&["0", "1", "72"])),
            ("0 1 72\n8", Some(&["0", "1", "72", "8"])),
        ],
    );
}

#[test]
fn test_fresh_equals_incremental_delete() {
    check(
        adze_example::arithmetic::grammar::language(),
        &[
            ("1 - 2 * 3", Some(&["1", "2", "3"])),
            ("1 - 23", Some(&["1", "23"])),
            ("1 - ", None),
            ("1", Some(&["1"])),
        ],
    );
}

#[test]
fn test_fresh_equals_incremental_replace() {
    check(
        adze_example::json_like::grammar::language(),
        &[
            ("{ \"a\": 1, \"b\": 2 }", Some(&["1", "2"])),
            ("{ \"é\": 1, \"b\": 2 }", Some(&["1", "2"])),
            ("{ \"é\": 1, \"b\": \0 }", None),
            ("{ \"é\": 1, \"b\": 🦀 }", None),
            ("{ \"é\": 1, \"b\": 34 }", Some(&["1", "34"])),
        ],
    );
}

#[test]
fn test_multiple_edits() {
    // Each text differs from the one before it in several places.
    check(
        numbers(),
        &[
            ("1 2 3 4", Some(&["1", "2", "3", "4"])),
            ("10 2 30 4", Some(&["10", "2", "30", "4"])),
            ("2\n x 4", None),
            ("2\n  4 5", Some(&["2", "4", "5"])),
            ("2\n  4 5", Some(&["2", "4", "5"])),
        ],
    );
}

#[test]
fn test_reparse_to_and_from_empty_input() {
    // The list can be empty, so an empty text has a tree of its own.
    let none: Option<&[&str]> = Some(&[]);
    check(
        numbers(),
        &[
            ("", none),
            ("", none),
            ("7", Some(&["7"])),
            ("", none),
            ("1 2\n34", Some(&["1", "2", "34"])),
            ("", none),
            (" \n ", none),
            ("", none),
            ("x", None),
            ("", none),
            ("\0", None),
            ("", none),
            ("é", None),
            ("", none),
            (" 5 ", Some(&["5"])),
        ],
    );
    // An expression cannot be empty, so the empty text is an error each time.
    check(
        adze_example::arithmetic::grammar::language(),
        &[
            ("1 - 2", Some(&["1", "2"])),
            ("", None),
            ("3", Some(&["3"])),
            ("", None),
            (" ", None),
            ("3 * 4", Some(&["3", "4"])),
        ],
    );
}

#[test]
fn test_empty_input_never_claims_reused_nodes_from_the_text_before_it() {
    let mut parser = IncrementalParser::new();
    parser.set_language(numbers()).unwrap();
    for (before, after) in [("", "1 2"), ("1 2", "")] {
        let root = parser.parse(before, None).root.unwrap();
        let tree = Tree::new(root, numbers(), before.as_bytes());
        let result = parser.parse(after, Some(&tree));
        let status = parser.last_parse_status();
        assert_eq!(status.reused_node_count, 0, "{before:?} to {after:?}");
        assert!(status.full_reparse_fallback, "{before:?} to {after:?}");
        assert_eq!(digits(&result, after).join(" "), after);
    }
}
