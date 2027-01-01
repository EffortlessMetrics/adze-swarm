//! Independent selected-tree witnesses for #878. No tree is passed between
//! parsers. Compare each chosen tree with an explicit, bounded expectation.
use super::{branch_xy, branch_yx, marked};
use adze::document::{AdzeDocument, AdzeNode, ParseOutcome};
use adze::ts_compat::{Language, Node, Parser, Tree};
use std::ops::Range;
use std::sync::Arc;
use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_reference_marked() -> *const ();
    fn tree_sitter_reference_sum() -> *const ();
    fn tree_sitter_reference_one_kw() -> *const ();
    fn tree_sitter_reference_many_kw() -> *const ();
    fn tree_sitter_reference_seq_kw() -> *const ();
    fn tree_sitter_reference_regex_kw() -> *const ();
    fn tree_sitter_reference_named_kw() -> *const ();
}

enum Reference {
    Marked,
    Sum,
    Keyword(unsafe extern "C" fn() -> *const ()),
}

fn reference_language(grammar: Reference) -> tree_sitter::Language {
    let entry = match grammar {
        Reference::Marked => tree_sitter_reference_marked,
        Reference::Sum => tree_sitter_reference_sum,
        Reference::Keyword(entry) => entry,
    };
    // SAFETY: reference.rs statically compiles both generated parsers
    // against the matching runtime header and language function signature.
    unsafe { LanguageFn::from_raw(entry) }.into()
}

fn reference(input: &str, grammar: Reference) -> tree_sitter::Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&reference_language(grammar)).unwrap();
    parser.parse(input, None).unwrap()
}

fn native_view(native: AdzeNode<'_>, node: Node<'_>, source: &str) {
    assert_eq!(native.kind_name(), Some(node.kind()));
    assert_eq!(native.grammar_name(), Some(node.grammar_name()));
    assert_eq!(native.kind_id().0, node.kind_id());
    assert_eq!(native.grammar_id().0, node.grammar_id());
    assert_eq!(
        native.identity().has_alias(),
        node.kind_id() != node.grammar_id()
    );
    assert_eq!(native.byte_range(), node.byte_range());
    assert_eq!(
        native.utf8_text().unwrap(),
        node.utf8_text(source.as_bytes()).unwrap()
    );
    assert_eq!(native.is_named(), node.is_named());
    assert_eq!(native.is_extra(), node.is_extra());
    assert_eq!(native.has_error(), node.has_error());
    assert_eq!(native.is_error() && !native.is_missing(), node.is_error());
    assert_eq!(native.is_missing(), node.is_missing());
    assert_eq!(native.field_name(), node.field_name());
    assert_eq!(native.child_count(), node.child_count());
    let mut cursor = node.walk();
    assert_eq!(cursor.goto_first_child(), node.child_count() != 0);
    for i in 0..node.child_count() {
        let child = native.child(i).unwrap();
        assert_eq!(cursor.node().byte_range(), child.byte_range());
        assert_eq!(cursor.node().grammar_id(), child.grammar_id().0);
        assert_eq!(cursor.field_name(), child.field_name());
        assert_eq!(
            cursor.field_id().map(|id| id.get()),
            child.field_id().map(|id| id.get())
        );
        assert_eq!(cursor.field_id(), node.field_id_for_child(i));
        if let Some(field) = child.field_name() {
            let id = node.language().field_id_for_name(field).unwrap();
            assert_eq!(Some(id), cursor.field_id());
            let by_id = node.child_by_field_id(id.get()).unwrap();
            assert_eq!(by_id.grammar_id(), child.grammar_id().0);
            assert_eq!(by_id.byte_range(), child.byte_range());
            assert_eq!(
                node.child_by_field_name(field).unwrap().byte_range(),
                child.byte_range()
            );
        }
        native_view(child, node.child(i).unwrap(), source);
        assert_eq!(cursor.goto_next_sibling(), i + 1 < node.child_count());
    }
    assert_eq!(cursor.goto_parent(), node.child_count() != 0);
}

fn check_views(doc: &AdzeDocument, language: Language, source: &str) -> Tree {
    let lang = Arc::new(language);
    let projected = Tree::from_document(lang.clone(), doc);
    let mut parser = Parser::new();
    parser.set_language(&lang).unwrap();
    let direct = parser.parse(source, None).unwrap();
    for tree in [&projected, &direct] {
        native_view(doc.tree().root(), tree.root_node(), source);
        assert_eq!(tree.has_errors(), doc.tree().has_errors());
    }
    assert_eq!(
        projected.root_node().to_sexp(),
        direct.root_node().to_sexp()
    );
    direct
}

macro_rules! language {
    ($module:ident) => {
        Language::from_generated(
            stringify!($module),
            &$module::LANGUAGE_DESCRIPTOR_V2,
            &$module::START_IDENTITY,
        )
        .unwrap()
    };
}

#[test]
fn imported_immediate_token() {
    // The anonymous repeated lexical token is hidden in the upstream
    // tree. Adze exposes it as a single anonymous child covering all x's.
    for input in ["!x", "!xxx", "!xxxλ", "! x", "!"] {
        let doc = marked::parse_document(input).unwrap();
        let tree = check_views(&doc, language!(marked), input);
        let native = tree.root_node();
        let other = reference(input, Reference::Marked);
        let ts = other.root_node();
        assert_eq!(native.byte_range(), 0..input.len());
        assert_eq!(ts.byte_range(), native.byte_range());
        assert_eq!(native.kind(), "entry");
        assert_eq!(native.has_error(), ts.has_error());
        assert!(native.is_named() && ts.is_named());
        assert!(!native.is_extra() && !ts.is_extra());
        let bang = ts.child(0).unwrap();
        assert_eq!(
            (bang.kind(), bang.is_named(), bang.byte_range()),
            ("!", false, 0..1)
        );
        // The token before a mistake stays, also when nothing follows it.
        let first = native.child(0).unwrap();
        assert_eq!(
            (first.kind(), first.is_named(), first.byte_range()),
            ("\"!\"", false, 0..1)
        );
        if input != "!" {
            let last = native.child(if input == "! x" { 2 } else { 1 }).unwrap();
            let span = input.find('x').unwrap()..input.rfind('x').unwrap() + 1;
            assert_eq!(
                (last.kind(), last.is_named(), last.byte_range()),
                ("_/[x]+/", false, span)
            );
        }
        let (adze_sexp, ts_sexp, fault) = match input {
            "!x" | "!xxx" => ("(entry)", "(entry)", None),
            "!xxxλ" => (
                "(entry (ERROR))",
                "(entry (ERROR (UNEXPECTED 955)))",
                Some((2, 4..6)),
            ),
            "! x" => (
                "(entry (ERROR))",
                "(entry (ERROR (UNEXPECTED ' ')))",
                Some((1, 1..2)),
            ),
            "!" => ("(entry (MISSING))", "(ERROR)", Some((1, 1..1))),
            _ => unreachable!(),
        };
        assert_eq!(native.to_sexp(), adze_sexp);
        assert_eq!(ts.to_sexp(), ts_sexp);
        if let Some((index, span)) = fault {
            assert_eq!(doc.outcome(), ParseOutcome::Failed);
            assert_eq!(doc.diagnostics()[0].byte_span(), span);
            let problem = native.child(index).unwrap();
            assert_eq!(problem.is_error(), !span.is_empty());
            assert_eq!(problem.is_missing(), span.is_empty());
            assert_eq!(problem.byte_range(), span);
            if span.is_empty() {
                assert!(ts.is_error() && !ts.is_missing());
                assert_eq!((native.child_count(), ts.child_count()), (2, 1));
            } else {
                let error = ts.child(1).unwrap();
                assert!(error.is_error() && !error.is_missing());
                assert_eq!(error.byte_range(), span);
                assert_eq!((native.child_count(), ts.child_count()), (3, 2));
            }
        } else {
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            assert!(doc.diagnostics().is_empty());
            assert_eq!((native.child_count(), ts.child_count()), (2, 1));
        }
    }
}

// The grammar admits both associations. Each parser has a deterministic
// tie-break for these inputs, not a shared promise about ambiguous grammars.
#[derive(Clone, Copy)]
enum Engine {
    Adze,
    Upstream,
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    kind: String,
    grammar: String,
    field: Option<String>,
    span: Range<usize>,
    named: bool,
    children: usize,
}

fn sum_expectation(input: &str, engine: Engine) -> (Vec<Row>, String) {
    let mut rows = vec![Row {
        kind: "source_file".to_owned(),
        grammar: "source_file".to_owned(),
        field: None,
        span: 0..input.len(),
        named: true,
        children: 1,
    }];
    fn expr(
        input: &str,
        engine: Engine,
        rows: &mut Vec<Row>,
        span: Range<usize>,
        field: &'static str,
    ) -> String {
        let atom = span.len() == 1;
        rows.push(Row {
            kind: "sum".to_owned(),
            grammar: "sum".to_owned(),
            field: Some(field.to_owned()),
            span: span.clone(),
            named: true,
            children: if atom { 1 } else { 3 },
        });
        if atom {
            let (visible, original, label) = match &input[span.clone()] {
                "x" => ("sum", "letter_x", "char_x"),
                "y" => ("source_file", "letter_y", "char_y"),
                _ => panic!("unexpected atom"),
            };
            // The upstream generator folds a single-use alias into its
            // symbol name. Its original ID still differs from its kind ID.
            let grammar = match engine {
                Engine::Adze => original,
                Engine::Upstream => visible,
            };
            rows.push(Row {
                kind: visible.to_owned(),
                grammar: grammar.to_owned(),
                field: Some(label.to_owned()),
                span,
                named: true,
                children: 0,
            });
            return format!("(sum {label}: ({visible}))");
        }
        let (split, plus) = match engine {
            Engine::Adze => (span.start + 1, "plus"),
            Engine::Upstream => (span.end - 2, "+"),
        };
        let left = expr(input, engine, rows, span.start..split, "left");
        rows.push(Row {
            kind: plus.to_owned(),
            grammar: plus.to_owned(),
            field: None,
            span: split..split + 1,
            named: false,
            children: 0,
        });
        let right = expr(input, engine, rows, split + 1..span.end, "right");
        format!("(sum left: {left} right: {right})")
    }
    let value = expr(input, engine, &mut rows, 0..input.len(), "value");
    (rows, format!("(source_file value: {value})"))
}

fn adze_rows(node: Node<'_>, rows: &mut Vec<Row>) {
    assert!(!node.has_error() && !node.is_error() && !node.is_missing() && !node.is_extra());
    let alias = matches!(node.field_name(), Some("char_x" | "char_y"));
    assert_eq!(node.kind_id() != node.grammar_id(), alias);
    rows.push(Row {
        kind: node.kind().to_owned(),
        grammar: node.grammar_name().to_owned(),
        field: node.field_name().map(str::to_owned),
        span: node.byte_range(),
        named: node.is_named(),
        children: node.child_count(),
    });
    for i in 0..node.child_count() {
        adze_rows(node.child(i).unwrap(), rows);
    }
}

fn upstream_rows(node: tree_sitter::Node<'_>, field: Option<&str>, rows: &mut Vec<Row>) {
    assert!(!node.has_error() && !node.is_error() && !node.is_missing() && !node.is_extra());
    assert_eq!(
        node.kind_id() != node.grammar_id(),
        matches!(field, Some("char_x" | "char_y"))
    );
    rows.push(Row {
        kind: node.kind().to_owned(),
        grammar: node.grammar_name().to_owned(),
        field: field.map(str::to_owned),
        span: node.byte_range(),
        named: node.is_named(),
        children: node.child_count(),
    });
    let mut cursor = node.walk();
    assert_eq!(cursor.goto_first_child(), node.child_count() != 0);
    for i in 0..node.child_count() {
        let name = node.field_name_for_child(i as u32);
        let child = node.child(i).unwrap();
        assert_eq!(cursor.node(), child);
        assert_eq!(cursor.field_name(), name);
        if let Some(label) = name {
            assert_eq!(node.child_by_field_name(label), Some(child));
            let id = node.language().field_id_for_name(label).unwrap();
            assert_eq!(Some(id), cursor.field_id());
            assert_eq!(node.child_by_field_id(id.get()), Some(child));
        }
        upstream_rows(child, name, rows);
        assert_eq!(cursor.goto_next_sibling(), i + 1 < node.child_count());
    }
    assert_eq!(cursor.goto_parent(), node.child_count() != 0);
}

fn compare_sum(input: &str, ambiguous: bool) {
    let other = reference(input, Reference::Sum);
    let ts = other.root_node();
    let mut upstream = Vec::new();
    upstream_rows(ts, None, &mut upstream);
    assert_eq!(
        (upstream, ts.to_sexp()),
        sum_expectation(input, Engine::Upstream)
    );
    for (doc, language) in [
        (
            branch_xy::parse_document(input).unwrap(),
            language!(branch_xy),
        ),
        (
            branch_yx::parse_document(input).unwrap(),
            language!(branch_yx),
        ),
    ] {
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty());
        assert_eq!(doc.ambiguities().len(), usize::from(ambiguous));
        let tree = check_views(&doc, language, input);
        let root = tree.root_node();
        let mut rows = Vec::new();
        adze_rows(root, &mut rows);
        assert_eq!((rows, root.to_sexp()), sum_expectation(input, Engine::Adze));
        assert_eq!(ts.to_sexp() != root.to_sexp(), ambiguous);
    }
}

/// The same code for both bindings, in the forms that published programs use.
macro_rules! program {
    ($module:ident, $binding:path) => {
        mod $module {
            use std::collections::HashMap;
            use $binding::{InputEdit, Language, Node, Parser, Point, Range, Tree};

            // The text outlives the node, and the nodes outlive the cursor.
            fn kind<'tree>(node: Node<'tree>) -> &'tree str {
                node.kind()
            }

            fn named<'tree>(tree: &'tree Tree) -> Vec<Node<'tree>> {
                let mut cursor = tree.walk();
                let children = tree.root_node().named_children(&mut cursor);
                assert_eq!(children.len(), tree.root_node().named_child_count());
                children.collect()
            }

            // Callers pass text and bytes, and do arithmetic with positions.
            pub fn parse(language: &Language, text: &str) -> Tree {
                let mut parser = Parser::new();
                parser.set_language(language).expect("language");
                let tree = parser.parse(text, None).unwrap();
                let end: Point = tree.root_node().end_position();
                let line = text.rfind('\n').map_or(0, |newline| newline + 1);
                let row = text.bytes().filter(|byte| *byte == b'\n').count();
                assert_eq!(end, Point::new(row, text.len() - line));
                let bytes: Vec<u8> = text.bytes().collect();
                let again = parser.parse(&bytes, Some(&tree)).unwrap();
                assert_eq!(lines(&again), lines(&tree));
                tree
            }

            // The ranges that change when `new` takes the place of `old`.
            pub fn changes(language: &Language, old: &str, new: &str) -> Vec<String> {
                let mut tree = parse(language, old);
                tree.edit(&InputEdit {
                    start_byte: 0,
                    old_end_byte: old.len(),
                    new_end_byte: new.len(),
                    start_position: Point::new(0, 0),
                    old_end_position: Point::new(0, old.len()),
                    new_end_position: Point::new(0, new.len()),
                });
                let ranges = tree.changed_ranges(&parse(language, new));
                let count = ranges.len();
                let ranges: Vec<Range> = ranges.collect();
                assert_eq!(ranges.len(), count);
                ranges.iter().map(|range| format!("{range:?}")).collect()
            }

            pub fn lines(tree: &Tree) -> Vec<String> {
                let root = tree.root_node();
                let mut lines = Vec::new();
                let mut parents = HashMap::new();
                let mut stack = named(tree);
                while let Some(node) = stack.pop() {
                    let mut cursor = node.walk();
                    let fields = ["left", "right", "char_x", "value"].map(|name| {
                        let by_name: Vec<_> =
                            node.children_by_field_name(name, &mut cursor).collect();
                        let id = tree.language().field_id_for_name(name).unwrap();
                        let by_id: Vec<_> = node.children_by_field_id(id, &mut cursor).collect();
                        assert_eq!(by_name, by_id);
                        by_name.len()
                    });
                    for child in node.children(&mut node.walk()) {
                        assert!(parents.insert(child.id(), node).is_none());
                    }
                    let children: Vec<_> = node
                        .named_children(&mut cursor)
                        .enumerate()
                        .map(|(i, child)| (kind(child), node.field_name_for_named_child(i as u32)))
                        .collect();
                    let mut way = Vec::new();
                    let mut at = root;
                    while let Some(next) = at.child_with_descendant(node) {
                        way.push(next.byte_range());
                        at = next;
                        if at == node {
                            break;
                        }
                    }
                    lines.push(format!("{node:?} {fields:?} {children:?} {way:?}"));
                    stack.extend(node.named_children(&mut cursor));
                }
                lines
            }
        }
    };
}
program!(through_adze, adze::ts_compat);
program!(through_upstream, tree_sitter);

#[test]
fn one_program_reads_both_trees_alike() {
    for source in ["x", "y", "x+y", "y+x"] {
        let language = reference_language(Reference::Sum);
        let upstream = through_upstream::lines(&through_upstream::parse(&language, source));
        assert!(upstream.len() > source.len());
        for (doc, language) in [
            (
                branch_xy::parse_document(source).unwrap(),
                language!(branch_xy),
            ),
            (
                branch_yx::parse_document(source).unwrap(),
                language!(branch_yx),
            ),
        ] {
            for tree in [
                through_adze::parse(&language, source),
                Tree::from_document(&language, &doc),
            ] {
                assert_eq!(through_adze::lines(&tree), upstream, "{source}");
            }
        }
    }
}

#[test]
fn changed_ranges_agree() {
    let reference = reference_language(Reference::Sum);
    let sources = ["x", "y", "x+y", "y+x"];
    let mut count = 0;
    for old in sources {
        for new in sources {
            let upstream = through_upstream::changes(&reference, old, new);
            count += upstream.len();
            for language in [language!(branch_xy), language!(branch_yx)] {
                let ours = through_adze::changes(&language, old, new);
                assert_eq!(ours, upstream, "{old} {new}");
            }
        }
    }
    assert!(count >= 12, "only {count} ranges");
}

#[test]
fn alias_and_field_identity() {
    for source in ["x", "y", "x+y", "y+x"] {
        compare_sum(source, false);
    }
}

#[test]
fn selected_sum_grouping() {
    for source in ["x+y+x", "y+x+y"] {
        compare_sum(source, true);
    }
}

// The visible names of the two aliases duplicate real rules. A match
// against just the kind, or the first child of the parent, is insufficient.
// Ask each parser about its own tree in its own query syntax.
#[test]
fn queries_select_aliased_fields_and_the_chosen_grouping() {
    use adze::query::{DocumentQueryError, QueryError, compile_query_for_document};
    use tree_sitter::StreamingIterator;

    for (input, field, visible, original, adze_ranges, upstream_ranges) in [
        (
            "x+y+x",
            "char_x",
            "sum",
            "letter_x",
            vec![0..1, 4..5],
            vec![0..1, 4..5],
        ),
        (
            "x+y+x",
            "char_y",
            "source_file",
            "letter_y",
            vec![2..3],
            vec![2..3],
        ),
        ("y+x", "char_x", "sum", "letter_x", vec![2..3], vec![2..3]),
        (
            "y+x",
            "char_y",
            "source_file",
            "letter_y",
            vec![0..1],
            vec![0..1],
        ),
        ("x", "char_y", "source_file", "letter_y", vec![], vec![]),
        ("x+y+x", "left", "sum", "sum", vec![0..1], vec![0..3]),
        ("x+y+x", "right", "sum", "sum", vec![2..5], vec![4..5]),
    ] {
        let grouping = matches!(field, "left" | "right");
        let surround = |inner: String| {
            if grouping {
                format!("(source_file value: {inner})")
            } else {
                inner
            }
        };

        let tree = reference(input, Reference::Sum);
        assert!(!tree.root_node().has_error());
        let pattern = surround(format!("(sum {field}: ({visible}) @part)"));
        let query = tree_sitter::Query::new(&tree.language(), &pattern).unwrap();
        let mut cursor = tree_sitter::QueryCursor::new();
        let mut matches = cursor.matches(&query, tree.root_node(), input.as_bytes());
        let mut actual = Vec::new();
        while let Some(m) = matches.next() {
            let [capture] = m.captures else {
                panic!("expected one part per match")
            };
            assert_eq!(query.capture_names()[capture.index as usize], "part");
            assert_eq!(capture.node.kind(), visible);
            assert_eq!(
                capture.node.parent().unwrap().child_by_field_name(field),
                Some(capture.node)
            );
            actual.push(capture.node.byte_range());
        }
        assert_eq!(actual, upstream_ranges, "upstream {input} {pattern}");

        // The same pattern finds the same kinds here.
        for doc in [
            branch_xy::parse_document(input).unwrap(),
            branch_yx::parse_document(input).unwrap(),
        ] {
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            if !grouping {
                let hidden = format!("(sum {field}: ({original}) @part)");
                assert!(matches!(compile_query_for_document(&hidden, &doc),
                    Err(DocumentQueryError::Query(QueryError::UndefinedNodeType(kind)))
                    if kind == original));
            }
            let query = compile_query_for_document(&pattern, &doc)
                .unwrap_or_else(|error| panic!("{input} {pattern}: {error:?}"));
            let mut actual = Vec::new();
            for m in query.matches_document(&doc).unwrap().iter() {
                let [capture] = m.captures.as_slice() else {
                    panic!("expected one part per match")
                };
                assert_eq!(query.capture_names()[capture.index as usize], "part");
                let node = doc.tree().node(capture.node_id).unwrap();
                assert_eq!(node.kind_name(), Some(visible));
                assert_eq!(node.grammar_name(), Some(original));
                assert_eq!(node.identity().has_alias(), !grouping);
                assert_eq!(node.field_name(), Some(field));
                let parent = node.parent().unwrap();
                assert_eq!(
                    parent.child_by_field_name(field).unwrap().node_id(),
                    node.node_id()
                );
                actual.push(node.byte_range());
            }
            assert_eq!(actual, adze_ranges, "Adze {input} {pattern}");
        }
    }
}

/// Tree-sitter tells where a keyword ends, also if the letters behind it would
/// belong to the same word. Only a token that is a rule accepts them there.
#[test]
fn keywords_end_where_tree_sitter_ends_them() {
    macro_rules! same_keywords {
        ($($module:ident, $entry:ident, $joined:expr;)+) => {$(
            use super::$module;
            for source in ["if hello", "ifhello", "for hello", "forhello", "i hello", "ihello"] {
                let other = reference(source, Reference::Keyword($entry));
                let mut expected = Vec::new();
                let mut pending = vec![other.root_node()];
                while let Some(node) = pending.pop() {
                    let facts = (node.is_error(), node.is_missing(), node.has_error());
                    expected.push((node.kind(), node.byte_range(), facts));
                    let children = (0..node.named_child_count()).rev();
                    pending.extend(children.filter_map(|index| node.named_child(index)));
                }
                let document = $module::parse_document(source).unwrap();
                let tree = Tree::from_document(Arc::new(language!($module)), &document);
                let mut actual = Vec::new();
                let mut pending = vec![tree.root_node()];
                while let Some(node) = pending.pop() {
                    let facts = (node.is_error(), node.is_missing(), node.has_error());
                    actual.push((node.kind(), node.byte_range(), facts));
                    let children = (0..node.named_child_count()).rev();
                    pending.extend(children.filter_map(|index| node.named_child(index)));
                }
                assert_eq!(actual, expected, "{} {source:?}", stringify!($module));
                let accepts = document.outcome() == ParseOutcome::Complete;
                assert_eq!(accepts, !other.root_node().has_error());
                if source == "ifhello" {
                    assert_eq!(accepts, $joined, "{}", stringify!($module));
                }
            }
        )+};
    }
    same_keywords!(
        one_kw, tree_sitter_reference_one_kw, false;
        many_kw, tree_sitter_reference_many_kw, false;
        seq_kw, tree_sitter_reference_seq_kw, false;
        regex_kw, tree_sitter_reference_regex_kw, false;
        named_kw, tree_sitter_reference_named_kw, true;
    );
}
