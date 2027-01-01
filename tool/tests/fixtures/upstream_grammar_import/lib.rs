//! Parse the same source with the imported parser and with Tree-sitter.
#![cfg(test)]

use adze::ambiguity_budget::with_ambiguity_limit;
use adze::document::{AdzeDocument, AdzeNode, NodeId, ParseOutcome};
use adze::glr_parser::SelectionReason;
use adze::query::compile_query_for_document;
use adze::ts_compat::{Language, Tree};
use std::sync::Arc;
use tree_sitter_language::LanguageFn;

macro_rules! imported {
    ($module:ident, $path:literal) => {
        #[allow(warnings, clippy::all)]
        mod $module {
            include!(concat!(env!("OUT_DIR"), $path));
        }
    };
}

imported!(calls, "/grammar_calls/parser_calls.rs");
imported!(stars, "/grammar_stars/parser_stars.rs");
imported!(comments, "/grammar_comments/parser_comments.rs");
imported!(features, "/grammar_features/parser_features.rs");
imported!(tokens, "/grammar_tokens/parser_tokens.rs");
imported!(helpers, "/grammar_helpers/parser_helpers.rs");
imported!(json, "/grammar_json/parser_json.rs");
imported!(again, "/grammar_again/parser_again.rs");
imported!(behind, "/grammar_behind/parser_behind.rs");
imported!(twins, "/grammar_twins/parser_twins.rs");
imported!(lists, "/grammar_lists/parser_lists.rs");
imported!(strays, "/grammar_strays/parser_strays.rs");
imported!(bounds, "/grammar_bounds/parser_bounds.rs");
imported!(breaks, "/grammar_breaks/parser_breaks.rs");
imported!(
    forked_breaks,
    "/grammar_forked_breaks/parser_forked_breaks.rs"
);
imported!(tails, "/grammar_tails/parser_tails.rs");
imported!(forked_tails, "/grammar_forked_tails/parser_forked_tails.rs");
imported!(brackets, "/grammar_brackets/parser_brackets.rs");
imported!(joined, "/grammar_joined/parser_joined.rs");
imported!(keywords, "/grammar_keywords/parser_keywords.rs");
imported!(lines, "/grammar_lines/parser_lines.rs");
imported!(marks, "/grammar_marks/parser_marks.rs");
imported!(notes, "/grammar_notes/parser_notes.rs");
imported!(orders, "/grammar_orders/parser_orders.rs");
imported!(overlap, "/grammar_overlap/parser_overlap.rs");
imported!(parts, "/grammar_parts/parser_parts.rs");
imported!(blocks, "/grammar_blocks/parser_blocks.rs");
imported!(
    forked_blocks,
    "/grammar_forked_blocks/parser_forked_blocks.rs"
);
imported!(readings, "/grammar_readings/parser_readings.rs");
imported!(reserved, "/grammar_reserved/parser_reserved.rs");
imported!(queried, "/grammar_queried/parser_queried.rs");
imported!(choices, "/grammar_choices/parser_choices.rs");
imported!(renamed, "/grammar_renamed/parser_renamed.rs");
imported!(scanned, "/grammar_scanned/parser_scanned.rs");
imported!(shell, "/grammar_shell/parser_shell.rs");
imported!(twigs, "/grammar_twigs/parser_twigs.rs");
imported!(stacks, "/grammar_stacks/parser_stacks.rs");
imported!(openings, "/grammar_openings/parser_openings.rs");
imported!(scores, "/grammar_scores/parser_scores.rs");
imported!(spaces, "/grammar_spaces/parser_spaces.rs");
imported!(ties, "/grammar_ties/parser_ties.rs");
imported!(trivia, "/grammar_trivia/parser_trivia.rs");
imported!(wrapped, "/grammar_wrapped/parser_wrapped.rs");
imported!(
    forked_comments,
    "/grammar_forked_comments/parser_forked_comments.rs"
);
#[cfg(feature = "go")]
imported!(go, "/grammar_go/parser_go.rs");

unsafe extern "C" {
    fn tree_sitter_again() -> *const ();
    fn tree_sitter_behind() -> *const ();
    fn tree_sitter_twins() -> *const ();
    fn tree_sitter_lists() -> *const ();
    fn tree_sitter_strays() -> *const ();
    fn tree_sitter_calls() -> *const ();
    fn tree_sitter_bounds() -> *const ();
    fn tree_sitter_blocks() -> *const ();
    fn tree_sitter_forked_blocks() -> *const ();
    fn tree_sitter_breaks() -> *const ();
    fn tree_sitter_forked_breaks() -> *const ();
    fn tree_sitter_tails() -> *const ();
    fn tree_sitter_forked_tails() -> *const ();
    fn tree_sitter_comments() -> *const ();
    fn tree_sitter_features() -> *const ();
    fn tree_sitter_keywords() -> *const ();
    fn tree_sitter_helpers() -> *const ();
    fn tree_sitter_lines() -> *const ();
    fn tree_sitter_marks() -> *const ();
    fn tree_sitter_notes() -> *const ();
    fn tree_sitter_orders() -> *const ();
    fn tree_sitter_overlap() -> *const ();
    fn tree_sitter_parts() -> *const ();
    fn tree_sitter_readings() -> *const ();
    fn tree_sitter_queried() -> *const ();
    fn tree_sitter_choices() -> *const ();
    fn tree_sitter_renamed() -> *const ();
    fn tree_sitter_reserved() -> *const ();
    fn tree_sitter_forked_comments() -> *const ();
    fn tree_sitter_scanned() -> *const ();
    fn tree_sitter_shell() -> *const ();
    fn tree_sitter_openings() -> *const ();
    fn tree_sitter_scores() -> *const ();
    fn tree_sitter_twigs() -> *const ();
    fn tree_sitter_spaces() -> *const ();
    fn tree_sitter_stacks() -> *const ();
    fn tree_sitter_stars() -> *const ();
    fn tree_sitter_ties() -> *const ();
    fn tree_sitter_tokens() -> *const ();
    fn tree_sitter_trivia() -> *const ();
    fn tree_sitter_wrapped() -> *const ();
}

const FEATURES: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_features) };
const HELPERS: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_helpers) };
const TOKENS: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_tokens) };

fn describe(
    depth: usize,
    field: Option<&str>,
    kind: &str,
    named: bool,
    extra: bool,
    range: std::ops::Range<usize>,
) -> String {
    let field = field.map(|name| format!("{name}: ")).unwrap_or_default();
    let quote = if named { "" } else { "'" };
    let extra = if extra { " (extra)" } else { "" };
    format!(
        "{}{field}{quote}{kind}{quote} {range:?}{extra}",
        "  ".repeat(depth)
    )
}

/// Tree-sitter's own tree, also for text with mistakes.
fn reference_tree(language: LanguageFn, source: &str) -> (bool, Vec<String>) {
    fn walk(cursor: &mut tree_sitter::TreeCursor<'_>, depth: usize, out: &mut Vec<String>) {
        let node = cursor.node();
        out.push(describe(
            depth,
            cursor.field_name(),
            node.kind(),
            node.is_named(),
            node.is_extra(),
            node.byte_range(),
        ));
        if cursor.goto_first_child() {
            loop {
                walk(cursor, depth + 1, out);
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
            cursor.goto_parent();
        }
    }
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let mut out = Vec::new();
    walk(&mut tree.walk(), 0, &mut out);
    (tree.root_node().has_error(), out)
}

fn reference(language: LanguageFn, source: &str) -> Vec<String> {
    let (has_error, tree) = reference_tree(language, source);
    assert!(!has_error, "{source:?} is not valid input");
    tree
}

fn imported(document: &AdzeDocument) -> Vec<String> {
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    imported_tree(document)
}

fn imported_tree(document: &AdzeDocument) -> Vec<String> {
    fn walk(node: AdzeNode<'_>, depth: usize, field: Option<&str>, out: &mut Vec<String>) {
        // An extra between the parts of a hidden node is not part of its field.
        let field = node.field_name().or(field.filter(|_| !node.is_extra()));
        let shown = depth == 0 || node.is_visible();
        if shown {
            out.push(describe(
                depth,
                field,
                node.kind_name().unwrap(),
                node.is_named(),
                node.is_extra(),
                node.byte_range(),
            ));
        }
        for index in 0..node.child_count() {
            // A hidden node passes its field to the nodes it contains.
            let (depth, field) = if shown {
                (depth + 1, None)
            } else {
                (depth, field)
            };
            let child = node.child(index).unwrap();
            walk(child, depth, field.filter(|_| !child.is_extra()), out);
        }
    }
    let mut out = Vec::new();
    walk(document.tree().root(), 0, None, &mut out);
    out
}

/// The named nodes of the Tree-sitter-shaped view. Hidden tokens stay in it as
/// anonymous children, so those are left out on both sides.
fn compatible_named(root: adze::ts_compat::Node<'_>) -> Vec<String> {
    fn walk(node: adze::ts_compat::Node<'_>, depth: usize, out: &mut Vec<String>) {
        if depth == 0 || node.is_named() {
            let (field, range) = (node.field_name(), node.byte_range());
            out.push(describe(
                depth,
                field,
                node.kind(),
                true,
                node.is_extra(),
                range,
            ));
        }
        for index in 0..node.child_count() {
            walk(node.child(index).unwrap(), depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out
}

fn reference_named(language: LanguageFn, source: &str) -> Vec<String> {
    let mut lines = reference(language, source);
    lines.retain(|line| !line.contains("' "));
    lines
}

macro_rules! same {
    ($module:ident, $language:expr, $($source:expr),+ $(,)?) => {
        $({
            let source: &str = $source;
            let expected = reference($language, source);
            let document = $module::parse_document(source).unwrap();
            assert_eq!(imported(&document), expected, "{source:?}");
            // A limit makes the parser follow every reading at once.
            let every = with_ambiguity_limit(usize::MAX - 1, || $module::parse_document(source));
            let every = every.unwrap();
            for document in [&document, &every] {
                if document.outcome() == ParseOutcome::Complete {
                    assert_eq!(document.validate_fields(), Ok(()), "{source:?}");
                    assert_eq!(document.validate_children(), Ok(()), "{source:?}");
                }
            }
            assert_eq!(imported(&every), expected, "{source:?}");
            assert_eq!(document.ambiguities(), every.ambiguities(), "{source:?}");
            let compatible = Language::from_generated(
                $module::GRAMMAR_NAME,
                &$module::LANGUAGE_DESCRIPTOR_V2,
                &$module::START_IDENTITY,
            )
            .unwrap();
            let tree = Tree::from_document(Arc::new(compatible), &document);
            assert_eq!(
                compatible_named(tree.root_node()),
                reference_named($language, source),
                "{source:?}"
            );
        })+
    };
}

/// Captured ranges with the capture's name, in match order.
fn captures(document: &AdzeDocument, pattern: &str) -> Vec<Vec<(u32, std::ops::Range<usize>)>> {
    let query = compile_query_for_document(pattern, document).unwrap();
    let matches = query.matches_document(document).unwrap();
    let range = |id| document.tree().node(id).unwrap().byte_range();
    let mut found: Vec<Vec<_>> = matches
        .into_iter()
        .map(|hit| {
            hit.captures
                .iter()
                .map(|c| (c.index, range(c.node_id)))
                .collect()
        })
        .collect();
    found.sort_by_key(|hit| format!("{hit:?}"));
    found
}

fn reference_captures(
    language: LanguageFn,
    source: &str,
    pattern: &str,
) -> Vec<Vec<(u32, std::ops::Range<usize>)>> {
    use tree_sitter::StreamingIterator;

    let language: tree_sitter::Language = language.into();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let query = tree_sitter::Query::new(&language, pattern).unwrap();
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());
    let mut found = Vec::new();
    while let Some(hit) = matches.next() {
        let captures = hit.captures.iter();
        let mut captures: Vec<_> = captures.map(|c| (c.index, c.node.byte_range())).collect();
        // Adze orders the captures of a match by their number.
        captures.sort_by_key(|(index, _)| *index);
        found.push(captures);
    }
    found.sort_by_key(|hit| format!("{hit:?}"));
    found
}

/// Every element after the first sits below a helper rule in the document.
#[test]
fn queries_see_through_helper_rules() {
    let source = r#"{"a": 1, "b": [1, "x", 2, null, 3], "c": {"d": []}}"#;
    let document = json::parse_document(source).unwrap();
    let patterns = [
        "(array (number) @n)",
        "(array . (number) @n)",
        "(array (number) @n .)",
        "(array (number) @a (number) @b)",
        "(array (string) @a . (number) @b)",
        "(object (pair) @p)",
        "(object (pair key: (string) @k value: (array)))",
        "(object (pair)+ @p)",
        "(pair value: (object (pair key: (string (string_content) @k))))",
        "(document (object) @o)",
        "(string) @s",
    ];
    same_captures(&document, tree_sitter_json::LANGUAGE, source, &patterns);
}

/// Compare a query with Tree-sitter's own query engine.
fn same_captures(document: &AdzeDocument, language: LanguageFn, source: &str, patterns: &[&str]) {
    for pattern in patterns {
        let expected = reference_captures(language, source, pattern);
        assert_eq!(captures(document, pattern), expected, "{pattern}");
        assert!(!expected.is_empty(), "{pattern} matches nothing");
    }
}

#[test]
fn wildcards_alternatives_and_tokens_match_as_in_tree_sitter() {
    let source = r#"{"a": 1, "b": [1, "x", 2, null, [3], true], "c": {"d": []}}"#;
    let document = json::parse_document(source).unwrap();
    let patterns = [
        tree_sitter_json::HIGHLIGHTS_QUERY,
        // Wildcards.
        "(_) @n",
        "_ @n",
        "(array (_) @n)",
        "(array _ @n)",
        "(_ (number) @n)",
        "(pair value: (_) @v)",
        "(pair value: _ @v)",
        "(array . (_) @n)",
        "(array _ @n .)",
        "(array (number) @a . (_) @b)",
        "(array _ @a . (number) @b)",
        "(array (_)+ @n)",
        "(array _? @a (null) @b)",
        "(array (_)* @n (true) @t)",
        "(array (null)? (_)+ @n)",
        "(array (null)* (_)+ @n)",
        // Alternatives.
        "[(null) (true)] @k",
        "[(null) @a (true) @b]",
        "(array [(number) (string)] @n)",
        "(array [(number) @a (string) @b] @n)",
        "(array . [(number) (string)] @n)",
        "(array [(number) (string)] @n .)",
        "(array [(number) @a (_) @b])",
        "(array [(number) (string) \",\"]+ @n)",
        "(array [(number) (null)] @a . \",\" @b)",
        "(pair value: [(number) (array)] @v)",
        "(pair [key: (_) @k value: (number) @v])",
        "(array [(array (number) @inner) (string)] @n)",
        "[(array [(null) (true)] @k) (pair (number) @n)]",
        // One branch can never occur in an array.
        "(array [(number) (pair)] @n)",
        // Quoted tokens.
        "\":\" @colon",
        "[\"[\" \"]\"] @bracket",
        "(pair \":\" @c value: (number) @v)",
        "(array \",\"+ @c)",
        "(array (string) @s . \",\" @c . (_) @n)",
        // Conditions, wherever they stand.
        "(pair key: (string) @k (#eq? @k \"\\\"b\\\"\"))",
        "([(null) (true)] @k (#eq? @k \"true\"))",
        "(\"[\" @open (#not-eq? @open \"]\"))",
        "((string) @s (#match? @s \"[b-d]\"))",
        "((string) @s (#not-match? @s \"b|x\"))",
        "((number) @n (#match? @n \"^[12]\"))",
        // A condition holds for every node under its name.
        "((array (_) @n (_) @n) (#not-eq? @n \"1\"))",
        "((array (_) @n (_) @n) (#not-match? @n \"^[12]$\"))",
    ];
    same_captures(&document, tree_sitter_json::LANGUAGE, source, &patterns);
    // Tree-sitter refuses these too.
    for pattern in [
        "(pair typo: [\":\"])",
        "(array [(string) typo: \",\"])",
        "(array key: [\",\"])",
        "[(array (pair) @p) (array (number) @n)]",
    ] {
        assert!(
            compile_query_for_document(pattern, &document).is_err(),
            "{pattern}"
        );
        let reference = tree_sitter::Query::new(&tree_sitter_json::LANGUAGE.into(), pattern);
        assert!(reference.is_err(), "{pattern}");
    }
}

/// A query sees the name that an alias gives to a node.
#[test]
fn queries_see_aliases() {
    let source = "a.b, c = 1\n";
    let document = features::parse_document(source).unwrap();
    let patterns = [
        "(target) @t",
        "(assignment (target) @t)",
        "(assignment . left: (_) @t)",
        "[(target) (number)] @t",
    ];
    same_captures(&document, FEATURES, source, &patterns);
    // The first target shows the children of a selector. Tree-sitter's engine
    // refuses these patterns although its tree has the same children.
    for (pattern, range) in [
        ("(target name: (field_name) @n)", 2..3),
        ("(target operand: (_) @o)", 0..1),
        ("(target (identifier) @o)", 0..1),
    ] {
        assert_eq!(captures(&document, pattern), [[(0, range)]], "{pattern}");
    }
    for typo in ["(target typo: (_) @n)", "(_ typo: (_) @n)"] {
        assert!(
            compile_query_for_document(typo, &document).is_err(),
            "{typo}"
        );
    }
    // Both targets have the field. Tree-sitter's engine stops at the first,
    // because no later child of the assignment itself has it.
    let left = "(assignment left: (target) @t)";
    assert_eq!(captures(&document, left), [[(0, 0..3)], [(0, 5..6)]]);
    assert_eq!(reference_captures(FEATURES, source, left), [[(0, 0..3)]]);
    // An anonymous token that an alias renames.
    let source = "f(@on, @off)\n";
    let document = features::parse_document(source).unwrap();
    same_captures(
        &document,
        FEATURES,
        source,
        &["\"switch\" @s", "(switch) @s"],
    );
    // Tree-sitter knows no token of the old name and refuses this query.
    let hidden = captures(&document, "\"on\" @s");
    assert!(hidden.is_empty(), "{hidden:?}");
}

/// A list with one element has no helper rule of its own in the document.
#[test]
fn a_field_beside_a_list_without_a_field_is_found() {
    for source in ["open=(;", "open=((;", "open=(((;"] {
        let document = helpers::parse_document(source).unwrap();
        let patterns = [
            "(open mark: \"=\" @m)",
            "(open mark: _ @m \"(\" @p)",
            "(open mark: _ @m . \"(\" @p)",
            "(open mark: _ \"(\"+ @p . \";\" @e)",
        ];
        same!(helpers, HELPERS, source);
        same_captures(&document, HELPERS, source, &patterns);
    }
    for source in ["both A ! 1x %", "both A !! 1x %"] {
        let document = helpers::parse_document(source).unwrap();
        let patterns = [
            "(both left: (word) @l)",
            "(both right: (number) @r)",
            "(both left: (word) @l right: (number) @r)",
            // Naming a field keeps the other parts of its hidden rule.
            "(both left: (word) @l \"!\" @m)",
            "(both left: (word) @l (number) @n)",
            "(both \"!\" @m . right: (number) @r . \"%\" @e)",
        ];
        same!(helpers, HELPERS, source);
        same_captures(&document, HELPERS, source, &patterns);
    }
}

#[test]
fn a_field_sees_the_alias_of_a_supertype() {
    for source in ["as A;", "as (A);"] {
        let document = helpers::parse_document(source).unwrap();
        same!(helpers, HELPERS, source);
        let patterns = ["(cast type: (type) @t)", "(cast type: (_) @t . \";\" @e)"];
        same_captures(&document, HELPERS, source, &patterns);
    }
    let source = "as (A); as B;";
    let document = helpers::parse_document(source).unwrap();
    let pattern = "(cast type: (type (word) @w))";
    same_captures(&document, HELPERS, source, &[pattern]);
}

/// Which name the first word gets does not change where the field is.
#[test]
fn a_field_is_found_when_forms_differ_only_in_an_alias() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_renamed) };
    let source = "a = b; c = d;";
    let document = renamed::parse_document(source).unwrap();
    let patterns = [
        "(pair value: (word) @v)",
        "(pair \"=\" @e . value: (_) @v . \";\")",
    ];
    same_captures(&document, language, source, &patterns);
}

const QUERIED: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_queried) };

const QUERIED_SOURCE: &str = "# one
# two
def a;
def b c;
# three

a = 1;
a = ;
b = a + 1 - c;
: 3;
[a] = b;
[a.b.c + 2] = (1);
# four
$$a.b(1, 2, a, c);
$f();  $ g(a);
# five
def d;
for a in b;
for a.b in (1, (2, 3));
# last
";

/// The forms of an entry differ in their fields and hold a supertype, so none
/// of them can be told apart by the kinds of its children alone.
#[test]
fn a_field_is_found_where_several_forms_fit_the_children() {
    let document = queried::parse_document(QUERIED_SOURCE).unwrap();
    same!(queried, QUERIED, QUERIED_SOURCE);
    let patterns = [
        "(entry name: (name) @n)",
        "(entry name: (_) @n value: (_) @v)",
        "(entry value: (number) @v)",
        "(entry name: (name) @n value: (number)? @v)",
        "(entry name: (name) @n value: (sum left: (_) @l))",
        "(sum operator: _ @o)",
        "(sum left: (target) @l)",
        "(loop name: (name) @n range: (_) @r)",
        "(call function: (name) @f)",
        "(call function: (member member: (name) @f))",
    ];
    same_captures(&document, QUERIED, QUERIED_SOURCE, &patterns);
}

/// The generator once listed the parts of the hidden rule as the field, and the
/// runtime then refused every text in the language.
#[test]
fn a_field_can_hold_a_hidden_rule_under_an_alias() {
    let source = "> < (a, 2) b; > > () c;";
    let document = queried::parse_document(source).unwrap();
    same!(queried, QUERIED, source);
    let patterns = [
        "(step from: (pair) @f to: (name) @t)",
        "(step from: (pair _ @n (list) @l))",
        "(step from: (_) @f)",
    ];
    same_captures(&document, QUERIED, source, &patterns);
}

/// A supertype is not shown, so its fields are those of the node around it.
#[test]
fn a_query_finds_the_fields_inside_a_supertype() {
    let source = "unit 1; unit a;";
    let document = queried::parse_document(source).unwrap();
    let patterns = [
        "(unit size: (number) @s)",
        "(unit label: (_) @l)",
        "(unit !size) @u",
    ];
    same_captures(&document, QUERIED, source, &patterns);
    assert!(compile_query_for_document("(unit from: (_) @f)", &document).is_err());
}

/// The label of a child tells which form of the rule it belongs to.
#[test]
fn a_supertype_follows_the_field_of_the_child() {
    let source = "pick a; pick 1; pick b.c;";
    let document = queried::parse_document(source).unwrap();
    let patterns = ["(value) @v", "(pick (value) @v)", "(pick key: (_) @k)"];
    same_captures(&document, QUERIED, source, &patterns);
}

/// No node has the root among its children, but the top of a query sees it.
#[test]
fn a_group_can_hold_the_root() {
    for source in ["", "# one\na = b;"] {
        let document = queried::parse_document(source).unwrap();
        let patterns = [
            "(source)+ @s",
            "((comment)* @c . (source) @s)",
            "((source) @s . (comment)* @c)",
            // No text equals one of no values, not even the empty one.
            "((source) @s (#not-any-of? @s))",
        ];
        same_captures(&document, QUERIED, source, &patterns);
    }
}

/// Tree-sitter shows no node for a hidden token, so its field selects nothing.
#[test]
fn a_field_on_a_hidden_token_selects_nothing() {
    let source = "> < (a, 2) b; > > () c;";
    let document = queried::parse_document(source).unwrap();
    for pattern in ["(step end: _ @e)", "(step end: (_) @e)"] {
        assert!(reference_captures(QUERIED, source, pattern).is_empty());
        assert!(captures(&document, pattern).is_empty(), "{pattern}");
    }
    same_captures(&document, QUERIED, source, &["(step _ @n)"]);
}

/// The schema lists a supertype, and not what else can stand for it.
#[test]
fn documents_with_every_form_of_a_supertype_pass_their_checks() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_choices) };
    let sources = [
        "[a]",
        "[_]",
        "[#!]",
        "[{a b}]",
        "[1]",
        "(_;a)",
        "(#!;a)",
        "({a b};c)",
        "(1;a)",
        "<#!a>",
        "a _ 1 #! {a b} [1]",
    ];
    for source in sources {
        same!(choices, language, source);
    }
}

/// An error elsewhere does not take the fields away.
#[test]
fn fields_are_found_beside_an_error() {
    let source = "a = b; def c d; ) $f(1);";
    let document = queried::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    let patterns = [
        "(entry name: (name) @n value: (name) @v)",
        "(define name: (_) @n kind: (_) @k)",
        "(call function: (name) @f)",
    ];
    same_captures(&document, QUERIED, source, &patterns);
}

/// The token has this name everywhere, so no node has an alias of its own.
#[test]
fn a_quoted_token_can_be_the_name_of_an_alias() {
    let document = queried::parse_document(QUERIED_SOURCE).unwrap();
    let patterns = [
        "\"$\" @d",
        "[\"$\" \"=\"] @d",
        "(call \"$\" @d . function: (_) @f)",
    ];
    same_captures(&document, QUERIED, QUERIED_SOURCE, &patterns);
}

/// Published highlight, tag and local files use each of these forms.
#[test]
fn queries_read_the_syntax_of_published_files() {
    let document = queried::parse_document(QUERIED_SOURCE).unwrap();
    let patterns = [
        // A field that must be absent.
        "(entry !name) @e",
        "(entry !name value: (_) @v) @e",
        "(define name: (name) @n !kind) @e",
        // Several captures, and groups around one pattern.
        "(name) @a @b",
        "(entry name: (name) @a @b @c)",
        "((name)) @a",
        "(entry (\"=\") @e)",
        "(entry name: ((name) @n (#eq? @n \"a\")))",
        // Siblings.
        "((comment)* @doc . (define name: (name) @name) @def)",
        "((comment)+ @doc . (define name: (name) @name) @def)",
        "((comment) @doc . (define) @def)",
        "((define) @a (entry) @b)",
        "((comment)? @doc . [(define name: (name) @n) (entry name: (name) @n)] @def)",
        "(list ((value) @a . \",\" . (value) @b))",
        "((define) @a . (define) @b) @c",
        "name: (name) @n",
        "value: (number) @v",
        "(entry name: ((name) @n .))",
        "(list ((number) @r .))",
        "(comment)+ @c",
        "((comment)+ @c)",
        // Predicates.
        "((name) @n (#is-not? local) (#set! a.b c) (#set! \"x\" \"y\") (#set! p))",
        "((name) @n (#strip! @n \"a\") (#lua-match? @n \"^a\"))",
        "((name) @n (#not-any-of? @n \"a\" \"b\"))",
        "((name) @n (#any-of? @n a b))",
        "((name) @n (#eq? @n a))",
    ];
    same_captures(&document, QUERIED, QUERIED_SOURCE, &patterns);

    let source = "a = b; def c d; ) $f(1);";
    let document = queried::parse_document(source).unwrap();
    let patterns = ["(ERROR) @e", "[(ERROR) (name)] @e"];
    same_captures(&document, QUERIED, source, &patterns);
}

/// A name is a value or a target in some places only.
#[test]
fn a_supertype_selects_only_the_nodes_that_stand_for_it() {
    let document = queried::parse_document(QUERIED_SOURCE).unwrap();
    let patterns = [
        "(value) @v",
        "(target) @v",
        "(value/number) @v",
        "(target/name) @v",
        "(target /name) @v",
        "(entry value: (target/name) @v)",
        "(loop name: (target/name) @v)",
    ];
    same_captures(&document, QUERIED, QUERIED_SOURCE, &patterns);

    // A grammar with conflicts, where the document keeps every hidden rule.
    let source = "let a, b: T = c\nd.e = f(g)\nnew U { h: i }\n";
    let document = features::parse_document(source).unwrap();
    let patterns = [
        "(expression/identifier) @e",
        "(expression/selector) @e",
        "(expression) @e",
        "(assignment right: (expression/call_expression) @c)",
        "[(expression/identifier) (type_name)] @e",
    ];
    same_captures(&document, FEATURES, source, &patterns[..1]);
    same_captures(&document, FEATURES, source, &patterns[2..]);
    assert!(captures(&document, patterns[1]).is_empty());
}

#[test]
fn a_query_can_name_a_comment_inside_a_node() {
    let source = "[1, /* a */ /* b */ 2, 3 /* c */]\n// end\n";
    let document = json::parse_document(source).unwrap();
    let patterns = [
        "(_ (comment) @c)",
        "(array (comment) @c)",
        "(array (comment)+ @c)",
        "(array (comment)+ @c . (number) @n)",
        "(array (number) @n . (comment) @c)",
        "(array (comment) @c (number) @n)",
        "(array [(comment) (number)] @c)",
        "(document (comment) @c .)",
    ];
    same_captures(&document, tree_sitter_json::LANGUAGE, source, &patterns);
    // A comment has no field and nothing inside it.
    for pattern in ["(pair value: (comment) @c)", "(comment (comment) @c)"] {
        let refused = compile_query_for_document(pattern, &document);
        assert!(refused.is_err(), "{pattern}");
    }
}

/// A comment that is a rule with parts stands anywhere too, for both engines.
#[test]
fn a_query_can_name_a_comment_with_parts() {
    let source = "a: #!b c\nd/* e */: [=[ f ]=] g ( h ) # i";
    let plain = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
    let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_comments) };
    for (document, language) in [
        (comments::parse_document(source).unwrap(), plain),
        (forked_comments::parse_document(source).unwrap(), forked),
    ] {
        let patterns = ["(source (line) @c)", "(source [(line) (block) (long)] @c)"];
        same_captures(&document, language, source, &patterns);
    }
}

/// The text of a pattern without a rule of its own is not a node.
#[test]
fn queries_do_not_see_hidden_tokens() {
    for source in ["raw 1,.", "raw ,1,2,,.", "raw 12 34 ,."] {
        let document = helpers::parse_document(source).unwrap();
        same!(helpers, HELPERS, source);
        let patterns = [
            "_ @n",
            "(raw _ @n)",
            "(raw . \"raw\" . \",\" @c)",
            "(raw \",\"+ @c . \".\" @e)",
        ];
        same_captures(&document, HELPERS, source, &patterns);
    }
}

#[test]
fn json_documents() {
    let language = tree_sitter_json::LANGUAGE;
    same!(
        json,
        language,
        "",
        "null",
        "[]",
        r#"{"a": [1, -2.5e10, 1E-3, 0.5], "b": {"c": true, "d": false}}"#,
        r#"["", "plain", "\"\\\/\b\n\u00e9", "é 漢字 // not a comment"]"#,
        "// first\n[1, /* two */ 2]\n// last\n",
    );
    let many = format!("[{}]", vec![r#"{"key": [1, 2, {}]}"#; 500].join(",\n"));
    same!(json, language, &many);
    for bad in ["[1,]", "{\"a\" 1}", "[01]", "\"open", "nul"] {
        let document = json::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// Values share their states wherever they stand, so the state alone does not
/// know which bracket is open.
#[test]
fn errors_list_only_the_bracket_that_is_open() {
    for (source, expected) in [
        ("a(", &["+", ";"][..]),
        ("(a [", &[")", "+", ","]),
        ("[(a) (", &["+", ",", "]"]),
        ("[a, (b (", &[")", "+", ","]),
    ] {
        let document = brackets::parse_document(source).unwrap();
        let mistake = &document.diagnostics()[0];
        assert_eq!(mistake.expected, expected, "{source}");
    }
}

/// A rule can require a token that is skipped everywhere else.
#[test]
fn an_extra_can_also_be_required() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_trivia) };
    same!(
        trivia,
        language,
        "( )",
        " (   )\n( )",
        "(\n)a(\t)",
        "a ~ b ^^ c~d",
        "!# note\n",
        "! # note\n# extra\na # last",
        "( ) # one\n!#two\n#three\n( #four\n )",
        // Tree-sitter skips the first half of `^^` before it looks for the rest.
        "^",
    );
    for bad in ["()", "!", "! a # late", "^ a"] {
        let document = trivia::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

#[test]
fn literals_of_hidden_rules_and_underscores_are_shown() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_trivia) };
    same!(trivia, language, "_ * a _", "*");
}

#[test]
fn an_operator_is_no_keyword() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_trivia) };
    same!(trivia, language, "[=a end", "[ = a end b=c");
    for bad in ["[=a ends", "[=a =end"] {
        let document = trivia::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// Text of low precedence may begin with a space. What follows the space can
/// still take it.
#[test]
fn a_literal_line_break_takes_the_empty_lines_after_it() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_spaces) };
    same!(
        spaces,
        language,
        "#a\nb",
        "#a\n\n\nb\n\n",
        "#a \n \n\n b",
        "#a\r\n\r\n#b\n\t\n",
        "#a\\\n\n\n\\\n\nb",
    );
}

#[test]
fn a_space_belongs_to_the_token_behind_it() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_spaces) };
    same!(
        spaces,
        language,
        r#""a b" " a " "a $b c $d""#,
        r#"" $a" "  $a" "$a $b" "$a 	
 $b""#,
        r#""" " " "$a " "$a  b""#,
        "\"$a\n $b\" \"\n\" \"\\\n$a\" \"$a \\\n \"",
        "'x ~\n  y' '~\n ' ' ~\nz~\n' a ~\n b",
        "class a Class b classes class classy",
    );
}

/// SystemVerilog's declarations of nets and data differ like this.
#[test]
fn a_rule_that_tree_sitter_never_reduces_has_no_score() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_scores) };
    same!(
        scores,
        language,
        "int a;",
        "a b;",
        "int a; a b;",
        "a b; int c; d e; f g;",
        "(a)",
        "(a) (a, b) c d;",
        "[a] [a b]",
        "[a b c] a b; [a b c d]",
    );
}

/// Verilog's macros and escaped names begin like this.
#[test]
fn an_empty_token_comes_before_the_tokens_beside_it() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_openings) };
    same!(
        openings,
        language,
        "define x\n",
        "define x some text\ndefine y\n",
        "mark:; mark:x;mark:;",
        "a = b; a << b;",
        "\\a < b; \\a << \\b;",
        "call \\<a>; call \\=b; call \\==;",
        "call \\; \\ = a;",
        "\\<a < \\=b;",
        "low1<<x;low<<x;",
    );
}

/// The driver sees each comment when a scanner could follow it.
#[test]
fn comments_stay_beside_an_external_scanner() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_scanned) };
    same!(
        scanned,
        language,
        "<Some text>",
        "# one\na: # two\nb ( # three\n ) # four",
        "a # one\n( <X> # two\n # three\n <Y # text> ) # four\n",
        "< # before\n Text ># after",
        "<X>px px: <Y> px ( <Z># note\n ) <X># note\npx:",
        "a: # one\n b # two\n<X>px px: px: # three\n px ( )",
        "a= !b=?",
        // A comment never takes the alias that another form has at its place.
        "@ # note\n a",
        "@<X> # note\n a",
    );
    for bad in ["<lower>", "< >", "a <X>"] {
        let document = scanned::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// A scanner token is only for the readings whose scan gave it (#928).
#[test]
fn a_scanner_token_does_not_decide_for_other_readings() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_readings) };
    same!(
        readings,
        language,
        // The scanner ends a line that another reading goes past.
        "a<b\n",
        "a<b # note\n",
        "a<b>\n c\n",
        "a -b\nc - d;",
        // It reads a sign after a space, or raw text, beside other tokens.
        "a: b -c;",
        "a: b-c;",
        "a: b >c;",
        "a: b in c\n",
        "a: b c d;",
        // This `|` has to follow the line end directly, and it does so also
        // where another reading skips the line end.
        "a\n|b;",
        "a<b\n|c;",
        "a<b >c\n|d\ne;",
        // Keywords and nested `>>` work as they do without a scanner.
        "default: a;",
        "defaults: a -b\n",
        "a: default\n",
        "a >> b\n",
        "a<b<c>> d\na<b<c>> d;",
    );
    for bad in [
        "default<a> b\n",
        "a<b<c>>\n d",
        "a - \n",
        "a<b\n |c;",
        "a |b;",
    ] {
        let document = readings::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// Each stack reads its own token, also when both have the same text.
#[test]
fn stacks_can_read_one_text_as_different_tokens() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_stacks) };
    same!(
        stacks,
        language,
        "[ a ];",
        "[ a -b c ];",
        "[a -b c -d e];",
        "[ a b < c ];",
        "[ a -b c ] < d ];",
        "a ] [ b;",
        "a -b c; [ a -b c ]; a -b ];",
        "3 x x x -;",
        "3 x x x x x x -;",
        "% ~ ~ ~ -;",
        "% ~ ~ ~ ~ -;",
        "% ~ ~ = ~ ~ ~ -;",
        "% ~ ~ ~ : ~ -;",
    );
    for bad in [
        "3 x x -;",
        "% ~ ~ -;",
        "[ a -b ];",
        "[ a b ];",
        "[ a -b c ] ];",
    ] {
        let document = stacks::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// Recovery reads the text around a mistake as the plain parse would.
#[test]
fn stacks_read_their_own_tokens_beside_a_mistake() {
    for (prefix, good) in [("", "[ a -b c ];"), ("\u{feff}", "[ a -b c ] < d ];")] {
        let source = format!("{prefix}{good} a ? b; {good}");
        let document = stacks::parse_document(&source).unwrap();
        let mistakes: Vec<_> = (document.diagnostics().iter())
            .map(|mistake| &source[mistake.byte_span()])
            .collect();
        assert_eq!(mistakes, ["?"], "{source:?}");
        let mut nodes = vec![document.tree().root()];
        let mut tests = Vec::new();
        while let Some(node) = nodes.pop() {
            nodes.extend((0..node.child_count()).filter_map(|at| node.child(at)));
            if node.kind_name() == Some("test") {
                tests.push(&source[node.byte_range()]);
            }
        }
        let test = good.trim_end_matches(';');
        assert_eq!(tests, [test, test], "{source:?}");
    }
}

/// The search for Tree-sitter's order takes each empty token once. It read the
/// mark for ever before, until it had used up the memory for the whole input.
#[test]
fn ties_follow_tree_sitter_beside_repeated_empty_tokens() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_marks) };
    same!(
        marks,
        language,
        "a + b + c;",
        "$a + b + c;",
        "a + $b + c + d;",
        "a + b + $c + d;",
        "a; $b + c + d + e;",
    );
}

/// Tree-sitter's lexer reads a NUL character at the end of the input.
#[test]
fn a_nul_token_also_matches_the_end_of_the_input() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_lines) };
    same!(
        lines,
        language,
        "a = b",
        "a = b\nc = d # last",
        "a = b\0",
        "a = b;c = d {}",
        "a = b { c }",
        "a = b\n{ c = d\n }",
        "{ c = d; }\n",
        "a = b kg;d = e %;",
        "!",
        "a = b; ! ",
        "",
    );
    for bad in [
        "a = b c = d",
        "a =",
        "{ a = b",
        "{ a = b }",
        "{} {}",
        "! a = b",
    ] {
        let document = lines::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// An extra that a rule also requires is a token, and the scanner goes on
/// after it.
#[test]
fn a_scanner_is_asked_again_after_an_extra_that_is_a_token() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_lines) };
    same!(
        lines,
        language,
        "a = [\n:\"b\"]\n",
        "a = [ :b,\n  :\"c\", # note\n\n :\"d\",\n\n:e\n];",
        "a =\n\n :\"b\"",
    );
}

/// Tree-sitter's lexer steps over a byte order mark at the start of the text.
#[test]
fn a_byte_order_mark_is_not_part_of_the_text() {
    let readings = unsafe { LanguageFn::from_raw(tree_sitter_readings) };
    let marks = unsafe { LanguageFn::from_raw(tree_sitter_marks) };
    same!(
        json,
        tree_sitter_json::LANGUAGE,
        "\u{feff}{\"a\": [1]}",
        "\u{feff}\"\u{feff}\"",
        "\u{feff}",
    );
    same!(readings, readings, "\u{feff}a b;", "\u{feff}a\n");
    same!(marks, marks, "\u{feff}$a + b + c;", "\u{feff}");
    for bad in ["\u{feff}\u{feff}{}", " \u{feff}{}", "{}\u{feff}"] {
        let document = json::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// Comments keep their place whoever reads them, also after an empty token.
#[test]
fn comments_around_scanner_tokens_stay_in_the_tree() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_readings) };
    same!(
        readings,
        language,
        "/* only */",
        "/**/ a: /b;",
        "a: /;",
        "/* first */ a /* two */;",
        "a<b /* one */> c;/* last */\n",
        "a - /* two *//* three */ b\n",
        "@a /* one */ b;",
        "@a # one\n # two\n b /* three */;",
        "@a # one\n;",
        // Two readings go on past comments of both kinds.
        "a<b /* one */ # two\n",
        "a /* one */ -b /* two */ # three\n",
        "# one\n@a;/* two */@b c;",
    );
    for bad in ["a /* open", "/*/", "a /b;"] {
        let document = readings::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// The lexer or the scanner finds the first token of a comment, and the rest
/// is parsed on its own. Both engines keep the parts of the comment.
#[test]
fn comments_can_have_parts() {
    macro_rules! both {
        ($($source:expr),+ $(,)?) => {
            let plain = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
            let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_comments) };
            same!(comments, plain, $($source),+);
            same!(forked_comments, forked, $($source),+);
        };
    }
    both!(
        "# one\na: # two\nb ( # three\n ) # four",
        "#!tag\na: #!tag and text\nb: #\nc: #",
        "#!tag no # comment /* here */ [[ either ]]\na:",
        "/* one */a/**/: b ( /* two * / # */ c ) /* three */",
        "[[ one ]]a: b[==[ two ]] ]=] ]==]( [=[]=] c ) [[]]",
        "[[ one ]] /* two */ # three\n [=[ four\n]=]\n\na:",
        "a/* [[ */: b[[ /* ]]: c #x [[ /*\n: d ( )",
    );
    let many = "a [=[ x ]=] ( b /* y */ c #!d e\n ) ".repeat(200);
    both!(&many);
    same!(
        comments,
        unsafe { LanguageFn::from_raw(tree_sitter_comments) },
        "a # one\n = /* two */ [[ three ]] b [[ four ]] c:",
    );
    same!(
        forked_comments,
        unsafe { LanguageFn::from_raw(tree_sitter_forked_comments) },
        "a # one\n : /* two */ [[ three ]] b [[ four ]] c:",
        "a: # one\n b /* two */ : [[ three ]] c [[ four ]] ( )",
    );
    for bad in [
        "/* open",
        "a: [[ open",
        "a: [=[ open ]]",
        "a # late",
        "/ a:",
    ] {
        for document in [
            comments::parse_document(bad).unwrap(),
            forked_comments::parse_document(bad).unwrap(),
        ] {
            assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
        }
    }
}

/// A mistake leaves the comments around it with their parts, where Tree-sitter
/// does not take them for something else.
#[test]
fn comments_with_parts_stay_beside_a_mistake() {
    fn comments_in(document: &AdzeDocument) -> Vec<(String, String, usize)> {
        let mut found = Vec::new();
        let mut pending = vec![document.tree().root()];
        while let Some(node) = pending.pop() {
            let kind = node.kind_name().unwrap_or_default();
            if ["line", "block", "long", "switch"].contains(&kind) {
                let text = document.source_text()[node.byte_range()].to_owned();
                found.push((kind.to_owned(), text, node.child_count()));
            }
            pending.extend(
                (0..node.child_count())
                    .rev()
                    .filter_map(|index| node.child(index)),
            );
        }
        found
    }
    for (source, count) in [
        ("#!x one\na: /* two */ b ? : [[ three ]] c: # four", 4),
        // The scanner can read the text up to `*/` as the one of a comment.
        ("a: [=[ one ]=] = b: /* two */ c:", 1),
        ("a: /* one */ ) # two\n b: [[ three ]] c:", 3),
        // The rest of a comment changes the state of the scanner here.
        ("\"a\" %- a: ) b: \"c\"\"d\" %+ e: \"f\"\"g\"", 2),
    ] {
        let plain = comments::parse_document(source).unwrap();
        let forked = forked_comments::parse_document(source).unwrap();
        for document in [&plain, &forked] {
            assert_eq!(document.outcome(), ParseOutcome::Recovered, "{source:?}");
            assert_eq!(document.diagnostics().len(), 1, "{source:?}");
        }
        let spans = |document: &AdzeDocument| {
            let diagnostics = document.diagnostics();
            diagnostics
                .iter()
                .map(|it| it.byte_span())
                .collect::<Vec<_>>()
        };
        assert_eq!(spans(&plain), spans(&forked), "{source:?}");
        let expected = comments_in(&plain);
        assert_eq!(expected.len(), count, "{source:?}");
        assert_eq!(comments_in(&forked), expected, "{source:?}");
    }
}

/// A comment with parts goes into the tree as one node, so an edit inside it
/// must parse it again.
#[test]
fn an_edit_changes_a_comment_with_parts() {
    let old = "a: #!b c\nd/* e */: [=[ f ]=] g ( h ) # i";
    let typed = [" ", "=", "]=]", "*/", "/*", "\n", "#", "!"];
    edit_everywhere(&comments::LANGUAGE, old, &typed, |_| {});
}

/// A scanner that declined the space in front of a token is not asked again
/// behind that space, but it is after a comment.
#[test]
fn a_scanner_sees_the_space_in_front_of_a_token() {
    macro_rules! both {
        ($($source:expr),+ $(,)?) => {
            let plain = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
            let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_comments) };
            same!(comments, plain, $($source),+);
            same!(forked_comments, forked, $($source),+);
        };
    }
    both!(
        r#""a""b" "c" "" "d""#,
        "\"a\"/* note */\"b\"\n",
        "\"a\" [[ note ]]\"b\"[=[ note ]=] \"c\"  ",
        "a: \"b\" # note\n\"c\"\"d\" e:",
    );
}

/// The lexer finds the first token of a comment, and the scanner reads the
/// rest. What the scanner remembers of it applies behind the comment.
#[test]
fn a_comment_can_change_the_state_of_the_scanner() {
    macro_rules! both {
        ($($source:expr),+ $(,)?) => {
            let plain = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
            let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_comments) };
            same!(comments, plain, $($source),+);
            same!(forked_comments, forked, $($source),+);
        };
    }
    both!(
        r#""a""b"%-"c""d"%+"e""f""#,
        r#""a"%-%+"b" a: %- "c""d" b ( %+ c ) "e""f""#,
        "%-\"a\"\"b\" [=[ %+ ]=]\"c\"\"d\"\n%+# no %-\n\"e\"\"f\"%-",
    );
}

/// The word token does not beat a pattern that comes before it, so neither
/// does a keyword.
#[test]
fn a_pattern_before_the_word_token_beats_keywords() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
    same!(
        comments,
        language,
        "f ( true on once false truest )",
        "on: true:"
    );
}

/// Text that is empty still has its node.
#[test]
fn an_empty_token_keeps_its_node() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
    same!(comments, language, r#""""#, r#""" "a b" "  " a: """#);
}

/// Insert each of `typed` everywhere in `old` and delete each character of it.
/// Reusing the old tree must give the same result as a new parse, which
/// `check` receives.
fn edit_everywhere(
    language: &'static adze::pure_parser::TSLanguage,
    old: &str,
    typed: &[&str],
    check: impl Fn(&[String]),
) {
    use adze::pure_incremental::Tree;
    use adze::pure_parser::{ParsedNode, Parser};

    fn show(node: &ParsedNode, out: &mut Vec<String>, depth: usize) {
        let (start, end) = (node.start_byte(), node.end_byte());
        let field = node.field_name().unwrap_or("-");
        out.push(format!(
            "{:depth$}{} {field} {start}..{end}",
            "",
            node.kind()
        ));
        for child in node.children() {
            show(child, out, depth + 1);
        }
    }
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    let first = parser.parse_string_with_tree(old, None).root.unwrap();
    let mut edits = Vec::new();
    for at in (0..=old.len()).filter(|&at| old.is_char_boundary(at)) {
        let (before, after) = old.split_at(at);
        for typed in typed {
            edits.push(format!("{before}{typed}{after}"));
        }
        if let Some(next) = after.chars().next() {
            edits.push(format!("{before}{}", &after[next.len_utf8()..]));
        }
    }
    for new in edits {
        let tree = Tree::new(first.clone(), language, old.as_bytes());
        let [edited, fresh] = [
            parser.parse_string_with_tree(&new, Some(&tree)),
            parser.parse_string(&new),
        ]
        .map(|result| {
            let mut lines = vec![format!("{} errors", result.errors.len())];
            if let Some(root) = &result.root {
                show(root, &mut lines, 0);
            }
            lines
        });
        assert_eq!(edited, fresh, "{new:?}");
        check(&fresh);
    }
}

/// Neither an alias nor a field of a hidden rule may replace what its only
/// child has. Reusing a node must not lose that rule either.
#[test]
fn a_hidden_rule_keeps_its_own_alias_and_field() {
    let old = "one = a (b c) d; two = e: x; three = f;";
    let language = unsafe { LanguageFn::from_raw(tree_sitter_wrapped) };
    same!(wrapped, language, old, "a = b : c;");
    edit_everywhere(&wrapped::LANGUAGE, old, &["x", " ", "(z) "], |fresh| {
        if fresh[0] == "0 errors" {
            let keys = fresh.iter().filter(|l| l.trim_start().starts_with("_key "));
            assert_eq!(keys.count(), 3, "{fresh:?}");
            let count = |field| fresh.iter().filter(|l| l.contains(field)).count();
            assert_eq!(count(" note "), count(" text "), "{fresh:?}");
        }
    });
}

/// Whitespace in front decides an immediate token, so a node behind an edited
/// space may no longer be what its text says.
#[test]
fn an_edit_separates_and_joins_immediate_tokens() {
    for old in [
        "f(x) (y) 10px 10 px g",
        "#define f(x) (x)\na (b) c(d)\n",
        r#"f "a $b ${c}" (d)"#,
    ] {
        edit_everywhere(&tokens::LANGUAGE, old, &[" ", "(", "\\\n", "x"], |_| {});
    }
}

#[test]
fn operators_follow_every_kind_of_precedence() {
    same!(
        features,
        FEATURES,
        "1 + 2 * 3 - 4 / 5 % 6",
        "-a.b * c",
        "-f(x)",
        "!a.b(c).d == e < f",
        "a.b.c(d, e)(f)",
    );
}

#[test]
fn statements_end_at_newlines() {
    same!(
        features,
        FEATURES,
        "let a = 1\nlet b, c: []T = a\n\n\n  a = b;b += 0x1F",
        "\n// note\nlet a = 1 // trailing\n/* before */ a.b, c %= 1_000\n",
        "a.b, /* between */ c %= 1_000\n",
        "if a == b { return } else if c { return c\n } else { let d; }\n",
    );
}

#[test]
fn keywords_win_only_on_whole_words() {
    same!(
        features,
        FEATURES,
        "letter",
        "let lets = truest",
        "true",
        "returned\nreturn",
        "éa = b"
    );
}

#[test]
fn ambiguous_input_uses_dynamic_precedence() {
    same!(
        features,
        FEATURES,
        "T(x)",
        "f(T(x), g(y, z))",
        "[]T(x)",
        "new T{a: 1, b: new U{}}"
    );
}

#[test]
fn string_parts_are_immediate() {
    same!(
        features,
        FEATURES,
        r#""""#,
        r#""a \n \x4f // b" + "c""#,
        r#"f("  spaced  ")"#,
        r#"" // text" "#,
    );
}

#[test]
fn aliases_keep_their_kind_and_whether_it_is_named() {
    same!(
        features, FEATURES, "@on", "@off", "@return", "@else", "true"
    );
    same!(features, FEATURES, "#1 true\n", "#1 true true\r\n\n\r\n");
}

#[test]
fn blank_characters_belong_to_the_newline_before_them_only() {
    same!(
        features,
        FEATURES,
        "a\n\n\nb",
        "a\n  \n b\n",
        "a \n\t\nb\n\n",
        "a ~ + ~b\n~\n"
    );
}

#[test]
fn the_first_of_two_equal_patterns_wins() {
    same!(
        tokens,
        TOKENS,
        "#include a",
        "# include a",
        "#includes;",
        "#other;"
    );
}

/// A pattern that matches only words is a keyword, as a literal is.
#[test]
fn a_reserved_word_is_a_name_only_where_its_set_allows_it() {
    let upstream = unsafe { LanguageFn::from_raw(tree_sitter_reserved) };
    let mut tree_sitter = tree_sitter::Parser::new();
    tree_sitter.set_language(&upstream.into()).unwrap();
    let words = [
        "a", "if", "new", "end", "other", "nil", "nill", "let", "ending",
    ];
    let mut accepted = Vec::new();
    for word in words {
        for source in [
            format!("let {word};"),
            format!(". {word}; let a;"),
            format!("@ {word};"),
            format!("<{word}>"),
            format!("<- {word}>"),
            format!("<+ a: {word}>"),
            format!("if {word};"),
            format!("a = {word};"),
            format!("a = new {word};"),
            format!("{word} = a;"),
            format!("{{ let a; {word} = new; end"),
            format!("~ ({word}) a;"),
            format!("~ (a) {word};"),
            format!("(a [] {word} [])"),
            format!("fn a [] {word} a;"),
            format!("(a [], {word} [])"),
            format!("(a [a = a;] {word} [])"),
            format!("fn a [], {word} a;"),
        ] {
            let valid = !tree_sitter
                .parse(&source, None)
                .unwrap()
                .root_node()
                .has_error();
            // Tree-sitter reads the word for `create` first, where no name can
            // stand and so none is reserved, and uses that token for `assign`.
            let shared =
                source.starts_with("a = ") && ["if", "end", "other", "nil", "nill"].contains(&word);
            let valid = valid && !(shared && !source.contains("new"));
            let document = reserved::parse_document(&source).unwrap();
            assert_eq!(document.diagnostics().is_empty(), valid, "{source:?}");
            if valid {
                same!(reserved, upstream, &source);
                accepted.push(source);
            }
        }
    }
    let accepted: Vec<_> = accepted.iter().map(String::as_str).collect();
    for source in [
        "a = new;",
        ". if; let a;",
        "@ new;",
        "<+ a: end>",
        "let ending;",
        "(a [] if [])",
        "(a [] new [])",
        "(a [], new [])",
    ] {
        assert!(accepted.contains(&source), "{source:?}");
    }
    for source in ["let if;", "let other;", "@ end;", "<- end>", "~ (if) a;"] {
        assert!(!accepted.contains(&source), "{source:?}");
    }
}

#[test]
fn overlapping_keywords_follow_the_declared_preference() {
    let upstream = unsafe { LanguageFn::from_raw(tree_sitter_overlap) };
    same!(
        overlap,
        upstream,
        "run x a; run xx b;",
        "pair ina; pair ixa; pair ix a; pair in 1;",
        "within in a; within in 1;",
        "pick o; pick oo; pick o1; pick a; call o; call in;",
    );
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&upstream.into()).unwrap();
    for source in ["run xa;", "run xxa;", "within ina;"] {
        let tree = parser.parse(source, None).unwrap();
        assert!(tree.root_node().has_error(), "{source:?}");
        let document = overlap::parse_document(source).unwrap();
        assert!(!document.diagnostics().is_empty(), "{source:?}");
    }
}

#[test]
fn a_keyword_pattern_does_not_match_the_start_of_a_word() {
    let upstream = unsafe { LanguageFn::from_raw(tree_sitter_keywords) };
    same!(
        keywords,
        upstream,
        "select a; SELECT inner iN selected;",
        "Select in IN IN;",
        "count no a; count noo b; count nob; count x1 b;",
        "mark all b; mark al all;",
        "&x1; &t_Co; &t_x1; &x;",
    );
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&upstream.into()).unwrap();
    for source in [
        "selecta;",
        "select x INSERT;",
        "select x iny;",
        "mark allb;",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(tree.root_node().has_error(), "{source:?}");
        let document = keywords::parse_document(source).unwrap();
        assert!(!document.diagnostics().is_empty(), "{source:?}");
    }
}

#[test]
fn immediate_tokens_allow_no_whitespace_in_front() {
    same!(
        tokens,
        TOKENS,
        "f(x)",
        "f (x)",
        "f()",
        "f\\\n(x)",
        "10px 10 px 10% 10\npx",
        r#"" a b" "$ $" "${x}$" "$ {""#,
        "#define f(x) (x)\n",
        "#define f (x)\n",
        "#define f\n",
        "#define f()\n f (x)",
    );
}

/// One mistake must not change whether a later token has whitespace in front.
#[test]
fn a_mistake_does_not_join_or_separate_immediate_tokens() {
    use adze::pure_parser::{ParsedNode, Parser};

    fn items(node: &ParsedNode, out: &mut Vec<String>) {
        if ["call", "apply", "group"].contains(&node.kind()) {
            out.push(node.kind().to_owned());
        }
        for child in node.children() {
            items(child, out);
        }
    }
    let mut parser = Parser::new();
    parser.set_language(&joined::LANGUAGE).unwrap();
    for (source, error, expected) in [
        ("a ! (b);", 2, "apply group"),
        ("a) (b);", 1, "apply group"),
        // The space is before the mistake, not before the parenthesis.
        ("a !(b);", 2, "call"),
        ("a; ! (b); f(x);", 3, "group call"),
        ("f(! x); g(y);", 2, "call call"),
        ("f(x x) ; g (y);", 4, "call apply group"),
        // One error covers both signs and the space between them.
        ("f ! ! (x); g(y);", 2, "apply group call"),
        ("= = f (x); g(y);", 0, "apply group call"),
        ("f(x; g (y); h(z);", 3, "call apply group call"),
        ("f ( ( x); g(y); h (z);", 4, "apply group call apply group"),
    ] {
        let result = parser.parse_string(source);
        let errors: Vec<_> = result.errors.iter().map(|error| error.position).collect();
        assert_eq!(errors, [error], "{source:?}");
        let mut found = Vec::new();
        items(result.root.as_ref().unwrap(), &mut found);
        assert_eq!(found.join(" "), expected, "{source:?}");
    }
}

#[test]
fn low_precedence_text_yields_to_other_tokens_and_separators() {
    same!(
        tokens,
        TOKENS,
        "#define a 1 + (2)\n",
        "#define a \\\n  first \\\n  second\n",
        "#define a \\\r\n  b\r\n",
        "#define a #include\n",
        "#define a a\n#include b",
    );
}

/// The first comment comes before any scan, and one can begin inside another.
#[test]
fn comments_have_parts_from_the_lexer_and_the_scanner() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_parts) };
    same!(
        parts,
        language,
        "# a",
        "##\n\nx:",
        "##",
        "#= a #= b =# =# x(y) # c\n#\n",
        "a(b) c: # ## #\nd",
        "\n # a\n#=\n=#a:",
        "a #=x=#: b(c)",
    );
}

/// The scanner's comment is an extra in one place and a required part in another.
#[test]
fn a_rule_can_require_an_extra_from_the_scanner() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_notes) };
    same!(
        notes,
        language,
        "a\n",
        "~x~a 1 ~b~ 2\n",
        "a~x~1\nb ~x~~y~ \n",
        " ~n~ a 1.f2\n",
        "a\n~x~b 3\n",
    );
}

/// White space that a pattern also matches does not always end the search.
#[test]
fn tokens_behind_white_space_can_win() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_behind) };
    same!(
        behind,
        language,
        "t:a end\n",
        "t: a  b end\n",
        "t:end\n",
        "t:a b  \n",
        "l:a bc  d;\n",
        "b:{ab c {d }\n",
        "b: x{y  {z}\n",
        "t:a # b\nt:end\n# d",
        "l:a # b;\n",
    );
    // The input can end inside what separates tokens.
    for source in ["t:# a", "l: #", "b:# a"] {
        let document = behind::parse_document(source).unwrap();
        assert!(!document.diagnostics().is_empty(), "{source:?}");
    }
}

/// A state of Tree-sitter can stand for several of Adze's that end different
/// rules. The parts decide which rule it is.
#[test]
fn a_shared_state_reduces_by_the_rule_of_the_parts() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_twins) };
    same!(
        twins,
        language,
        "b(b()...)\n",
        "b(b(b)...)\n",
        "new(t);b(new()...)\n",
        "p.w(a(p()...)...)\n",
        "if a !d;[b!c]\n",
    );
    // The space rules out a mark, and only a test has another `!`.
    let document = twins::parse_document("[b !c]\n").unwrap();
    assert!(!document.diagnostics().is_empty());
}

/// A token stays the same through the reductions in front of it, although some
/// states on the way would read less.
#[test]
fn a_token_is_not_read_again_after_a_reduction() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_lists) };
    same!(
        lists,
        language,
        "w(a b \\\n  c)",
        "w(a \\\n b\\#  c)\n",
        "a \\\n b",
    );
}

/// The rest of the first comment can also match the blanks.
#[test]
fn a_comment_can_begin_behind_the_blanks_of_another() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_lists) };
    same!(
        lists,
        language,
        "a\n--  --\nb",
        "----\n-- -- \n--\n--",
        "--   --  --\na -- b",
    );
}

/// No token follows, so all of the white space is skipped. Searching the rest
/// of it again after each character took minutes here.
#[test]
fn trailing_white_space_takes_linear_time() {
    let started = std::time::Instant::now();
    let spaces = format!("a{}", " ".repeat(100_000));
    let document = shell::parse_document(&spaces).unwrap();
    assert!(document.diagnostics().is_empty());
    let lines = format!("a{}", "\n".repeat(100_000));
    let document = readings::parse_document(&lines).unwrap();
    assert!(document.diagnostics().is_empty());
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

/// The scanner would end the statement with the rest of the text.
#[test]
fn a_stray_token_does_not_hide_the_rest() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_strays) };
    same!(strays, language, "a\nb (c)\n", "(a)", "a (b (c))\nd");
    same!(strays, language, "! a (b)\nc", "! a (b) : c\nd (e)");
    same!(strays, language, "! a (b) as\nc", "! a (b) c\nd (e)");
    for source in ["a )\nb", "a (b) ) c", "(a ( b\nc"] {
        let document = strays::parse_document(source).unwrap();
        assert!(!document.diagnostics().is_empty(), "{source:?}");
    }
}

/// The tree does not show the white space or the byte order mark before its
/// root, but an edit there still changes what follows.
#[test]
fn an_edit_in_front_of_the_root_is_read() {
    let typed = ["1 ", " ", "\n", "\u{feff}", "\u{feff}2", "]"];
    for old in ["\n\n[1]\n{}", " 1 2", "[1]", "\u{feff}3 4", "\u{feff}\n3"] {
        edit_everywhere(&json::LANGUAGE, old, &typed, |_| {});
    }
}

/// No precedence decides here, only the order in which Tree-sitter works.
#[test]
fn equal_readings_are_chosen_as_in_tree_sitter() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_ties) };
    same!(
        ties,
        language,
        "a * b;",
        "a(b);",
        "a(b)(c);",
        "a (b), c;",
        "a b;",
        "a b c;",
        "a * b(c);",
        "a(b * c);",
        "a b(c * d);",
        "a b(c * d, e);",
        "a<b> c;",
        "a<b> * c;",
        "a < b, c > (d);",
        "a<b<c> > d;",
        "a((b));",
        "a(*b);",
        "a * (b);",
        "const a * b;",
        "a . . b;",
        "a (b)(c), *d;",
        "{a * b; c}",
        "{a}",
        "{}",
        "{a b; {c, d}; {e}}",
        "{{a}; {}}",
        "a(b * c(d));",
        "a(b, c) * d;",
        "a<b>(c);",
        "a<b, c>(d)(e);",
        "a<b * c> * d;",
    );
}

/// Parts of repetitions that meet in different ways.
#[test]
fn repetitions_are_joined_as_in_tree_sitter() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_orders) };
    same!(
        orders,
        language,
        "(1, 2, 3);",
        "# one\n((1, 2), 3, # two\n 4);",
        "const a[] b;",
        "const a[b] c;",
        "static const a[] b;",
        "static auto a = 1;",
        "static const a;",
        "auto static auto b;",
        "auto auto # one\n const (1);",
        "static static a c[][];",
        "auto auto a c[][][b];",
        "const static { a; b c; }",
        "const static { auto auto a = b; static static c; } static const const 1;",
        "a[b][c] d; a[] b; const const a b;",
    );
}

/// The place of a hidden repetition in the grammar decides, or a difference
/// far below two equal nodes.
#[test]
fn statements_are_nested_as_in_tree_sitter() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_shell) };
    same!(
        shell,
        language,
        "a @ b | b @ | c > d",
        "(a | b > c)",
        "(a | b | c > d)",
        "(a | b | c | d || e)",
        "{ a | b | c > d\n }",
        "{ a\nb | c | d\nf < e\n}> f",
        "{ a;b | c | d; }",
        "{\nb\na | s | t\n< c\n}> d\n",
        "{a ; e | b | b \n< f;}",
        "{a \n< f | b | (h | i > j) \n< f;}",
        "a || b | c > d; { (a > b || c) | d; }",
        "# =",
        "# ===",
        "#=====; # ====",
    );
}

/// The scanner has a token for one reading only after its first reduction.
#[test]
fn a_reading_asks_the_scanner_again_after_a_reduction() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_again) };
    same!(
        again,
        language,
        "a - b;",
        "a - b!;",
        "a - b?;",
        "a - b; c - d!; e - f?;",
        "{x a. b.",
        "{x a. b.}---",
        "{x a. {y b. c.}--- a - b;",
    );
}

#[test]
fn a_scanner_token_behind_an_empty_one_waits_for_it() {
    macro_rules! both {
        ($($source:expr),+ $(,)?) => {
            let plain = unsafe { LanguageFn::from_raw(tree_sitter_tails) };
            let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_tails) };
            same!(tails, plain, $($source),+);
            same!(forked_tails, forked, $($source),+);
        };
    }
    both!(
        "a: b;\nEND\nrest\n= rest\n",
        "a: b;\nEND\n\n= note\nrest\n",
        "a: b;\nEND\n= note\n= note\n\n# rest",
        "a: b; = note\nEND line\n= rest",
        "a: b;\nEND # line\n\n# rest",
        "a: b;\nEND\n\n# rest\n",
        "END\n",
        "END",
        "END\n= note",
    );
    // The scanner also reads bytes that are no text.
    let mut parser = adze::pure_parser::Parser::new();
    parser.set_language(&tails::LANGUAGE).unwrap();
    for source in [&b"END\n= note\nrest"[..], b"END\n= note\n\xff"] {
        let parsed = parser.parse_bytes(source);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert_eq!(parsed.root.unwrap().end_byte, source.len());
    }
}

#[test]
fn repetitions_calls_and_empty_tokens_end_as_in_tree_sitter() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_calls) };
    same!(
        calls,
        language,
        "def a: b; def c: d; e",
        "def a: b; def c: d;",
        "def a: def b: c; def d: e; f; g(h)",
        "all let a; let b; let c; d",
        "all let a; let b;",
        "def a: b(c) <<x #{f(a) do b end} y>> do d end;",
        "def a: b <<#{f (a) }#{f do end }#{f}>>;",
        "<<#{f(a) }>> def a: @12!; @!",
        "? .b c",
        "? ..b .c",
        "? b ..c",
    );
    for bad in ["def a: @ 1!;", "def a: @1 2!;", "<<#{f(a) b}>> def a: b;"] {
        let document = calls::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

/// Where most decisions are open, Tree-sitter drops many readings on the way.
#[test]
fn text_that_can_mean_anything_is_read_as_in_tree_sitter() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_stars) };
    let parts = ["a", " ", "*", "~"];
    for length in 1..=6u32 {
        for number in 0..4usize.pow(length) {
            let part = |place| parts[number / 4usize.pow(place) % 4];
            let source: String = (0..length).map(part).collect();
            same!(stars, language, source.as_str());
        }
    }
    for bad in ["", "a1", "*a ~A"] {
        let document = stars::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
    same!(stars, language, "*a\tb*", "\ta\t b~");
    // An error is at the text that nothing can read, not at the tab before it.
    let document = stars::parse_document("*a\t1").unwrap();
    assert_eq!(document.diagnostics()[0].start_byte, 3);
}

/// Comments with parts, read by the scanner or not, beside equal readings.
#[test]
fn comments_with_parts_do_not_change_the_choice_of_a_reading() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_twigs) };
    same!(
        twigs,
        language,
        "xxxxx",
        "xx xx /*a*/ x",
        "xx %a% xxx",
        "xx %a% xxx /*b*/ xx %c% %d%",
        "a.b();",
        "a.b(); b.c(); c.d(); xxxxx",
        "a.b(); %a% b.c(); /*b*/ c.d(); xxxxx d.e(); e.a();",
    );
}

/// The parser takes Tree-sitter's steps, which find one reading. The others
/// still show up for a caller that asks, and count for one that sets a limit.
#[test]
fn a_document_finds_its_ambiguities_when_asked() {
    let source = "a * b;";
    let document = ties::parse_document(source).unwrap();
    // The limit is for parses that start inside, not for this document.
    let [found] = with_ambiguity_limit(0, || document.ambiguities()) else {
        panic!("{:?}", document.ambiguities())
    };
    assert_eq!(found.selection_reason, SelectionReason::TreeSitterOrder);
    let nodes = found.alternatives[found.selected.unwrap()].node_count;
    assert!(nodes > 1 && found.alternatives.len() > 1);
    assert_eq!(document.clone().ambiguities(), std::slice::from_ref(found));

    let refused = with_ambiguity_limit(0, || ties::parse_document(source)).unwrap();
    assert_eq!(refused.outcome(), ParseOutcome::Failed);
    let refused = &refused.diagnostics()[0].message;
    assert!(refused.contains("limit"), "{refused}");
}

/// A mistake elsewhere does not hide the other readings of a part. They belong
/// to Adze's own repair, so none of them is said to be the one in the document.
#[test]
fn a_mistake_does_not_hide_ambiguities() {
    for source in ["a * b; +", "a * b; c * ;", "a * b"] {
        let document = ties::parse_document(source).unwrap();
        assert!(!document.diagnostics().is_empty(), "{source:?}");
        let [found] = document.ambiguities() else {
            panic!("{source:?}: {:?}", document.ambiguities())
        };
        assert!(found.alternatives.len() > 1, "{source:?}: {found:?}");
        assert_eq!(found.selected, None, "{source:?}");
    }
    let one = ties::parse_document("a; +").unwrap();
    assert!(one.ambiguities().is_empty(), "{:?}", one.ambiguities());
}

/// Each parse has its own C scanner, so threads that parse with the same and
/// with other grammars at once do not see each other's scanner state.
#[test]
fn threads_do_not_share_the_state_of_a_scanner() {
    type Parse = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;
    let inputs: [(Parse, &str); 8] = [
        (comments::parse_document, r#""a""b"%-"c""d"%+"e""f""#),
        (comments::parse_document, r#""a""b"%+"c""d"%-"e""f""#),
        (
            forked_comments::parse_document,
            "%-\"a\"\"b\" [=[ %+ ]=]\"c\"\"d\"",
        ),
        (readings::parse_document, "@a /* one */ b;"),
        (readings::parse_document, "/* first */ a /* two */;"),
        (readings::parse_document, "a /b;"),
        (ties::parse_document, "a * b;"),
        (features::parse_document, "let a = 1\nlet b, c: []T = a"),
    ];
    let describe = |index: usize| {
        let (parse, source) = inputs[index];
        let document = parse(source).unwrap();
        format!("{document:?} {:?}", document.ambiguities())
    };
    let start = std::sync::Barrier::new(8);
    let results: Vec<Vec<String>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|worker| {
                let (describe, start) = (&describe, &start);
                scope.spawn(move || {
                    start.wait();
                    let mut found = vec![String::new(); 8];
                    for step in 0..400 {
                        let index = (step * 3 + worker) % 8;
                        let text = describe(index);
                        assert!(step < 8 || found[index] == text);
                        found[index] = text;
                    }
                    found
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let alone: Vec<_> = (0..8).map(describe).collect();
    assert!(results.iter().all(|result| *result == alone));
}

/// White space and hidden extras at the start are not part of the root.
#[test]
fn the_root_starts_where_it_does_in_tree_sitter() {
    let shell = unsafe { LanguageFn::from_raw(tree_sitter_shell) };
    let notes = unsafe { LanguageFn::from_raw(tree_sitter_notes) };
    let ties = unsafe { LanguageFn::from_raw(tree_sitter_ties) };
    same!(shell, shell, "  a | b", " ", "");
    same!(notes, notes, " a 1\n", "~x~ a 1\n", " ~x~a\n");
    same!(ties, ties, "\n a * b;", "\n", "");
}

/// An extra that a rule needs, and a token that the scanner did not offer.
#[test]
fn a_state_that_expects_a_comment_does_not_skip_it() {
    macro_rules! both {
        ($($source:expr),+ $(,)?) => {
            let plain = unsafe { LanguageFn::from_raw(tree_sitter_breaks) };
            let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_breaks) };
            same!(breaks, plain, $($source),+);
            same!(forked_breaks, forked, $($source),+);
        };
    }
    both!(
        "let a #x#",
        "let a #x# let b = c;",
        "let a = b #x# #y# c",
        "#x# let #y# a;",
        "a @ b <c> @",
        "(@ 12 @ #x# 3) @",
        "\"x ~\n  y\" a ~\n b",
        "\" ~\n ~\n\" \"~\n~\n#x\"",
    );
    // Beside a mistake, the scanner is asked for the same tokens.
    for (source, expected) in [("let a #x#;", ";"), ("a @ b ? c @ d", "?")] {
        for document in [
            breaks::parse_document(source).unwrap(),
            forked_breaks::parse_document(source).unwrap(),
        ] {
            let mistakes: Vec<_> = (document.diagnostics().iter())
                .map(|mistake| &source[mistake.byte_span()])
                .collect();
            assert_eq!(mistakes, [expected]);
        }
    }
}

#[test]
fn a_separator_of_letters_does_not_split_a_word() {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_bounds) };
    same!(bounds, language, "@abc", "@ a");
    for bad in ["abc", "abcbc", "ab bc"] {
        let document = bounds::parse_document(bad).unwrap();
        assert!(!document.diagnostics().is_empty(), "{bad:?} must fail");
    }
}

#[cfg(feature = "go")]
#[test]
fn go_source() {
    same!(go, tree_sitter_go::LANGUAGE, include_str!("sample.go"));
}

/// After an edit, `reparse` keeps what it can, and the document is the one that
/// a parse from the start gives.
#[test]
fn a_document_after_an_edit_equals_a_fresh_one() {
    use adze::document::{ParseOptions, SourceEdit};

    fn nodes(document: &AdzeDocument) -> Vec<String> {
        let mut found = vec![format!("{:?}", document.diagnostics())];
        let mut open = vec![document.tree().root()];
        while let Some(node) = open.pop() {
            found.push(format!("{:?} {:?}", node.record(), node.field_name()));
            open.extend(
                (0..node.child_count())
                    .rev()
                    .filter_map(|index| node.child(index)),
            );
        }
        found
    }
    type Parse = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;
    fn check(parse: Parse, text: &str, typed: &[&str], different: &mut Vec<String>) -> usize {
        let old = parse(text).unwrap();
        let mut count = 0;
        for start in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
            let next = text[start..].chars().next().map_or(0, char::len_utf8);
            let insert = typed.iter().map(|typed| (start, *typed));
            for (end, typed) in insert.chain([(start + next, ""), (start + next, typed[0])]) {
                let new = format!("{}{typed}{}", &text[..start], &text[end..]);
                let edit = SourceEdit {
                    start_byte: start,
                    old_end_byte: end,
                    new_end_byte: start + typed.len(),
                };
                let edited = old.reparse(&new, &[edit], ParseOptions::default()).unwrap();
                assert!(edited.metadata().incremental_used);
                count += 1;
                let (edited, fresh) = (nodes(&edited), nodes(&parse(&new).unwrap()));
                if edited != fresh {
                    let line = edited.iter().zip(&fresh).find(|(a, b)| a != b);
                    different.push(format!("{text:?} -> {new:?}\n  {line:?}"));
                }
            }
        }
        count
    }
    let mut different = Vec::new();
    let mut count = 0;
    let json = r#"{"a": [1, -2.5e10, "x é"], "b": {"c": true}} // end"#;
    for (parse, text, typed) in [
        (
            json::parse_document as Parse,
            json,
            &["]", "1", "\"", " ", ","][..],
        ),
        (
            calls::parse_document,
            "def a: b(c) <<x #{f(a) do b end} y>> do d end; e",
            &["(", "x", " ", "<<", ">>", "}"],
        ),
        (
            comments::parse_document,
            "a: #!b c\nd/* e */: [=[ f ]=] g ( h ) # i",
            &[" ", "=", "]=]", "*/", "/*", "\n", "#", "!"],
        ),
        (
            wrapped::parse_document,
            "one = a (b c) d; two = e: x; three = f;",
            &["x", " ", "(z) ", ";"],
        ),
        (
            ties::parse_document,
            "a * b; c * d;\nx",
            &["*", ";", " ", "a"],
        ),
        (
            trivia::parse_document,
            "( ) # one\n!#two\n#three\n( #four\n ) a ~ b ^^ [=a end",
            &["^", "#", "(", "\n", "a"],
        ),
        (stacks::parse_document, "a", &["a", "(", ")", "[", " "]),
        (
            stars::parse_document,
            "*a\t1* b",
            &["*", "a", "1", " ", "\t"],
        ),
        (lists::parse_document, "a, b, c", &["a", ",", " ", ";"]),
        (shell::parse_document, "a | b c\n", &["a", "|", "\n", " "]),
        (
            notes::parse_document,
            "~x~a 1 ~b~ 2\na\n",
            &["~", "1", "a", " ", "\n"],
        ),
    ] {
        count += check(parse, text, typed, &mut different);
    }
    let differ = different.len();
    assert!(
        differ == 0,
        "{differ} of {count}:\n{}",
        different.join("\n")
    );
}

/// The language knows the kind of each node but `ERROR`.
fn assert_named_by_language(tree: Tree) {
    let language = tree.language();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        let id = node.kind_id();
        if node.is_error() {
            assert_eq!((id, node.kind()), (u16::MAX, "ERROR"));
        } else {
            assert_eq!(language.node_kind_for_id(id), Some(node.kind()));
            assert_eq!(language.node_kind_is_named(id), node.is_named());
        }
        pending.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
}

/// Broken text gives Tree-sitter's tree, and a diagnostic for each mistake.
macro_rules! same_mistakes {
    ($($module:ident, $language:expr, $($source:expr),+;)+) => {
        $($({
            let (source, language): (&str, LanguageFn) = ($source, $language);
            let (has_error, expected) = reference_tree(language, source);
            assert!(has_error, "{source:?} is valid");
            let document = $module::parse_document(source).unwrap();
            assert_eq!(imported_tree(&document), expected, "{source:?}");
            assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
            assert!(!document.diagnostics().is_empty(), "{source:?}");
            assert_eq!(document.metadata().error_count, document.diagnostics().len());
            assert_named_by_language(Tree::from_document(
                Arc::new(
                    Language::from_generated(
                        $module::GRAMMAR_NAME,
                        &$module::LANGUAGE_DESCRIPTOR_V2,
                        &$module::START_IDENTITY,
                    )
                    .unwrap(),
                ),
                &document,
            ));
            for diagnostic in document.diagnostics() {
                let [id] = diagnostic.related_nodes[..] else {
                    panic!("{source:?}: {diagnostic:?}");
                };
                let node = document.tree().node(id).unwrap();
                assert!(node.is_error() || node.is_missing(), "{source:?}");
            }
        })+)+
    };
}

/// A hidden rule around one node has no node of its own, as in the parsers that
/// Adze's tables drive, and its field goes to that node. So code that asks for a
/// field or a child gets a node with a name.
#[test]
fn a_hidden_rule_around_one_node_has_no_node() {
    fn field<'d>(node: AdzeNode<'d>, name: &str) -> (Option<&'d str>, bool, &'d str) {
        let child = node.child_by_field_name(name).unwrap();
        let text = child.utf8_text().unwrap();
        (child.kind_name(), child.is_named(), text)
    }
    let document = json::parse_document(r#"{"a": 1}"#).unwrap();
    let object = document.tree().root().child(0).unwrap();
    assert_eq!(object.kind_name(), Some("object"));
    let pair = object.child(1).unwrap();
    assert_eq!(field(pair, "key"), (Some("string"), true, "\"a\""));
    assert_eq!(field(pair, "value"), (Some("number"), true, "1"));
    assert_eq!(pair.child_count(), 3);
    assert_eq!(document.tree().node_count(), 11);

    // This grammar has conflicts, a supertype and a rule around that.
    let document = features::parse_document("let a = b.c").unwrap();
    let statement = document.tree().root().child(0).unwrap();
    assert_eq!(statement.kind_name(), Some("let_statement"));
    let value = field(statement, "value");
    assert_eq!(value, (Some("selector"), true, "b.c"));

    // Here the child has another field than the rule. Neither may be lost, so
    // the rule keeps its node.
    let document = wrapped::parse_document("a = b : c;").unwrap();
    let entry = document.tree().root().child(0).unwrap();
    let note = entry.child_by_field_name("note").unwrap();
    assert_eq!((note.kind_name(), note.is_named()), (Some("_note"), false));
    assert_eq!(field(note, "text"), (Some("word"), true, "c"));
}

/// Each way to a node finds the same one, whatever the document leaves out.
#[test]
fn every_way_to_a_node_finds_the_same_one() {
    fn check(document: AdzeDocument) -> usize {
        let tree = document.tree();
        for number in 0..tree.node_count() {
            let node = tree.node(NodeId::new(number)).unwrap();
            let edges: Vec<_> = node.child_edges().collect();
            assert_eq!(node.child_count(), edges.len());
            let hidden =
                !node.is_visible() && node.record().alias_symbol_id().is_none() && !node.is_error();
            if let ([only], true, true) = (&edges[..], hidden, number > 0) {
                let inner = only.field_name();
                let kept = inner.is_some() && node.field_name().is_some();
                assert!(kept && inner != node.field_name(), "{node:?}");
            }
            for (index, edge) in edges.iter().enumerate() {
                let child = node.child(index).unwrap();
                assert_eq!(Some(child.node_id()), edge.child().map(|it| it.node_id()));
                assert_eq!(child.parent_id(), Some(node.node_id()));
                assert_eq!(child.child_index(), Some(index));
                assert_eq!(child.field_name(), edge.field_name());
                assert_eq!(child.field_name(), node.field_name_for_child(index));
                let next = node.child(index + 1).map(|next| next.node_id());
                assert_eq!(child.next_sibling().map(|next| next.node_id()), next);
            }
        }
        tree.node_count()
    }
    let mut count = 0;
    for source in [
        "1 + 2 * 3 - 4 / 5 % 6",
        "let b, c: []T = a\n\n  a = b;b += 0x1F",
        "#1 true true\r\n\n\r\n",
        "if a == b { return } else { let d; f(T(x), ",
    ] {
        count += check(features::parse_document(source).unwrap());
    }
    for source in ["a _ 1 #! {a b} [1]", "(1;a)(#!;b)[", "<#!a>"] {
        count += check(choices::parse_document(source).unwrap());
    }
    for source in ["unit 1; unit a; pick b.c;", "[a + b] = (c, 1", "def a b"] {
        count += check(queried::parse_document(source).unwrap());
    }
    for source in ["one = a (b c (d) ()) : x; b = c;", "a = (b : c;"] {
        count += check(wrapped::parse_document(source).unwrap());
    }
    assert!(count > 150, "{count}");
}

/// Text with mistakes gives Tree-sitter's tree, with its `ERROR` and `MISSING`
/// nodes, and a diagnostic for each of them.
#[test]
fn mistakes_give_the_tree_of_tree_sitter() {
    unsafe {
        same_mistakes!(
            json, tree_sitter_json::LANGUAGE,
            "[1, 2 3]", "{\"a\": }", "{\"a\" 1, \"b\": [}", "[1", "]", "nul [1]", "[\"a\", é]";
            calls, LanguageFn::from_raw(tree_sitter_calls),
            "def a b;", "def a: b", "<<#{f(a) b}>> def a: b;", "def a: f(;";
            comments, LanguageFn::from_raw(tree_sitter_comments),
            "a: [=[ one ]=] = b: /* two */ c:", "a /* b */ b:", "( a";
            trivia, LanguageFn::from_raw(tree_sitter_trivia),
            "()", "! a", "a ^ b", "[= a";
            wrapped, LanguageFn::from_raw(tree_sitter_wrapped),
            "one = a (b c d;", "a = ; b = c;";
        );
    }
}

/// The source text of every node of this kind without an error inside.
fn intact<'a>(document: &AdzeDocument, source: &'a str, kind: &str) -> Vec<&'a str> {
    let mut nodes = vec![document.tree().root()];
    let mut found = Vec::new();
    while let Some(node) = nodes.pop() {
        nodes.extend(
            (0..node.child_count())
                .rev()
                .filter_map(|at| node.child(at)),
        );
        if node.kind_name() == Some(kind) && !node.has_error() {
            found.push(&source[node.byte_range()]);
        }
    }
    found
}

/// The scanner goes on offering empty tokens once a guess has closed a bracket.
/// That was an internal error without a tree.
#[test]
fn unfinished_blocks_keep_a_tree() {
    let plain = unsafe { LanguageFn::from_raw(tree_sitter_blocks) };
    let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_blocks) };
    let valid = "def f(a):\n  g(a)\n  def h():\n    k(a, b)\nm";
    same!(blocks, plain, valid, "g(a,\nb)\n");
    same!(forked_blocks, forked, valid, "g(a,\nb)\n", "g(!)\n");
    for (source, kept) in [
        ("a(b)\ndef f(a):\n  g(a", &["a(b)"][..]),
        ("a(b)\ndef f(a):\n  g(", &["a(b)"]),
        ("a(b)\ndef f(a):\n  h(c)\n  g(a,", &["a(b)", "h(c)"]),
        ("a(b)\ndef f(a):\n", &["a(b)"]),
        ("a(b)\ndef f(a", &["a(b)"]),
    ] {
        for document in [
            blocks::parse_document(source).unwrap(),
            forked_blocks::parse_document(source).unwrap(),
        ] {
            assert_eq!(document.outcome(), ParseOutcome::Recovered, "{source:?}");
            let [mistake] = document.diagnostics() else {
                panic!("{source:?}: {:?}", document.diagnostics())
            };
            assert_eq!(mistake.end_byte, source.len(), "{source:?}");
            assert_eq!(mistake.found.as_deref(), Some("end of input"), "{source:?}");
            assert_eq!(intact(&document, source, "call"), kept, "{source:?}");
        }
    }
}

/// A line cannot end inside brackets. The missing bracket belongs in front of
/// the line break, or the scanner never sees the end of that line.
#[test]
fn a_missing_bracket_is_one_mistake_where_lines_matter() {
    let rest = "h(b, c)\n".repeat(12);
    let plain = unsafe { LanguageFn::from_raw(tree_sitter_blocks) };
    let forked = unsafe { LanguageFn::from_raw(tree_sitter_forked_blocks) };
    let check = |document: AdzeDocument, source: &str, found: &[&str], lines: usize| {
        let mistakes: Vec<_> = (document.diagnostics().iter())
            .map(|mistake| &source[mistake.byte_span()])
            .collect();
        assert_eq!(mistakes, found, "{source:?}");
        let kept = intact(&document, source, "line");
        assert_eq!(kept.len(), lines, "{source:?}: {kept:?}");
    };
    for (first, found, lines) in [
        ("g(a, k(b)\n", "h", 11),
        ("g(a,, b)\n", ",", 12),
        ("g(a))\n", ")", 12),
        // Without `def`, this is a call, and the `:` is the first surprise.
        ("f(a):\n  h(b, c)\n", ":", 13),
    ] {
        let source = format!("{first}{rest}");
        same_mistakes!(blocks, plain, &*source; forked_blocks, forked, &*source;);
        for document in [blocks::parse_document, forked_blocks::parse_document] {
            check(document(&source).unwrap(), &source, &[found], lines);
        }
    }
    // Here Tree-sitter 0.27.3 reads `g(a h(b, c) h(b, c)` without the name `h`
    // and the later `h(b`, or puts everything in one mistake. This test links an
    // older version, so `engine/parity` checks that.
    let source = format!("g(a\n{rest}");
    let document = blocks::parse_document(&source).unwrap();
    check(document, &source, &["h", "h"], 10);
    let document = forked_blocks::parse_document(&source).unwrap();
    check(document, &source, &["h"], 0);
}

/// Stop a parse at each place where it asks. Nothing of it may reach the next.
#[test]
fn a_parse_stops_everywhere_and_leaves_nothing_behind() {
    use adze::document::{ParseOptions, SourceEdit};
    use adze::errors::ParseErrorReason;
    use adze::parse_stop::{StopCause, stop_after};
    macro_rules! stops {
        ($module:ident, $($source:expr),+) => {$({
            let source: &str = $source;
            let parse = || $module::parse_document(source);
            let show = |document: &AdzeDocument| {
                let mut nodes = vec![document.tree().root()];
                let mut shown = format!("{:?}", document.diagnostics());
                while let Some(node) = nodes.pop() {
                    shown += &format!(" {:?} {:?}", node.kind_name(), node.byte_range());
                    nodes.extend((0..node.child_count()).filter_map(|at| node.child(at)));
                }
                shown
            };
            let whole = show(&parse().unwrap());
            let mut questions = 0;
            loop {
                let (document, reached) = stop_after(questions, parse);
                if !reached {
                    assert_eq!(show(&document.unwrap()), whole, "{source:?}");
                    break;
                }
                let errors = document.unwrap_err();
                assert!(
                    matches!(
                        errors.as_slice(),
                        [error] if error.start == 0
                            && error.end == 0
                            && matches!(
                                error.reason,
                                ParseErrorReason::Stopped(StopCause::StopFlag)
                            )
                    ),
                    "{questions} in {source:?}: {errors:?}"
                );
                assert_eq!(show(&parse().unwrap()), whole, "{questions} in {source:?}");
                questions += 1 + questions / 20;
            }
            assert!(questions > 1, "{source:?} never asks");
            // The same for a later version of the text.
            let (old, mut questions) = (parse().unwrap(), 0);
            let new = format!("{source} ");
            let edit = SourceEdit {
                start_byte: source.len(),
                old_end_byte: source.len(),
                new_end_byte: new.len(),
            };
            let again = || old.reparse(&new, &[edit], ParseOptions::default());
            let next = show(&again().unwrap());
            loop {
                let (document, reached) = stop_after(questions, again);
                let Err(errors) = document else {
                    assert!(!reached && questions > 1, "{source:?}");
                    assert_eq!(show(&document.unwrap()), next, "{source:?}");
                    break;
                };
                assert!(reached && errors.len() == 1, "{errors:?}");
                assert!(matches!(errors[0].reason, ParseErrorReason::Stopped(_)));
                assert_eq!(show(&again().unwrap()), next, "{questions} in {source:?}");
                questions += 1 + questions / 20;
            }
            // A search for other readings that stops is not the last word.
            let document = parse().unwrap();
            let all = format!("{:?}", parse().unwrap().ambiguities());
            for questions in [0, 1, 5, 20] {
                let (found, reached) = stop_after(questions, || document.ambiguities().len());
                assert!(!reached || found == 0);
            }
            assert_eq!(format!("{:?}", document.ambiguities()), all);
        })+};
    }
    // Valid text takes Tree-sitter's own steps, and a mistake the driver.
    stops!(ties, "a * b; a<b<c> > d; {a(b * c)}", "a * b; a<b ? c; (d");
    stops!(stacks, "[ a -b c ];", "[ a -b c ]; a ? b; [ a ];");
    stops!(
        comments,
        r#""a" a: /* two */ b: # c"#,
        "a: /* one */ ) # two\n b:"
    );
    stops!(
        forked_comments,
        r#""a" a: /* two */ b: # c"#,
        "a: /* one */ ) # two\n b:"
    );
    stops!(json, "[1, {\"a\": null}]", "[1, {\"a\" null}, ]");
    // In a text this long, Tree-sitter's steps ask on the way too.
    stops!(
        json,
        &"[1, {\"a\": null}]\n".repeat(40),
        &"[1, {\"a\" null}, ]\n".repeat(40)
    );
}

/// A limit also holds while the mistakes are described, so that the first look
/// at them is no surprise. Without one, that is work for whoever looks.
#[test]
fn a_time_limit_ends_long_parses_with_and_without_mistakes() {
    use adze::errors::ParseErrorReason;
    use adze::parse_stop::{StopCause, with_time_limit};
    use std::time::Duration;
    for part in ["[1, {\"a\": null}],\n", "[1, {\"a\" null}, ]],\n"] {
        let source = part.repeat(100_000);
        let limited = |limit| with_time_limit(limit, || json::parse_document(&source));
        let errors = limited(Duration::from_millis(5)).unwrap_err();
        let [error] = errors.as_slice() else {
            panic!("{errors:?}")
        };
        let time = matches!(
            error.reason,
            ParseErrorReason::Stopped(StopCause::TimeLimit)
        );
        assert!(time, "{error:?}");
    }
    let source = "[1, {\"a\" null}, ]],\n".repeat(50);
    let limited = with_time_limit(Duration::from_secs(3600), || json::parse_document(&source));
    let free = json::parse_document(&source).unwrap();
    assert_eq!(limited.unwrap().diagnostics(), free.diagnostics());
}

/// A limit around the first look at the diagnostics counts as well, if the parse
/// had none. An empty list would mean that the text has no mistake.
#[test]
fn a_limit_ends_the_search_for_mistakes_after_the_parse() {
    use adze::parse_stop::{StopCause, with_stop_flag, with_time_limit};
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    let flag = Arc::new(AtomicBool::new(true));
    let source = "[1, {\"a\" null}, ]],\n".repeat(50);
    let document = json::parse_document(&source).unwrap();
    for cause in [StopCause::TimeLimit, StopCause::StopFlag] {
        let look = || match cause {
            StopCause::TimeLimit => with_time_limit(Duration::ZERO, || document.diagnostics()),
            _ => with_stop_flag(&flag, || document.diagnostics()),
        };
        let [stopped] = look() else {
            panic!("{:?}", look())
        };
        assert_eq!(stopped.message, cause.to_string());
        assert_eq!(stopped.byte_span(), 0..0);
        assert!(stopped.to_string().starts_with(&cause.to_string()));
    }
    // Nothing of it stays.
    let found = with_time_limit(Duration::from_secs(3600), || document.diagnostics());
    assert!(found.len() > 50, "{}", found.len());
    let again = json::parse_document(&source).unwrap();
    assert_eq!(found, again.diagnostics());
    // A text without mistakes needs no search.
    let valid = json::parse_document("[1]").unwrap();
    assert!(with_stop_flag(&flag, || valid.diagnostics()).is_empty());
}

/// Programs that read the message of a diagnostic, or the JSON, get the same
/// form from every parser. Only the displayed text is a sentence.
#[test]
fn messages_have_the_form_that_programs_read() {
    let document = json::parse_document("[1,,2]").unwrap();
    let [found] = document.diagnostics() else {
        panic!("{:?}", document.diagnostics())
    };
    let expected = found.expected.join(", ");
    assert_eq!(found.message, format!(",; expected one of: {expected}"));
    let shown = found.to_string();
    let sentence =
        format!("unexpected token \",\", expected one of: {expected} at 1:4 (bytes 3..4)");
    assert_eq!(shown, sentence);

    let document = json::parse_document("[1").unwrap();
    let [found] = document.diagnostics() else {
        panic!("{:?}", document.diagnostics())
    };
    assert!(
        found.message.starts_with("end of input; expected one of: "),
        "{}",
        found.message
    );
    assert!(
        found
            .to_string()
            .starts_with("unexpected end of input, expected one of: ")
    );
}

/// Tree-sitter reads a wrong byte as no character at all.
#[test]
fn bytes_that_are_not_utf8_give_the_tree_of_tree_sitter() {
    macro_rules! check {
        ($module:ident, $language:expr, $($source:expr),+) => {{
            let compatible = Language::from_generated(
                $module::GRAMMAR_NAME,
                &$module::LANGUAGE_DESCRIPTOR_V2,
                &$module::START_IDENTITY,
            );
            let mut ours = adze::ts_compat::Parser::new();
            ours.set_language(&compatible.unwrap()).unwrap();
            let mut theirs = tree_sitter::Parser::new();
            theirs.set_language(&$language.into()).unwrap();
            $(for wrong in [
                &b"\xff"[..], b"\x80\x80", b"\xe2\x82", b"\xc0\xaf", b"\xed\xa0\x80",
                b"\xf0\x9f\x98", b"\xf5\x80\x80\x80", b"\x1a", b"\0",
            ] {
                let source: &str = $source;
                for at in (0..=source.len()).filter(|at| source.is_char_boundary(*at)) {
                    let (before, after) = source.as_bytes().split_at(at);
                    let text = [before, wrong, after].concat();
                    let tree = ours.parse(&text, None).unwrap();
                    let expected = theirs.parse(&text, None).unwrap();
                    let mut open = vec![(tree.root_node(), expected.root_node())];
                    while let Some((node, expected)) = open.pop() {
                        assert_eq!(node.kind(), expected.kind(), "{text:x?}");
                        assert_eq!(node.byte_range(), expected.byte_range(), "{text:x?}");
                        assert_eq!(node.is_error(), expected.is_error(), "{text:x?}");
                        assert_eq!(node.is_missing(), expected.is_missing(), "{text:x?}");
                        assert_eq!(
                            node.child_count(),
                            expected.child_count(),
                            "{:?}\n{}\n{}",
                            String::from_utf8_lossy(&text),
                            tree.root_node().to_sexp(),
                            expected.to_sexp()
                        );
                        open.extend((0..node.child_count()).map(|index| {
                            (node.child(index).unwrap(), expected.child(index).unwrap())
                        }));
                    }
                }
            })+
        }};
    }
    check!(
        json,
        tree_sitter_json::LANGUAGE,
        r#"[1, {"éa": null}] // b"#
    );
    let comments = unsafe { LanguageFn::from_raw(tree_sitter_comments) };
    // The scanner sees them too.
    check!(comments, comments, "a: #!b c\nd: e", "a: #b\nc: d");
}

/// Text that the grammar keeps in no node of its own stays when the children
/// are left out.
#[test]
fn an_injection_has_the_text_between_the_children() {
    use adze::query::{HighlightEvent, HighlightLanguage};
    let inside = "((note) @injection.content (#set! injection.self))";
    let language =
        HighlightLanguage::new("calls", calls::parse_document, "(name) @n", inside, "").unwrap();
    let source = "def a: b <<def f: g(#{c});>>; x";
    let document = calls::parse_document(source).unwrap();
    let mut is_open = false;
    let mut names = Vec::new();
    for event in language.highlight(&document, |_| Some(&language)).unwrap() {
        match event {
            HighlightEvent::Start(_) => is_open = true,
            HighlightEvent::End => is_open = false,
            HighlightEvent::Source(range) if is_open => names.push(&source[range]),
            HighlightEvent::Source(_) => {}
        }
    }
    assert_eq!(names, ["a", "b", "f", "g", "c", "x"]);
}

/// An editor hands each change to the old tree and then to the next parse. The
/// old nodes move as in Tree-sitter, the new tree is the one that a fresh parse
/// gives, and all changes that Tree-sitter finds are reported.
#[test]
fn an_edited_tree_moves_and_is_reused_as_in_tree_sitter() {
    use adze::ts_compat::{InputEdit, Node, Parser, Point};

    // Each node with its kind, its places and whether it is an error.
    macro_rules! places {
        ($tree:expr) => {{
            let mut found = Vec::new();
            let mut open = vec![$tree.root_node()];
            while let Some(node) = open.pop() {
                let (start, end) = (node.start_position(), node.end_position());
                let points = [(start.row, start.column), (end.row, end.column)];
                let errors = (node.is_error(), node.is_missing(), node.has_error());
                // Hidden tokens stay as nodes here, and Tree-sitter leaves them out.
                if !node.kind().starts_with('_') {
                    found.push((node.kind().to_owned(), node.byte_range(), points, errors));
                }
                open.extend((0..node.child_count()).filter_map(|index| node.child(index)));
            }
            found
        }};
    }
    fn ids(tree: &Tree) -> std::collections::HashSet<usize> {
        let mut found = std::collections::HashSet::new();
        let mut open = vec![tree.root_node()];
        while let Some(node) = open.pop() {
            found.insert(node.id());
            open.extend((0..node.child_count()).filter_map(|index| node.child(index)));
        }
        found
    }
    fn point(text: &[u8], at: usize) -> (usize, usize) {
        let before = &text[..at];
        let line = before.iter().rposition(|byte| *byte == b'\n');
        let rows = before.iter().filter(|byte| **byte == b'\n').count();
        (rows, at - line.map_or(0, |line| line + 1))
    }
    let (mut compared, mut reused) = (0, 0);
    macro_rules! check {
        ($module:ident, $language:expr, $text:expr, $typed:expr) => {{
            let language = Language::from_generated(
                $module::GRAMMAR_NAME,
                &$module::LANGUAGE_DESCRIPTOR_V2,
                &$module::START_IDENTITY,
            );
            let mut ours = Parser::new();
            ours.set_language(&language.unwrap()).unwrap();
            let mut theirs = tree_sitter::Parser::new();
            theirs.set_language(&$language.into()).unwrap();
            let (text, all_typed): (&[u8], &[&[u8]]) = ($text, &$typed);
            let first = ours.parse(text, None).unwrap();
            let fresh = places!(first);
            for start in 0..=text.len() {
                let insert = all_typed.iter().map(|typed| (start, *typed));
                let next = (start + 1).min(text.len());
                let far = (start + 7).min(text.len());
                for (end, typed) in insert.chain([(next, &b""[..]), (far, b""), (far, b"\n ")]) {
                    let new = [&text[..start], typed, &text[end..]].concat();
                    let new_end = start + typed.len();
                    let [at, old_at, new_at] =
                        [point(text, start), point(text, end), point(&new, new_end)];
                    let mut old = if start % 2 == 0 {
                        first.clone()
                    } else {
                        ours.parse(text, None).unwrap()
                    };
                    old.edit(&InputEdit {
                        start_byte: start,
                        old_end_byte: end,
                        new_end_byte: new_end,
                        start_position: at.into(),
                        old_end_position: old_at.into(),
                        new_end_position: new_at.into(),
                    });
                    let mut expected = theirs.parse(text, None).unwrap();
                    let c_point = |(row, column)| tree_sitter::Point::new(row, column);
                    expected.edit(&tree_sitter::InputEdit {
                        start_byte: start,
                        old_end_byte: end,
                        new_end_byte: new_end,
                        start_position: c_point(at),
                        old_end_position: c_point(old_at),
                        new_end_position: c_point(new_at),
                    });
                    let about = || {
                        let [old, new] = [text, &new].map(String::from_utf8_lossy);
                        format!("{old:?} -> {new:?}")
                    };
                    assert_eq!(places!(old), places!(expected), "{}", about());
                    // The edit is for one of the copies only.
                    assert_eq!(places!(first), fresh, "{}", about());

                    let next = ours.parse(&new, Some(&old)).unwrap();
                    let alone = ours.parse(&new, None).unwrap();
                    assert_eq!(places!(next), places!(alone), "{}", about());
                    reused += usize::from(!ids(&old).is_disjoint(&ids(&next)));
                    // Without the edit, the old tree is of no use.
                    let wrong = ours.parse(&new, Some(&first)).unwrap();
                    assert_eq!(places!(wrong), places!(alone), "{}", about());

                    let expected_next = theirs.parse(&new, None).unwrap();
                    if places!(expected_next) == places!(next) {
                        let ranges: Vec<_> = old.changed_ranges(&next).collect();
                        assert!(ranges.is_sorted_by(|a, b| a.end_byte < b.start_byte));
                        for change in expected.changed_ranges(&expected_next) {
                            let has = |range: &&adze::ts_compat::Range| {
                                range.start_byte <= change.start_byte
                                    && change.end_byte <= range.end_byte
                            };
                            let found = ranges.iter().find(has);
                            assert!(found.is_some(), "{}: {change:?} {ranges:?}", about());
                        }
                        compared += 1;
                    }
                }
            }
        }};
    }
    let typed = [&b"]"[..], b"1", b"\"", b" ", b"\n\n", b","];
    let json = "{\"a\": [1, -2.5e10, \"x é\"],\n \"b\": {\"c\": true}} // end";
    check!(json, tree_sitter_json::LANGUAGE, json.as_bytes(), typed);
    // Bytes that are no text, and parts of a character that come together.
    let damaged = b"[1, \"\xc3\", 2] // \xff";
    let typed = [&b"\xa9"[..], b"\xc3", b"1"];
    check!(json, tree_sitter_json::LANGUAGE, damaged, typed);
    let calls = unsafe { LanguageFn::from_raw(tree_sitter_calls) };
    let source = b"def a: b(c) <<x #{f(a) do b end}\n y>> do d end; e";
    check!(calls, calls, source, [&b"("[..], b"x", b" ", b"<<", b"}"]);
    let lists = unsafe { LanguageFn::from_raw(tree_sitter_lists) };
    check!(lists, lists, b"a, b, c", [&b"a"[..], b",", b" ", b"\n"]);
    assert!(compared > 800, "compared only {compared}");
    assert!(reused > 800, "reused only {reused}");

    // Numbers that fit no text, and the tree of another language.
    let language = |name, descriptor, identity| {
        let mut parser = Parser::new();
        parser
            .set_language(&Language::from_generated(name, descriptor, identity).unwrap())
            .unwrap();
        parser
    };
    let mut ours = language(
        json::GRAMMAR_NAME,
        &json::LANGUAGE_DESCRIPTOR_V2,
        &json::START_IDENTITY,
    );
    let mut others = language(
        lists::GRAMMAR_NAME,
        &lists::LANGUAGE_DESCRIPTOR_V2,
        &lists::START_IDENTITY,
    );
    let other = others.parse("a, b", None).unwrap();
    let far = usize::MAX;
    for text in ["", "[1, 2]", "{\"a\" 1}", "\n\n[1]\n"] {
        let alone = ours.parse(text, None).unwrap();
        let next = ours.parse(text, Some(&other)).unwrap();
        assert_eq!(places!(next), places!(alone));
        for ranges in [other.changed_ranges(&next), next.changed_ranges(&other)] {
            assert!(
                ranges
                    .into_iter()
                    .all(|range| range.start_byte < range.end_byte)
            );
        }
        for (start_byte, old_end_byte, new_end_byte) in [
            (0, 0, 0),
            (1, 3, 2),
            (3, 1, 0),
            (0, far, 1),
            (1, 1, far),
            (far, far, far),
        ] {
            let mut old = ours.parse("[1, [2]]", None).unwrap();
            for _ in 0..3 {
                old.edit(&InputEdit {
                    start_byte,
                    old_end_byte,
                    new_end_byte,
                    start_position: Point::new(start_byte, far),
                    old_end_position: Point::new(old_end_byte, 0),
                    new_end_position: Point::new(new_end_byte, 1),
                });
                let last = old.root_node().child(0).and_then(|list| list.child(3));
                let _ = last.and_then(|node| node.parent()).as_ref().map(Node::id);
                places!(old);
                old.walk().goto_descendant(3);
                let next = ours.parse(text, Some(&old)).unwrap();
                assert_eq!(places!(next), places!(alone));
                old.changed_ranges(&next).count();
            }
        }
    }
}

/// A child that a caller asks for by its number is the one that a cursor finds
/// there. Long lists and hidden tokens take other ways to it.
#[test]
fn children_by_number_are_those_of_a_cursor() {
    let mut looked = 0;
    macro_rules! check {
        ($module:ident, $text:expr) => {{
            let language = Language::from_generated(
                $module::GRAMMAR_NAME,
                &$module::LANGUAGE_DESCRIPTOR_V2,
                &$module::START_IDENTITY,
            );
            let mut parser = adze::ts_compat::Parser::new();
            parser.set_language(&language.unwrap()).unwrap();
            let text: &str = &$text;
            for cut in [0, 1, 2, 3, 5, 9] {
                let middle = text.len() / 2;
                let text = [&text[..middle], &text[(middle + cut).min(text.len())..]].concat();
                let tree = parser.parse(&text, None).unwrap();
                let mut open = vec![tree.root_node()];
                while let Some(node) = open.pop() {
                    let mut cursor = node.walk();
                    let mut more = cursor.goto_first_child();
                    let mut count = 0;
                    while more {
                        let (expected, child) = (cursor.node(), node.child(count));
                        assert_eq!(child, Some(expected), "{count} of {node:?}: {text:?}");
                        let child = child.unwrap();
                        assert_eq!(child.range(), expected.range(), "{text:?}");
                        assert_eq!(child.kind(), expected.kind(), "{text:?}");
                        assert_eq!(child.field_name(), cursor.field_name(), "{text:?}");
                        open.push(child);
                        count += 1;
                        more = cursor.goto_next_sibling();
                    }
                    assert_eq!(node.child_count(), count, "{node:?}: {text:?}");
                    assert_eq!(node.child(count), None, "{node:?}: {text:?}");
                    looked += count;
                }
            }
        }};
    }
    for count in [1, 2, 7, 15, 16, 17, 18, 33, 65, 130, 300] {
        check!(json, format!("[{}1]", "1, {\"a\": 2}, ".repeat(count)));
        check!(blocks, "a(b)\ndef f(a):\n  g(a)\n".repeat(count));
        check!(blocks, format!("def f(a):\n{}", "  g(a)\n".repeat(count)));
        check!(calls, format!("all {}d", "let a; ".repeat(count)));
        check!(
            calls,
            format!("<<{}>> def a: b;", "#{f(a) }x".repeat(count))
        );
        check!(lists, format!("{}a", "a, ".repeat(count)));
        check!(
            comments,
            "a: #!b c\nd/* e */: [=[ f ]=] g ( h ) # i\n".repeat(count)
        );
    }
    assert!(looked > 50_000, "looked at {looked} children only");
}
