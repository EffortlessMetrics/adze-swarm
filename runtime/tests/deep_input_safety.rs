//! Valid or malformed text must not exhaust the call stack, memory or time.
//!
//! An operator chain nests one tree level per term, so a long line is also
//! a deep tree. Every case here aborted, panicked or ran out of memory
//! before its repair. The small stacks make a recursive walk fail reliably.

#![cfg(feature = "pure-rust")]

use adze::glr_query;
use adze::pure_incremental::{Edit, IncrementalParser, Tree};
use adze::pure_parser::{ParsedNode, Parser, Point};
use adze::query::ast::{NodeTest, PatternChild, PatternNode};
use adze::query::{QueryError, compile_query};
use adze::visitor::{
    StatsVisitor, TransformVisitor, TransformWalker, TreeWalker, Visitor, VisitorAction,
};
use adze_example::arithmetic::grammar;
use adze_ir::{FieldId, Grammar, SymbolId, Token, TokenPattern};

const TERMS: usize = 20_000;

fn with_stack(kib: usize, check: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(kib * 1024)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

fn chain(terms: usize) -> String {
    vec!["1"; terms].join("-")
}

fn parse(source: &str) -> ParsedNode {
    let mut parser = Parser::new();
    parser.set_language(grammar::language()).unwrap();
    let result = parser.parse_string(source);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    result.root.unwrap()
}

fn depth(root: &ParsedNode) -> usize {
    let mut deepest = 0;
    let mut pending = vec![(root, 1)];
    while let Some((node, level)) = pending.pop() {
        deepest = deepest.max(level);
        pending.extend(node.children().iter().map(|child| (child, level + 1)));
    }
    deepest
}

#[test]
fn test_reparse_long_chain_does_not_copy_every_subtree() {
    // Copying each node's subtree needs over 6 GB from about 4,000 terms.
    with_stack(256, || {
        let source = chain(TERMS);
        // Only a parse that accepts a previous tree records what it can keep.
        let mut parser = IncrementalParser::new();
        parser.set_language(grammar::language()).unwrap();
        let root = parser.parse(&source, None).root.unwrap();
        assert!(depth(&root) > TERMS);
        let mut tree = Tree::new(root, grammar::language(), source.as_bytes());
        let origin = Point { row: 0, column: 0 };
        tree.edit(&Edit {
            start_byte: 0,
            old_end_byte: 1,
            new_end_byte: 1,
            start_point: origin,
            old_end_point: origin,
            new_end_point: origin,
        });

        let mut parser = Parser::new();
        parser.set_language(grammar::language()).unwrap();
        let result = parser.parse_string_with_tree(&source, Some(&tree));
        assert!(result.errors.is_empty());
        assert_eq!(result.root.unwrap().end_byte(), source.len());

        let mut parser = IncrementalParser::new();
        parser.set_language(grammar::language()).unwrap();
        let result = parser.parse(&source, Some(&tree));
        assert!(result.errors.is_empty());
        let nodes = parser.last_parse_status().reused_node_count;
        assert!(nodes > TERMS * 3, "{nodes}");
    });
}

#[derive(Default)]
struct Trace(Vec<String>);

impl Visitor for Trace {
    fn enter_node(&mut self, node: &ParsedNode) -> VisitorAction {
        self.0.push(format!("+{}", node.start_byte()));
        match node.start_byte() {
            2 if node.child_count() > 0 => VisitorAction::SkipChildren,
            4 => VisitorAction::Stop,
            _ => VisitorAction::Continue,
        }
    }
    fn leave_node(&mut self, node: &ParsedNode) {
        self.0.push(format!("-{}", node.start_byte()));
    }
    fn visit_leaf(&mut self, _: &ParsedNode, text: &str) {
        self.0.push(text.to_string());
    }
    fn visit_error(&mut self, _: &ParsedNode) {
        self.0.push("error".to_string());
    }
}

struct Text;

impl TransformVisitor for Text {
    type Output = String;
    fn transform_node(&mut self, _: &ParsedNode, children: Vec<String>) -> String {
        format!("({})", children.join(" "))
    }
    fn transform_leaf(&mut self, _: &ParsedNode, text: &str) -> String {
        text.to_string()
    }
    fn transform_error(&mut self, _: &ParsedNode) -> String {
        "error".to_string()
    }
}

struct Leaves;

impl TransformVisitor for Leaves {
    type Output = usize;
    fn transform_node(&mut self, _: &ParsedNode, children: Vec<usize>) -> usize {
        children.into_iter().sum()
    }
    fn transform_leaf(&mut self, _: &ParsedNode, _: &str) -> usize {
        1
    }
    fn transform_error(&mut self, _: &ParsedNode) -> usize {
        0
    }
}

fn node(start: usize, end: usize, children: Vec<ParsedNode>) -> ParsedNode {
    ParsedNode::builder(1, children, start, end).build()
}

#[test]
fn test_walkers_keep_visit_order_and_actions() {
    let error = ParsedNode::builder(1, vec![], 1, 2).is_error(true).build();
    // Skip the children at 2, report the error, stop the walk at 4.
    let root = node(
        0,
        6,
        vec![
            node(0, 1, vec![]),
            error,
            node(2, 4, vec![node(3, 4, vec![])]),
            node(4, 5, vec![node(4, 5, vec![])]),
            node(5, 6, vec![]),
        ],
    );
    let source = b"abcdef";
    let mut trace = Trace::default();
    TreeWalker::new(source).walk(&root, &mut trace);
    assert_eq!(trace.0, ["+0", "+0", "a", "-0", "error", "+2", "-2", "+4"]);
    assert_eq!(
        TransformWalker::new(source).walk(&root, &mut Text),
        "(a error (d) (e) f)"
    );
}

#[test]
fn test_walkers_visit_a_deep_tree_on_a_small_stack() {
    with_stack(256, || {
        let source = chain(TERMS);
        let root = parse(&source);
        let mut stats = StatsVisitor::default();
        TreeWalker::new(source.as_bytes()).walk(&root, &mut stats);
        assert!(stats.max_depth > TERMS, "{}", stats.max_depth);
        let leaves = TransformWalker::new(source.as_bytes()).walk(&root, &mut Leaves);
        assert_eq!(leaves, TERMS * 2 - 1);
    });
}

#[test]
fn test_error_display_accepts_a_line_wider_than_a_format_width() {
    // A formatting width above 65,535 panics.
    let source = format!("{} 1", "9".repeat(70_000));
    let document = grammar::parse_document(&source).unwrap();
    let diagnostic = document.diagnostics().first().expect("a second number");
    let text = diagnostic.display_with_source(&source).to_string();
    let marker = text.lines().last().unwrap();
    assert_eq!(marker.find('^'), Some(diagnostic.start_byte));
    assert!(diagnostic.start_byte > usize::from(u16::MAX));
}

fn letters() -> Grammar {
    let mut grammar = Grammar::new("letters".to_string());
    for (id, name) in [(1, "a"), (2, "b"), (3, "c")] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.to_string(),
                pattern: TokenPattern::String(name.to_string()),
                fragile: false,
            },
        );
    }
    grammar
}

fn nested_pattern(levels: usize) -> String {
    format!("{}{}", "(a ".repeat(levels), ")".repeat(levels))
}

#[test]
fn test_query_nesting_is_bounded_before_the_stack() {
    with_stack(2048, || {
        let grammar = letters();
        let query = compile_query(&nested_pattern(128), &grammar).unwrap();
        // The limit applies per pattern, not to the sum of siblings.
        let siblings = format!("(a {})", "(a (a)) ".repeat(300));
        compile_query(&siblings, &grammar).unwrap();

        let mut tree = None;
        for _ in 0..128 {
            tree = Some(query_node(1, tree.into_iter().collect()));
        }
        let matches = adze::query::matcher::QueryMatcher::new(&query).matches(&tree.unwrap());
        assert_eq!(matches.len(), 1);

        // A bare node counts as a level, as a child and as a field value.
        let bare = |levels: usize, leaf: &str| {
            format!("{}{leaf}{}", "(a ".repeat(levels), ")".repeat(levels))
        };
        compile_query(&bare(127, "a"), &grammar).unwrap();
        for leaf in ["a", "f: a"] {
            let error = compile_query(&bare(128, leaf), &grammar).unwrap_err();
            assert!(error.to_string().contains("128 levels"), "{leaf}: {error}");
        }

        for levels in [129, 100_000] {
            let error = compile_query(&nested_pattern(levels), &grammar).unwrap_err();
            let QueryError::SyntaxError { position, message } = error else {
                panic!("expected a syntax error")
            };
            assert_eq!(position, "(a ".len() * 128 + 1);
            assert!(message.contains("128 levels"), "{message}");
        }
    });
}

// Windows gives a program's main thread 1 MiB and debug frames there are larger,
// so reading a query has to stay well below the 2 MiB of a test thread.
#[test]
fn test_reading_every_kind_of_nested_pattern_needs_little_stack() {
    with_stack(1280, || {
        let grammar = letters();
        for (open, close) in [("(a ", ")"), ("(a f: ", ")"), ("[", "]"), ("[f: ", "]")] {
            let query = |levels| format!("{}(a){}", open.repeat(levels), close.repeat(levels));
            compile_query(&query(127), &grammar).unwrap();
            let error = compile_query(&query(128), &grammar).unwrap_err();
            assert!(error.to_string().contains("128 levels"), "{open}: {error}");
        }
        let groups = |levels| format!("(a {}(a) (a){})", "(".repeat(levels), ")".repeat(levels));
        compile_query(&groups(126), &grammar).unwrap();
        let error = compile_query(&groups(127), &grammar).unwrap_err();
        assert!(error.to_string().contains("128 levels"), "{error}");
    });
}

#[test]
fn test_forest_query_nesting_is_bounded_before_the_stack() {
    with_stack(2048, || {
        let grammar = letters();
        let parse = |text: &str| glr_query::QueryParser::new(&grammar, text).parse();
        parse(&nested_pattern(128)).unwrap();
        parse(&format!("(a {})", "(a (a)) ".repeat(300))).unwrap();
        for levels in [129, 100_000] {
            assert!(matches!(
                parse(&nested_pattern(levels)),
                Err(glr_query::QueryError::ExpectedCloseParen(at)) if at == "(a ".len() * 128
            ));
        }
    });
}

#[test]
fn test_forest_query_reads_multibyte_text() {
    let grammar = letters();
    let parse = |text: &str| glr_query::QueryParser::new(&grammar, text).parse();
    // Character counts used as byte offsets split the last scalar here.
    for name in ["aé", "é", "a界"] {
        assert!(matches!(
            parse(&format!("({name})")),
            Err(glr_query::QueryError::UnknownNodeType(found)) if found == name
        ));
    }
    let query = parse("; é\n(a) @naïve\n(b) ; 界").unwrap();
    assert_eq!(query.patterns.len(), 2);
    assert_eq!(query.capture_names.get("naïve"), Some(&0));
}

#[test]
fn test_forest_query_optional_children_do_not_multiply() {
    let grammar = letters();
    let leaf = |symbol| glr_query::Subtree {
        symbol: SymbolId(symbol),
        children: vec![],
        start_byte: 0,
        end_byte: 0,
    };
    let mut tree = leaf(1);
    tree.children = vec![leaf(2); 60];
    // Without the final `c`, every choice of 20 out of 60 would be tried.
    let text = format!("(a {} (c))", "(b)? ".repeat(20));
    let query = glr_query::QueryParser::new(&grammar, &text)
        .parse()
        .unwrap();
    let cursor = glr_query::QueryCursor::new();
    assert_eq!(cursor.matches(&query, &tree).count(), 0);
    tree.children.push(leaf(3));
    assert_eq!(cursor.matches(&query, &tree).count(), 1);
}

#[test]
fn test_forest_query_retries_a_required_child_after_a_longer_run() {
    let grammar = letters();
    let node = |symbol, children| glr_query::Subtree {
        symbol: SymbolId(symbol),
        children,
        start_byte: 0,
        end_byte: 0,
    };
    // Taking the second `a` as the required child fails, because `(b)+`
    // must follow it directly. The third one fits.
    let children = [1, 1, 1, 2].map(|symbol| node(symbol, vec![])).to_vec();
    let query = glr_query::QueryParser::new(&grammar, "(b (a)+ (a) (b)+)")
        .parse()
        .unwrap();
    let cursor = glr_query::QueryCursor::new();
    assert_eq!(cursor.matches(&query, &node(2, children)).count(), 1);
}

#[test]
fn test_wide_queries_match_on_a_small_stack() {
    with_stack(256, || {
        let grammar = letters();
        let optional = "(b)? ".repeat(TERMS);

        let forest_leaf = glr_query::Subtree {
            symbol: SymbolId(1),
            children: vec![],
            start_byte: 0,
            end_byte: 0,
        };
        let query = glr_query::QueryParser::new(&grammar, &format!("(a {optional})"))
            .parse()
            .unwrap();
        let cursor = glr_query::QueryCursor::new();
        assert_eq!(cursor.matches(&query, &forest_leaf).count(), 1);

        let query = compile_query(&format!("(a {optional} (c) @last)"), &grammar).unwrap();
        let mut root = query_node(1, vec![]);
        let matcher = adze::query::matcher::QueryMatcher::new(&query);
        assert!(matcher.matches(&root).is_empty());
        root.children.push(query_node(3, vec![]));
        let matches = matcher.matches(&root);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 1);
    });
}

fn query_node(
    symbol: u16,
    children: Vec<adze::parser_v4::ParseNode>,
) -> adze::parser_v4::ParseNode {
    adze::parser_v4::ParseNode {
        symbol: SymbolId(symbol),
        symbol_id: SymbolId(symbol),
        start_byte: 0,
        end_byte: 1,
        field_name: None,
        alias_symbol_id: None,
        children,
    }
}

/// Pattern nodes owned through `children` and through `fields`.
fn owned_pattern_nodes(node: &PatternNode) -> (usize, usize) {
    let (mut sequenced, mut mirrored) = (1, 0);
    let branches: &[PatternChild] = match &node.test {
        NodeTest::OneOf(branches) => branches,
        _ => &[],
    };
    let children = node
        .children
        .iter()
        .chain(branches)
        .filter_map(|child| match child {
            PatternChild::Node(node) => Some(node),
            PatternChild::Field { node, .. } => Some(node.as_ref()),
            PatternChild::Token(_) | PatternChild::Anchor => None,
        });
    for child in children {
        let (nodes, copies) = owned_pattern_nodes(child);
        sequenced += nodes;
        mirrored += copies;
    }
    for field in node.fields.values() {
        let (nodes, copies) = owned_pattern_nodes(field);
        mirrored += nodes + copies;
    }
    (sequenced, mirrored)
}

#[test]
fn test_nested_field_patterns_do_not_double_per_level() {
    with_stack(2048, || {
        let mut grammar = letters();
        grammar.fields.insert(FieldId(0), "f".to_string());
        let nested = |fields: usize| {
            let text = format!("{}(a){}", "(a f: ".repeat(fields), ")".repeat(fields));
            compile_query(&text, &grammar).unwrap()
        };
        // Each field keeps one copy of its own subtree: 10 + 9 + ... + 1.
        assert_eq!(owned_pattern_nodes(&nested(10).patterns[0].root), (11, 55));
        // A list between the fields adds one node per level.
        let text = format!("{}(a){}", "(a f: [".repeat(10), "])".repeat(10));
        let listed = compile_query(&text, &grammar).unwrap();
        assert_eq!(owned_pattern_nodes(&listed.patterns[0].root), (21, 110));

        // `children` is the complete pattern. A field's own fields are there
        // and not in its mirror, which is still a usable pattern.
        let query = nested(2);
        let root = &query.patterns[0].root;
        let field = |node: &PatternNode| match node.children.as_slice() {
            [PatternChild::Field { name, node }] if name == "f" => node.as_ref().clone(),
            other => panic!("expected one field `f`, got {other:?}"),
        };
        assert_eq!(field(&field(root)).symbol, SymbolId(1));
        assert!(root.fields["f"].fields.is_empty());
        assert_eq!(field(&root.fields["f"]).symbol, SymbolId(1));

        let deepest = nested(127);
        assert_eq!(
            owned_pattern_nodes(&deepest.patterns[0].root),
            (128, 127 * 128 / 2)
        );
        let mut tree = query_node(1, vec![]);
        for _ in 0..127 {
            tree.field_name = Some("f".to_string());
            tree = query_node(1, vec![tree]);
        }
        let matcher = adze::query::matcher::QueryMatcher::new(&deepest);
        assert_eq!(matcher.matches(&tree).len(), 1);
    });
}

#[test]
fn test_forest_query_drops_captures_of_failed_attempts() {
    let grammar = letters();
    let tree = |symbol, start_byte, children| glr_query::Subtree {
        symbol: SymbolId(symbol),
        children,
        start_byte,
        end_byte: start_byte,
    };
    // Only the second `b` contains a `c`.
    let root = tree(
        1,
        0,
        vec![tree(2, 1, vec![]), tree(2, 2, vec![tree(3, 2, vec![])])],
    );
    let query = glr_query::QueryParser::new(&grammar, "(a (b (c)) @found)")
        .parse()
        .unwrap();
    let matches: Vec<_> = glr_query::QueryCursor::new()
        .matches(&query, &root)
        .collect();
    assert_eq!(matches.len(), 1);
    let starts: Vec<_> = matches[0]
        .captures
        .iter()
        .map(|capture| capture.subtree.start_byte)
        .collect();
    assert_eq!(starts, [2]);
}

#[cfg(feature = "serialization")]
mod serialization {
    use super::*;
    use adze::serialization::{
        BinaryDecodeError, BinarySerializer, CompactSerializer, SExpressionSerializer,
        TreeSerializer, node_to_json, parse_sexpr, tree_to_json,
    };

    #[test]
    fn test_text_and_binary_writers_accept_a_deep_tree() {
        with_stack(256, || {
            let source = chain(TERMS);
            let tree = Tree::new(parse(&source), grammar::language(), source.as_bytes());
            let text = SExpressionSerializer::new(source.as_bytes()).serialize_tree(&tree);
            assert_eq!(text.matches('(').count(), text.matches(')').count());
            assert_eq!(text.matches("\"1\"").count(), TERMS);
            let binary = BinarySerializer::new().serialize_tree(&tree);
            assert_eq!(
                binary.deserialize().unwrap_err(),
                BinaryDecodeError::DepthLimitExceeded(4096)
            );
        });
    }

    #[test]
    fn test_binary_writer_keeps_every_child_of_a_wide_node() {
        // The count is 16 bits. It wrapped, so the decoder rejected or
        // misread the tree. 65,535 is also the marker for a longer count.
        for width in [0, 1, 65_534, 65_535, 65_536, 65_537, 200_000] {
            let list = node(
                0,
                width,
                (0..width).map(|i| node(i, i + 1, vec![])).collect(),
            );
            // A sibling after the list shows where the decoder resumed.
            let last = node(width, width + 1, vec![]);
            let root = node(0, width + 1, vec![list, last]);
            let tree = Tree::new(root, grammar::language(), b"");
            let root = BinarySerializer::new()
                .serialize_tree(&tree)
                .deserialize()
                .unwrap();
            let [list, last] = &root.children[..] else {
                panic!("{} children", root.children.len());
            };
            assert_eq!(list.children.len(), width);
            for (i, child) in list.children.iter().enumerate() {
                assert_eq!((child.start_byte, child.end_byte), (i, i + 1));
            }
            assert_eq!(last.start_byte, width);
        }
    }

    #[test]
    fn test_json_writers_refuse_only_past_the_depth_limit() {
        with_stack(2048, || {
            let mut root = node(0, 1, vec![]);
            for _ in 1..1024 {
                root = node(0, 1, vec![root]);
            }
            let accepted = Tree::new(root.clone(), grammar::language(), b"1");
            let refused = Tree::new(node(0, 1, vec![root]), grammar::language(), b"1");
            let full = TreeSerializer::new(b"1");
            let compact = CompactSerializer::new(b"1");
            assert_eq!(
                full.serialize_tree(&accepted)
                    .unwrap()
                    .matches("\"kind\"")
                    .count(),
                1024
            );
            assert_eq!(
                compact
                    .serialize_tree(&accepted)
                    .unwrap()
                    .matches("\"t\"")
                    .count(),
                1024
            );
            for result in [
                full.serialize_tree(&refused),
                compact.serialize_tree(&refused),
            ] {
                assert!(result.unwrap_err().to_string().contains("1024 levels"));
            }

            // Compact output leaves out unnamed branches, however deep.
            let mut hidden = refused.root.clone();
            hidden.is_named = false;
            let shallow = Tree::new(node(0, 1, vec![hidden]), grammar::language(), b"1");
            let text = compact.serialize_tree(&shallow).unwrap();
            assert_eq!(text.matches("\"t\"").count(), 1);
            assert!(full.serialize_tree(&shallow).is_err());
        });
    }

    #[test]
    fn test_nested_values_refuse_only_past_the_depth_limit() {
        // Comparing and dropping these values recurses once per level.
        with_stack(2048, || {
            let language = grammar::language();
            let serializer = TreeSerializer::new(b"1");
            let mut root = node(0, 1, vec![]);
            for _ in 1..1024 {
                root = node(0, 1, vec![root]);
            }
            let value = tree_to_json(&root, b"1", language).unwrap();
            assert_eq!(value["children"][0]["end_byte"], 1);
            assert_eq!(value, node_to_json(&root, b"1", language).unwrap());
            let serialized = serializer.serialize_node(&root).unwrap();
            assert_eq!(serialized.children[0].end_byte, 1);

            for levels in [1, 200_000] {
                for _ in 0..levels {
                    root = node(0, 1, vec![root]);
                }
                for error in [
                    tree_to_json(&root, b"1", language).unwrap_err(),
                    node_to_json(&root, b"1", language).unwrap_err(),
                    serializer.serialize_node(&root).unwrap_err(),
                ] {
                    assert!(error.to_string().contains("1024 levels"), "{error}");
                }
            }
        });
    }

    #[test]
    fn test_sexpr_reader_refuses_only_past_the_depth_limit() {
        with_stack(2048, || {
            let nested = |levels: usize| "(".repeat(levels) + &")".repeat(levels);
            let text = nested(1024);
            let value = parse_sexpr(&text).unwrap();
            assert_eq!(value.to_canonical_sexpr(), text);
            assert_eq!(value.clone().to_string(), text);
            parse_sexpr(&format!("({})", nested(2).repeat(2000))).unwrap();
            for levels in [1025, 100_000] {
                let error = parse_sexpr(&nested(levels)).unwrap_err();
                assert!(error.contains("at byte 1024"), "{error}");
            }
        });
    }
}
