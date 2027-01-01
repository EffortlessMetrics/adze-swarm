//! Every way around an engine tree leads to the same nodes.
#![cfg(feature = "build_parsers")]

use adze_engine::abi::{TSInputEdit, TSPoint};
use adze_engine::generated::Generated;
use adze_engine::view::{self, Found, Node, Shape, Tree};

#[expect(
    dead_code,
    reason = "the other test of this language needs its pointer"
)]
#[path = "engine_language/json.rs"]
mod json;

fn language() -> Generated {
    // SAFETY: Adze's generator wrote this language.
    unsafe { Generated::new(&json::LANGUAGE) }
}

fn parse(text: &str) -> Tree {
    view::parse_generated(language(), text, None, None).unwrap()
}

type Facts = (usize, u16, u16, u16, usize, usize);

fn facts(node: Node<'_>) -> Facts {
    (
        node.id(),
        node.symbol(),
        node.alias(),
        node.field(),
        node.start_byte(),
        node.end_byte(),
    )
}

/// All nodes, parents first, each with its parent and its number there.
fn walk(tree: &Tree, shape: Shape) -> Vec<(Node<'_>, Option<(Node<'_>, usize)>)> {
    let mut nodes = Vec::new();
    let mut open = vec![(tree.root(), None)];
    while let Some((node, parent)) = open.pop() {
        nodes.push((node, parent));
        let children: Vec<_> = (node.children(shape).enumerate())
            .map(|(index, child)| (child, Some((node, index))))
            .collect();
        open.extend(children.into_iter().rev());
    }
    nodes
}

fn check(text: &str) {
    let tree = parse(text);
    for shape in [Shape::Raw, Shape::Rules, Shape::Visible] {
        let nodes = walk(&tree, shape);
        let mut cursor = tree.root().walk(shape);
        for (position, &(node, parent)) in nodes.iter().enumerate() {
            let what = format!("{text:?} {shape:?} {node:?}");
            assert_eq!(facts(cursor.node()), facts(node), "{what}");
            assert_eq!(cursor.goto_next(), position + 1 < nodes.len(), "{what}");
            assert_eq!(node.child_count(shape), node.children(shape).count());
            let path = node.path(shape);
            assert_eq!(facts(path.node()), facts(node), "{what}");
            let Some((parent, index)) = parent else {
                assert_eq!(node.parent(shape), None);
                assert_eq!(node.next_sibling(shape), None);
                continue;
            };
            assert_eq!(node.parent(shape), Some(parent), "{what}");
            assert_eq!(facts(node.parent(shape).unwrap()), facts(parent), "{what}");
            assert_eq!(parent.index_of(shape, node), Some(index), "{what}");
            let same = |found: Option<Node<'_>>, index: Option<usize>| {
                let expected = index.and_then(|index| parent.children(shape).nth(index));
                assert_eq!(found.map(facts), expected.map(facts), "{what}");
            };
            same(parent.child(shape, index), Some(index));
            same(node.next_sibling(shape), Some(index + 1));
            same(node.prev_sibling(shape), index.checked_sub(1));
            if index == 0 {
                let mut last = parent.path(shape);
                assert!(last.goto_last_child());
                assert_eq!(Some(last.node()), parent.children(shape).last(), "{what}");
                assert!(last.goto_parent());
                assert_eq!(last.node(), parent);
            }
        }
    }
    let wrong =
        (walk(&tree, Shape::Raw).iter()).any(|(node, _)| node.is_error() || node.is_missing());
    assert_eq!(tree.mistake_count() > 0, wrong, "{text:?}");
    let mistakes = tree.mistakes(|| false);
    assert_eq!(mistakes.len(), tree.mistake_count(), "{text:?}");
    for mistake in mistakes {
        assert!(mistake.start <= mistake.end && mistake.end <= text.len());
        if let Found::Token(symbol) = mistake.found {
            assert!(!mistake.expected.contains(&symbol), "{text:?} {mistake:?}");
        }
    }
}

fn random(seed: &mut u64, below: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 20) as usize % below
}

/// Text that often has mistakes, and lists long enough for repetitions in
/// repetitions.
fn random_text(seed: &mut u64) -> String {
    const PARTS: [&str; 14] = [
        "{", "}", "[", "]", ",", ":", "1", "\"a\"", "null", " ", "\n", "/*c*/", "?", "é",
    ];
    let mut text = String::new();
    for _ in 0..random(seed, 12) {
        text.push_str(PARTS[random(seed, PARTS.len())]);
        if random(seed, 4) == 0 {
            let items = vec!["{\"k\": [1, 2]}"; random(seed, 40)];
            text.push_str(&format!("[{}]", items.join(", ")));
        }
    }
    text
}

#[test]
fn every_way_around_the_tree_agrees() {
    for text in [
        "",
        " ",
        "[",
        "{\"a\": 1, \"b\": [true, null]}",
        "[1, 2 3]",
        "}",
    ] {
        check(text);
    }
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..if cfg!(miri) { 3 } else { 60 } {
        check(&random_text(&mut seed));
    }
}

#[test]
fn mistakes_name_what_would_fit() {
    let tree = parse("[1, 2 3]");
    let language = tree.language();
    let found = tree.mistakes(|| false);
    let [mistake] = found.as_slice() else {
        panic!("{found:?}");
    };
    assert_eq!((mistake.start, mistake.end), (6, 7));
    let names: Vec<_> = (mistake.expected.iter())
        .map(|symbol| view::name_of(language, *symbol))
        .collect();
    assert_eq!(names, [",", "]"]);
    assert!(matches!(mistake.found, Found::Token(_)));

    let tree = parse("[1");
    let found = tree.mistakes(|| false);
    assert_eq!((found.len(), found[0].found), (1, Found::End));
    assert_eq!((found[0].start, found[0].end), (2, 2));
    assert!(parse("[1]").mistakes(|| false).is_empty());
}

/// Following the tokens of a mistake with a copy of the parse stack for each of
/// them took minutes here.
#[test]
fn mistakes_take_linear_time() {
    let text = if cfg!(miri) { 100 } else { 1_000_000 };
    let started = std::time::Instant::now();
    for text in ["[".repeat(text), "[1,".repeat(text / 3)] {
        let tree = parse(&text);
        let found = tree.mistakes(|| false);
        let [mistake] = found.as_slice() else {
            panic!("{} mistakes", found.len());
        };
        assert_eq!((mistake.start, mistake.found), (text.len(), Found::End));
        assert!(mistake.expected.len() > 5, "{:?}", mistake.expected);
    }
    let elapsed = started.elapsed();
    eprintln!("{elapsed:?}");
    assert!(elapsed.as_secs() < 30, "{elapsed:?}");
}

#[test]
fn an_edited_tree_gives_the_tree_of_the_new_text() {
    let old = parse("[1, 2, 3]");
    let point = |column| TSPoint { row: 0, column };
    let edited = old.edited(&[TSInputEdit {
        start_byte: 4,
        old_end_byte: 5,
        new_end_byte: 8,
        start_point: point(4),
        old_end_point: point(5),
        new_end_point: point(8),
    }]);
    let text = "[1, null, 3]";
    let new = view::parse_generated(language(), text, Some(&edited), None).unwrap();
    let list = |tree: &Tree| -> Vec<_> {
        (walk(tree, Shape::Rules).iter())
            .map(|(node, _)| (node.symbol(), node.start_byte(), node.end_byte()))
            .collect()
    };
    assert_eq!(list(&new), list(&parse(text)));
    // The old tree is as it was.
    assert_eq!(old.root().end_byte(), 9);
}
