//! An incremental parse must equal a parse from scratch, whatever was typed.
//!
//! Each case edits a document many times and compares every fact of every
//! node, and every error, with a fresh parse of the same text. Edits are drawn
//! from fragments that open and close quotes, comments and brackets, join and
//! split tokens, and leave the document broken for a while.
#![cfg(feature = "pure-rust")]

use adze::pure_incremental::{Edit, IncrementalParser, Point, Tree};
use adze::pure_parser::{ParseResult, ParsedNode, Parser, TSLanguage};

/// Every public fact of the tree, in source order.
fn assert_same(incremental: &ParseResult, full: &ParseResult, context: &str) {
    let errors = |result: &ParseResult| {
        let facts = result.errors.iter().map(|e| {
            let limit = e.work_limit.map(|limit| limit.completed_iterations);
            (e.position, e.point, e.expected.clone(), e.found, limit)
        });
        facts.collect::<Vec<_>>()
    };
    assert_eq!(errors(incremental), errors(full), "errors: {context}");
    assert_eq!(incremental.root.is_some(), full.root.is_some(), "{context}");
    let mut pending: Vec<_> = incremental.root.iter().zip(&full.root).collect();
    while let Some((new, expected)) = pending.pop() {
        let facts = |node: &ParsedNode| {
            (
                (node.symbol, node.kind().to_string(), node.field_id),
                (node.start_byte, node.end_byte),
                (node.start_point, node.end_point),
                (node.is_extra, node.is_error, node.is_missing, node.is_named),
                node.children.len(),
            )
        };
        assert_eq!(facts(new), facts(expected), "node: {context}");
        pending.extend(new.children.iter().zip(&expected.children));
    }
}

fn count(node: &ParsedNode) -> usize {
    let mut pending = vec![node];
    let mut nodes = 0;
    while let Some(node) = pending.pop() {
        nodes += 1;
        pending.extend(&node.children);
    }
    nodes
}

fn full(language: &'static TSLanguage, source: &str) -> ParseResult {
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    parser.parse_string(source)
}

fn point(source: &str, byte: usize) -> Point {
    let head = &source[..byte];
    let row = head.matches('\n').count() as u32;
    let column = head.len() - head.rfind('\n').map_or(0, |at| at + 1);
    Point {
        row,
        column: column as u32,
    }
}

fn replace(source: &str, start: usize, end: usize, text: &str) -> (String, Edit) {
    let edited = format!("{}{text}{}", &source[..start], &source[end..]);
    let new_end = start + text.len();
    let edit = Edit {
        start_byte: start,
        old_end_byte: end,
        new_end_byte: new_end,
        start_point: point(source, start),
        old_end_point: point(source, end),
        new_end_point: point(&edited, new_end),
    };
    (edited, edit)
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit
    }
}

fn boundary(source: &str, mut at: usize) -> usize {
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Edit `seed` repeatedly and compare each result with a fresh parse.
fn check_edits(name: &str, language: &'static TSLanguage, seed: &str, fragments: &[&str]) {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut parser = IncrementalParser::new();
    parser.set_language(language).unwrap();
    let (mut reused, mut broken, mut clean) = (0, 0, 0);
    for round in 0..120 {
        let mut source = seed.to_string();
        let root = parser.parse(&source, None).root.expect("seed parses");
        let mut tree = Tree::new(root, language, source.as_bytes());
        for _ in 0..40 {
            // Mostly small edits near one another, as when typing.
            let start = boundary(&source, random.below(source.len() + 1));
            let removed = [0, 0, 1, 1, 2, 7][random.below(6)];
            let end = boundary(&source, (start + removed).min(source.len())).max(start);
            let text = match random.below(4) {
                0 => "",
                _ => fragments[random.below(fragments.len())],
            };
            let (edited, edit) = replace(&source, start, end, text);
            let context = format!("{name}: {source:?} -> {edited:?}");
            let expected = full(language, &edited);

            let borrowed = parser.parse(&edited, Some(&tree));
            assert_same(&borrowed, &expected, &context);
            let owned = parser.parse_with_edits(&edited, Some(tree.clone()), &[edit]);
            assert_same(&owned, &expected, &context);

            let status = parser.last_parse_status();
            assert_eq!(status.full_reparse_fallback, status.reused_node_count == 0);
            let nodes = status.reused_node_count;
            // Without a tree there is nothing that the nodes were kept in.
            assert!(owned.root.is_some() || nodes == 0, "{nodes}: {context}");
            reused += usize::from(status.reused_node_count > 0);
            clean += usize::from(expected.errors.is_empty());
            // Half the rounds keep a clean tree. The others type on top of
            // earlier errors.
            if round % 2 == 0 && !expected.errors.is_empty() {
                continue;
            }
            match owned.root {
                Some(new) => {
                    assert!(
                        nodes <= count(&new),
                        "{nodes} of {}: {context}",
                        count(&new)
                    );
                    if source == edited && expected.errors.is_empty() {
                        assert_eq!(nodes, count(&new), "{context}");
                    }
                    source = edited;
                    tree = Tree::new(new, language, source.as_bytes());
                }
                // Keep the last tree, as an editor would, and sometimes keep
                // typing on top of the broken text until it parses again.
                None => {
                    broken += 1;
                    if random.below(3) == 0 {
                        let (repaired, _) = replace(&edited, start, start + text.len(), "");
                        let expected = full(language, &repaired);
                        let result = parser.parse(&repaired, Some(&tree));
                        assert_same(&result, &expected, &context);
                    }
                }
            }
        }
    }
    println!("{name}: 4800 edits, {reused} reused, {clean} clean, {broken} without a tree");
    assert!(reused > 2400, "{name}: only {reused} edits reused anything");
    assert!(clean > 240, "{name}: only {clean} edits stayed valid");
}

macro_rules! edits {
    ($($name:ident: $language:expr, $seed:expr, [$($fragment:expr),* $(,)?];)*) => {$(
        #[test]
        fn $name() {
            check_edits(stringify!($name), $language, $seed, &[$($fragment),*]);
        }
    )*};
}

edits! {
    arithmetic: adze_example::arithmetic::grammar::language(),
        "1 - 2 * 3 - 4\n - 56 * 7 - 8 * 9 * 10", ["1", "23", " ", "\n", "-", "*", " - 4", "* 5 ", "x"];
    nested_brackets: adze_example::typed_ast_contract::mixed::language(),
        "[1+(2)]+(3+[4+5])+6+((7))", ["1", "+", "+2", "(", ")", "[", "]", "(8)+", "+[9]", " "];
    quoted_keys: adze_example::json_like::grammar::language(),
        "{ \"a\": 1,\n \"b c\": 22, \"d\": 3,\n\"é\": 4 }",
        ["\"", "\"x\"", "\"x\": 5", ",", ", ", ":", "1", "\n", " ", "{", "}", "é"];
    delimited_names: adze_example::csv_list::grammar::language(),
        "alpha, beta,\n gamma, d, epsilon", ["a", "b1", ",", ", ", ",z", " ", "\n", "9"];
    lines_and_comments: adze_example::ini_file::grammar::language(),
        "# top\n[one]\na=1\nb = two words\n; note\n[two]\nc=3\n",
        ["\n", "#", "; x\n", "[s]\n", "k=v\n", "=", "]", "[", "a", " ", "\r\n"];
    booleans: adze_example::boolean_expr::grammar::language(),
        "true || false && true\n&& true || false", ["true", "false", " && ", "||", "&", "|", " ", "\n", "t"];
    plain_numbers: adze_example::repetitions::grammar2::language(),
        "1 2 34 5\n6 78 9 10 11", ["1", " ", "\n", " 2", "3 ", "a"];
    optional_numbers: adze_example::repetitions::grammar3::language(),
        "1,, 2,3,\n,4", ["1", ",", " ", "\n", ",,", ",5"];
    optional_parts: adze_example::edit_boundaries::optional_sign::language(),
        "-word", ["d", "o", "do", "-", "a", "do", " "];
    named_fields: &adze_example::fielded_repeat_left_recursion_contract::grammar::LANGUAGE,
        "[abc]", ["a", "b", "xyz", "!", "?", "!?", "[", "]", " "];
}

fn incremental(language: &'static TSLanguage) -> IncrementalParser {
    let mut parser = IncrementalParser::new();
    parser.set_language(language).unwrap();
    parser
}

/// One keystroke in a long document rebuilds a handful of nodes.
#[test]
fn a_small_edit_keeps_almost_every_node() {
    let entries: Vec<_> = (0..2000).map(|i| format!("\"k{i}\": {i}")).collect();
    let object = format!("{{ {} }}", entries.join(",\n"));
    let sum = vec!["12"; 2000].join(" - ");
    for (language, source) in [
        (adze_example::json_like::grammar::language(), object),
        (adze_example::arithmetic::grammar::language(), sum),
    ] {
        let mut parser = incremental(language);
        for from in [10, source.len() / 2, source.len() - 8] {
            let at = from + source[from..].find(|c: char| c.is_ascii_digit()).unwrap();
            let (edited, edit) = replace(&source, at, at, "3");
            let root = parser.parse(&source, None).root.unwrap();
            let tree = Tree::new(root, language, source.as_bytes());
            let result = parser.parse_with_edits(&edited, Some(tree), &[edit]);
            assert_same(&result, &full(language, &edited), "one digit");
            let nodes = count(&result.root.unwrap());
            let reused = parser.last_parse_status().reused_node_count;
            assert!(nodes - reused <= 12, "{reused} of {nodes} reused at {at}");
        }
    }
}

/// A chain of operators nests one level per term.
#[test]
fn a_deep_tree_is_reused_without_recursion() {
    let run = || {
        let language = adze_example::arithmetic::grammar::language();
        let source = vec!["1"; 20_000].join("-");
        let mut parser = incremental(language);
        let root = parser.parse(&source, None).root.unwrap();
        let tree = Tree::new(root, language, source.as_bytes());
        for (start, end, text) in [(0, 1, "2"), (20_000, 20_001, "*"), (39_998, 39_999, "")] {
            let (edited, _) = replace(&source, start, end, text);
            let result = parser.parse(&edited, Some(&tree));
            assert_same(&result, &full(language, &edited), "deep");
        }
    };
    let thread = std::thread::Builder::new().stack_size(256 * 1024);
    thread.spawn(run).unwrap().join().unwrap();
}

#[test]
fn a_tree_that_does_not_match_its_source_or_language_is_not_used() {
    let language = adze_example::arithmetic::grammar::language();
    let mut parser = incremental(language);
    let root = parser.parse("1 - 2", None).root.unwrap();
    let plain = full(language, "1 - 2").root.unwrap();
    let mut other = incremental(adze_example::json_like::grammar::language());
    let foreign = other.parse("{ }", None).root.unwrap();
    let child = root.children[0].clone();
    for (name, tree) in [
        ("another source", Tree::new(root, language, b"1 - 3")),
        ("nothing recorded", Tree::new(plain, language, b"1 - 2")),
        ("another language", Tree::new(foreign, language, b"{ }")),
        ("part of a tree", Tree::new(child, language, b"1 - 2")),
    ] {
        let result = parser.parse("1 - 2 * 3", Some(&tree));
        assert_same(&result, &full(language, "1 - 2 * 3"), name);
        assert!(parser.last_parse_status().full_reparse_fallback, "{name}");
        assert_eq!(parser.last_parse_status().reused_node_count, 0, "{name}");
    }
}

/// Edits that change a decision made just before them: whether an empty node
/// belongs there, or where a token that reached the end of the input stops.
#[test]
fn an_edit_can_change_what_comes_before_it() {
    use adze_example::edit_boundaries::{comment_or_operators, empty_or_tight, optional_sign};
    let sign = optional_sign::language();
    let comment = comment_or_operators::language();
    let tight = empty_or_tight::language();
    for (language, before, after) in [
        (sign, "oab", "doab"),
        (sign, "o", "do"),
        (sign, "do", "o"),
        (sign, "o", "-o"),
        (comment, "/*a*", "/*a*/"),
        (tight, "b", "ab"),
    ] {
        let context = format!("{before} -> {after}");
        let expected = full(language, after);
        let mut parser = incremental(language);
        let seed = parser.parse(before, None);
        assert!(seed.errors.is_empty(), "{context}");
        let tree = Tree::new(seed.root.unwrap(), language, before.as_bytes());
        assert_same(&parser.parse(after, Some(&tree)), &expected, &context);
        let owned = parser.parse_with_edits(after, Some(tree), &[]);
        assert_same(&owned, &expected, &context);
    }
}

/// A scanner can read its column and keep state, so nothing is reused.
#[test]
fn an_external_scanner_forces_a_full_parse() {
    use adze::pure_parser::ExternalScanner;
    use std::ffi::c_void;
    unsafe extern "C" fn declines(_: *mut c_void, _: *mut c_void, _: *const bool) -> bool {
        false
    }
    let language: &'static TSLanguage = Box::leak(Box::new(TSLanguage {
        external_scanner: ExternalScanner {
            scan: Some(declines),
            ..ExternalScanner::default()
        },
        ..*adze_example::arithmetic::grammar::language()
    }));
    let mut parser = incremental(language);
    let root = parser.parse("1 - 2", None).root.unwrap();
    let tree = Tree::new(root, language, b"1 - 2");
    let result = parser.parse("1 - 23", Some(&tree));
    assert_same(&result, &full(language, "1 - 23"), "scanner");
    assert!(parser.last_parse_status().full_reparse_fallback);
}

#[test]
fn a_cancelled_parse_reports_no_reused_tree() {
    let language = adze_example::arithmetic::grammar::language();
    let mut parser = incremental(language);
    let root = parser.parse("1 - 2", None).root.unwrap();
    let tree = Tree::new(root, language, b"1 - 2");
    let cancelled = std::sync::atomic::AtomicBool::new(true);
    parser.set_cancellation_flag(Some(std::sync::Arc::new(cancelled)));
    for source in ["1 - 2", "1 - 23"] {
        let result = parser.parse(source, Some(&tree));
        assert!(result.root.is_none());
        assert_eq!(result.errors.len(), 1);
        assert!(parser.last_parse_status().full_reparse_fallback);
    }
    parser.set_cancellation_flag(None);
}

/// Every field of a node is public. A changed tree may give a tree that does
/// not match the text, but it must not panic.
#[test]
fn a_tree_changed_by_hand_does_not_panic() {
    let language = adze_example::arithmetic::grammar::language();
    let positions = [0, 3, usize::MAX - 1, usize::MAX];
    for (start, end) in positions.iter().flat_map(|a| positions.map(|b| (*a, b))) {
        for place in 0..4 {
            for new in ["1 - 2", "1 - 23", "13 - 2", " 1 - 2", "1 -", ""] {
                let mut parser = IncrementalParser::new();
                parser.set_language(language).unwrap();
                let mut root = parser.parse("1 - 2", None).root.unwrap();
                let mut node = &mut root;
                for _ in 0..place {
                    if !node.children.is_empty() {
                        node = &mut node.children[0];
                    }
                }
                node.start_byte = start;
                node.end_byte = end;
                parser.parse(new, Some(&Tree::new(root, language, b"1 - 2")));
            }
        }
    }
}

/// A bracket left open changes everything after it, so no small node round
/// the edit can stand. Trying many of them costs far more than one parse.
#[test]
fn a_breaking_edit_in_a_deep_tree_costs_a_few_parses() {
    let language = adze_example::lambda_calculus::grammar::language();
    let source = "let a = b in ".repeat(20_000) + "c";
    let mut broken = source.clone();
    broken.insert(source.len() / 2, '(');
    let mut parser = IncrementalParser::new();
    parser.set_language(language).unwrap();
    let first = parser.parse(&source, None);
    let tree = Tree::new(first.root.unwrap(), language, source.as_bytes());
    let fastest = |parse: &mut dyn FnMut()| {
        let times = (0..3).map(|_| {
            let start = std::time::Instant::now();
            parse();
            start.elapsed()
        });
        times.min().unwrap()
    };
    let whole = fastest(&mut || drop(full(language, &broken)));
    let edited = fastest(&mut || drop(parser.parse(&broken, Some(&tree))));
    // This took twelve parses before failed attempts were limited.
    assert!(edited < whole * 6, "{edited:?} against {whole:?}");
}
