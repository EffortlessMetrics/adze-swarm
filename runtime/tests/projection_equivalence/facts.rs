//! Small, independently specified selected-tree examples for #870.
//! Preorder plus each node's arity fixes the ordered tree, including anonymous
//! and extra children. Node IDs are only compared within one document.

use adze::{
    document::{AdzeDocument, AdzeNode, ParseOutcome},
    pure_parser::TSLanguage,
    ts_compat::{Language, Tree},
};
use serde_json::{Value, json};
use std::ops::Range;

#[cfg(feature = "glr")]
fn assert_alternatives(
    document: &AdzeDocument,
    projected: &Value,
    reason: &str,
    root_symbol: u16,
    // Score and node count of each alternative. The first one is selected.
    expected: [(i32, usize); 2],
) {
    use adze::{
        adze_ir::SymbolId,
        glr_parser::{AlternativeSummary, AmbiguitySummary, SelectionReason},
    };

    // Tied parses have distinct structures but identical summary metrics.
    // Streaming counts exclude the synthetic source_file. The GLR root symbol
    // lives in the parse table's domain, separate from document grammar IDs.
    let source = document.source_text();
    let end = source.len();
    let rows = [0, 1].map(|index| (index, expected[index]));
    let native = AmbiguitySummary {
        span: 0..end,
        selected: Some(0),
        selection_reason: match reason {
            "StableStructuralTieBreak" => SelectionReason::StableStructuralTieBreak,
            "DynamicPrecedence" => SelectionReason::DynamicPrecedence,
            other => panic!("no fixture expects {other}"),
        },
        alternatives: rows
            .map(
                |(index, (dynamic_precedence, node_count))| AlternativeSummary {
                    index,
                    root_symbol: SymbolId(root_symbol),
                    span: 0..end,
                    dynamic_precedence,
                    in_error: false,
                    cost: 0,
                    node_count,
                },
            )
            .to_vec(),
    };
    assert_eq!(
        document.ambiguities(),
        [native],
        "native ambiguity for {source:?}"
    );

    let span = json!({"start_byte": 0, "end_byte": end});
    let alternatives = rows.map(|(index, (dynamic_precedence, node_count))| {
        json!({
            "index": index, "root_symbol": root_symbol, "span": span,
            "dynamic_precedence": dynamic_precedence, "in_error": false, "cost": 0, "node_count": node_count,
        })
    });
    assert_eq!(
        projected["ambiguities"],
        json!([{
            "span": span, "selected": 0, "selection_reason": reason,
            "alternatives": alternatives
        }]),
        "JSON ambiguity for {source:?}"
    );
}

// Every row checks native, JSON and ts-compat. Only native and JSON
// expose the alternative list. Conflicts here have two alternatives.
enum ResultFacts {
    Clean,
    #[cfg(feature = "glr")]
    Tie {
        root_symbol: u16,
        node_count: usize,
    },
    /// Score and node count of both alternatives, the selected one first.
    #[cfg(feature = "glr")]
    Scored {
        root_symbol: u16,
        alternatives: [(i32, usize); 2],
    },
    Diagnostic(ParseOutcome, Range<usize>, &'static str),
}

pub(super) struct Fixture(ResultFacts, pub(super) &'static [Fact]);

type Field = Option<(u16, &'static str)>;
// Kind, byte span, direct child count, all true flags, incoming field.
type Fact = (
    &'static str,
    Range<usize>,
    usize,
    &'static [&'static str],
    Field,
);
const RULE: &[&str] = &["named", "visible"];
const TOKEN: &[&str] = &["named", "visible", "terminal"];
const LITERAL: &[&str] = &["visible", "terminal"];

fn point(prefix: &str) -> (usize, usize) {
    // Byte columns, including multibyte scalars. Do not use the runtime's index.
    (
        prefix.matches('\n').count(),
        prefix.rsplit('\n').next().unwrap().len(),
    )
}

impl Fixture {
    pub(super) fn check(
        self,
        source: &str,
        document: &AdzeDocument,
        projected: &Value,
        language: &'static TSLanguage,
    ) {
        assert_eq!(document.source_text(), source);
        let ts = Tree::from_document(
            Language::from_ts_language(document.language().name(), language).into(),
            document,
        );
        assert_eq!(
            ts.error_count(),
            document.metadata().error_count,
            "ts-compat errors for {source:?}"
        );
        assert_eq!(projected["schema"], "adze.document.v1");
        assert_eq!(projected["source"]["byte_len"], source.len());
        assert_preorder(document, self.1);
        self.assert_result(document, projected);
        super::assert_json_node_matches_document(
            document.tree().root(),
            &projected["tree"]["root"],
        );
        super::assert_ts_node_matches_document(
            document.tree().root(),
            ts.root_node(),
            source.as_bytes(),
        );
        let rendered: Value = serde_json::from_str(&document.to_json_string()).unwrap();
        assert_eq!(&rendered, projected, "serialized JSON for {source:?}");
    }

    pub(super) fn assert_result(self, document: &AdzeDocument, projected: &Value) {
        let Fixture(result, _) = self;
        let source = document.source_text();
        let outcome = match result {
            ResultFacts::Diagnostic(outcome, ..) => outcome,
            _ => ParseOutcome::Complete,
        };
        let status = match outcome {
            ParseOutcome::Complete => "complete",
            ParseOutcome::Failed => "failed",
            ParseOutcome::Recovered => "recovered",
        };
        assert_eq!(document.outcome(), outcome, "native status for {source:?}");
        assert_eq!(
            projected["metadata"]["outcome"], status,
            "JSON status for {source:?}"
        );
        assert_eq!(
            projected["metadata"]["error_count"],
            document.metadata().error_count
        );
        if outcome == ParseOutcome::Complete {
            assert_eq!(document.metadata().error_count, 0);
            assert!(!document.tree().has_errors());
            assert!(document.diagnostics().is_empty());
            assert_eq!(projected["diagnostics"], json!([]));
        }
        match result {
            ResultFacts::Clean => {
                assert!(document.ambiguities().is_empty());
                assert_eq!(projected["ambiguities"], json!([]));
            }
            #[cfg(feature = "glr")]
            ResultFacts::Tie {
                root_symbol,
                node_count,
            } => assert_alternatives(
                document,
                projected,
                "StableStructuralTieBreak",
                root_symbol,
                [(0, node_count); 2],
            ),
            #[cfg(feature = "glr")]
            ResultFacts::Scored {
                root_symbol,
                alternatives,
            } => assert_alternatives(
                document,
                projected,
                "DynamicPrecedence",
                root_symbol,
                alternatives,
            ),
            ResultFacts::Diagnostic(_, span, found) => {
                assert_failure(document, projected, span, found)
            }
        }
    }
}

// All malformed fixtures in this matrix have exactly one diagnostic. The
// related id is document-local, so resolve it and check the actual flagged
// leaf rather than treating a particular allocation index as a contract.
fn assert_failure(document: &AdzeDocument, projected: &Value, span: Range<usize>, found: &str) {
    assert!(document.tree().has_errors());
    assert_eq!(document.metadata().error_count, 1);
    assert_eq!(document.diagnostics().len(), 1);
    assert!(document.ambiguities().is_empty());
    assert_eq!(projected["ambiguities"], json!([]));
    let diagnostic = &document.diagnostics()[0];
    assert_eq!(diagnostic.byte_span(), span);
    assert_eq!(diagnostic.found.as_deref(), Some(found));
    assert_eq!(diagnostic.expected, ["number"]);
    assert!(diagnostic.message.contains(found));
    // These four single-line inputs each mark one ASCII byte or an insertion.
    let source = document.source_text();
    let rendered = diagnostic.display_with_source(source).to_string();
    let marker = format!("\n{source}\n{}^", " ".repeat(span.start));
    assert!(rendered.ends_with(&marker), "source marker in {rendered:?}");
    assert_eq!(diagnostic.related_nodes.len(), 1);
    let id = diagnostic.related_nodes[0];
    let node = document.tree().node(id).expect("diagnostic target");
    assert!(node.is_error());
    assert_eq!(node.is_missing(), span.is_empty());
    assert_eq!(node.byte_range(), span);
    assert_eq!(diagnostic.point_range, node.point_range());
    assert_eq!(projected["diagnostics"].as_array().unwrap().len(), 1);
    let error = &projected["diagnostics"][0];
    assert_eq!(error["start_byte"], span.start);
    assert_eq!(error["end_byte"], span.end);
    assert_eq!(error["expected"], json!(["number"]));
    assert_eq!(error["found"], found);
    assert_eq!(error["related_nodes"], json!([id.as_usize()]));
    assert_eq!(error["message"], diagnostic.message);
    for (key, byte) in [("start", span.start), ("end", span.end)] {
        let (row, column) = point(&document.source_text()[..byte]);
        assert_eq!(
            error["point_range"][key],
            json!({"row":row,"column":column})
        );
    }
}

fn assert_preorder(document: &AdzeDocument, facts: &[Fact]) {
    let source = document.source_text();
    assert_eq!(
        document.tree().node_count(),
        facts.len(),
        "native size for {source:?}"
    );
    let mut pending = vec![document.tree().root()];
    for (index, (kind, span, children, expected_flags, field)) in facts.iter().enumerate() {
        let node = pending.pop().expect("earlier nodes must reach this child");
        let at = format!("native {source:?} node {index}, expected {kind} at {span:?}");
        assert_eq!(node.node_id().as_usize(), index, "preorder id for {at}");
        assert_eq!(node.kind_name(), Some(*kind), "{at}");
        assert_eq!(node.grammar_name(), Some(*kind), "{at}");
        assert!(!node.identity().has_alias(), "{at}");
        assert_eq!(
            node.identity().visible_is_named(),
            expected_flags.contains(&"named"),
            "{at}"
        );
        assert_eq!(node.byte_range(), *span, "{at}");
        assert_eq!(node.utf8_text().unwrap(), &source[span.clone()], "{at}");
        let range = node.point_range();
        for (actual, byte) in [(range.start, span.start), (range.end, span.end)] {
            assert_eq!(
                (actual.row as usize, actual.column as usize),
                point(&source[..byte]),
                "{at}"
            );
        }
        assert_eq!(node.child_count(), *children, "{at}");
        assert_eq!(&flags(node), expected_flags, "{at}");
        assert_eq!(
            node.field_id().map(|id| id.get()),
            field.map(|(id, _)| id),
            "{at}"
        );
        assert_eq!(node.field_name(), field.map(|(_, name)| name), "{at}");
        pending.extend((0..*children).rev().map(|i| node.child(i).unwrap()));
    }
    assert!(pending.is_empty());
}

fn flags(node: AdzeNode<'_>) -> Vec<&'static str> {
    let flags = node.flags();
    [
        ("named", flags.is_named()),
        ("visible", flags.is_visible()),
        ("extra", flags.is_extra()),
        ("terminal", flags.is_terminal()),
        ("supertype", flags.is_supertype()),
        ("error", flags.is_error()),
        ("missing", flags.is_missing()),
        ("has_error", flags.has_error()),
    ]
    .into_iter()
    .filter_map(|(name, set)| set.then_some(name))
    .collect()
}

#[cfg(feature = "glr")]
pub(super) const EXPRESSION: Fixture = Fixture(
    ResultFacts::Tie {
        root_symbol: 6,
        node_count: 10,
    },
    &[
        ("source_file", 0..9, 1, RULE, None),
        ("Expr", 0..9, 3, RULE, None),
        ("Expr", 0..1, 1, RULE, None),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        ("_/[-+*/]/", 2..3, 0, &["terminal"], None),
        ("Expr", 4..9, 3, RULE, None),
        ("Expr", 4..5, 1, RULE, None),
        (r"/\d+/", 4..5, 0, TOKEN, None),
        ("_/[-+*/]/", 6..7, 0, &["terminal"], None),
        ("Expr", 8..9, 1, RULE, None),
        (r"/\d+/", 8..9, 0, TOKEN, None),
    ],
);

// The generated field list starts with _whitespace. IDs are one-based.
pub(super) const PRECEDENCE: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..5, 1, RULE, None),
        ("Expr", 0..5, 1, RULE, None),
        ("Expr_Add", 0..5, 3, RULE, None),
        ("Expr", 0..1, 1, RULE, Some((2, "left"))),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        (r#""+""#, 1..2, 0, LITERAL, Some((3, "operator"))),
        ("Expr", 2..5, 1, RULE, Some((4, "right"))),
        ("Expr_Mul", 2..5, 3, RULE, None),
        ("Expr", 2..3, 1, RULE, Some((2, "left"))),
        (r"/\d+/", 2..3, 0, TOKEN, None),
        (r#""*""#, 3..4, 0, LITERAL, Some((3, "operator"))),
        ("Expr", 4..5, 1, RULE, Some((4, "right"))),
        (r"/\d+/", 4..5, 0, TOKEN, None),
    ],
);

const RECOVERING: &[&str] = &["named", "visible", "has_error"];
const ERROR: &[&str] = &["visible", "terminal", "error", "has_error"];
const MISSING: &[&str] = &["visible", "terminal", "error", "missing", "has_error"];
const EXTRA: &[&str] = &["extra", "terminal"];

pub(super) const UNFINISHED: Fixture = Fixture(
    ResultFacts::Diagnostic(ParseOutcome::Recovered, 3..3, "end of input"),
    &[
        ("source_file", 0..3, 1, RECOVERING, None),
        ("Expr", 0..3, 1, RECOVERING, None),
        ("Expr_Add", 0..3, 4, RECOVERING, None),
        ("Expr", 0..1, 1, RULE, None),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        (r"_/\s/", 1..2, 0, EXTRA, None),
        (r#""+""#, 2..3, 0, LITERAL, None),
        ("Expr", 3..3, 1, RECOVERING, None),
        ("end", 3..3, 0, MISSING, None),
    ],
);

pub(super) const RECOGNIZED: Fixture = Fixture(
    ResultFacts::Diagnostic(ParseOutcome::Recovered, 3..4, "+"),
    &[
        ("source_file", 0..5, 1, RECOVERING, None),
        ("Expr", 0..5, 1, RECOVERING, None),
        ("Expr_Add", 0..5, 5, RECOVERING, None),
        ("Expr", 0..1, 1, RULE, None),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        (r"_/\s/", 1..2, 0, EXTRA, None),
        (r#""+""#, 2..3, 0, LITERAL, None),
        ("end", 3..4, 0, ERROR, None),
        ("Expr", 4..5, 1, RULE, None),
        (r"/\d+/", 4..5, 0, TOKEN, None),
    ],
);

pub(super) const COMMENT: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..6, 1, RULE, None),
        ("Number", 0..6, 3, RULE, None),
        (r"_/#[^\r\n]*/", 0..3, 0, EXTRA, None),
        (r"_/\s/", 3..4, 0, EXTRA, None),
        (r"_/\d+/", 4..6, 0, &["terminal"], Some((3, "value"))),
    ],
);

#[cfg(feature = "glr")]
pub(super) const REDUCE_REDUCE: Fixture = Fixture(
    ResultFacts::Tie {
        root_symbol: 5,
        node_count: 3,
    },
    &[
        ("source_file", 0..1, 1, RULE, None),
        ("Choice", 0..1, 1, RULE, None),
        ("Choice_FromA", 0..1, 1, RULE, None),
        ("x", 0..1, 0, LITERAL, Some((1, "Choice_FromA_0"))),
    ],
);

// The declaration's own node carries the score. The product has two `Value`
// nodes instead, and no node of its own.
#[cfg(feature = "glr")]
pub(super) const SCORED: Fixture = Fixture(
    ResultFacts::Scored {
        root_symbol: 11,
        alternatives: [(1, 8), (0, 9)],
    },
    &[
        ("source_file", 0..4, 1, RULE, None),
        ("Statement", 0..4, 1, RULE, None),
        ("Statement_Declare", 0..4, 4, RULE, None),
        ("Name", 0..1, 1, RULE, None),
        ("_/[a-z]+/", 0..1, 0, &["terminal"], Some((11, "text"))),
        ("*", 1..2, 0, LITERAL, None),
        ("Name", 2..3, 1, RULE, None),
        ("_/[a-z]+/", 2..3, 0, &["terminal"], Some((11, "text"))),
        (";", 3..4, 0, LITERAL, None),
    ],
);

// The scanner reports `Indent` before the spaces and `Dedent` at the end,
// both without width.
pub(super) const SCANNED: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..7, 1, RULE, None),
        ("Section", 0..7, 8, RULE, None),
        ("_/[a-z]+/", 0..2, 0, &["terminal"], Some((7, "title"))),
        ("Newline", 2..3, 0, TOKEN, Some((5, "line"))),
        ("Indent", 3..3, 0, TOKEN, Some((6, "open"))),
        ("_/ /", 3..4, 0, EXTRA, None),
        ("_/ /", 4..5, 0, EXTRA, None),
        ("_/[a-z]+/", 5..6, 0, &["terminal"], Some((4, "item"))),
        ("Newline", 6..7, 0, TOKEN, Some((3, "end"))),
        ("Dedent", 7..7, 0, TOKEN, Some((2, "close"))),
    ],
);

#[cfg(feature = "glr")]
pub(super) const NEAREST_ELSE: Fixture = Fixture(
    ResultFacts::Tie {
        root_symbol: 13,
        node_count: 15,
    },
    &[
        ("source_file", 0..36, 1, RULE, None),
        ("Statement", 0..36, 4, RULE, None),
        ("if", 0..2, 0, LITERAL, None),
        ("Expr", 3..4, 1, RULE, None),
        ("/[a-z]+/", 3..4, 0, TOKEN, None),
        ("then", 5..9, 0, LITERAL, None),
        ("Statement", 10..36, 6, RULE, None),
        ("if", 10..12, 0, LITERAL, None),
        ("Expr", 13..14, 1, RULE, None),
        ("/[a-z]+/", 13..14, 0, TOKEN, None),
        ("then", 15..19, 0, LITERAL, None),
        ("Statement", 20..25, 1, RULE, None),
        (r#""other""#, 20..25, 0, LITERAL, None),
        ("else", 26..30, 0, LITERAL, None),
        ("Statement", 31..36, 1, RULE, None),
        (r#""other""#, 31..36, 0, LITERAL, None),
    ],
);

#[cfg(feature = "glr")]
pub(super) const STREAMING_NEWLINE: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..4, 1, RULE, None),
        ("Document", 0..4, 2, RULE, None),
        ("Expr", 0..3, 3, RULE, None),
        ("Expr", 0..1, 1, RULE, None),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        ("_/[-+*/]/", 1..2, 0, &["terminal"], None),
        ("Expr", 2..3, 1, RULE, None),
        (r"/\d+/", 2..3, 0, TOKEN, None),
        ("\n", 3..4, 0, LITERAL, None),
    ],
);

#[cfg(feature = "glr")]
pub(super) const STREAMING_EOF: Fixture = Fixture(
    ResultFacts::Diagnostic(ParseOutcome::Recovered, 3..3, "end of input"),
    &[
        ("source_file", 0..3, 1, RECOVERING, None),
        ("Expr", 0..3, 3, RECOVERING, None),
        ("Expr", 0..1, 1, RULE, None),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        ("_/[-+*/]/", 2..3, 0, &["terminal"], None),
        ("Expr", 3..3, 1, RECOVERING, None),
        ("end", 3..3, 0, MISSING, None),
    ],
);

#[cfg(feature = "glr")]
pub(super) const INVALID: Fixture = Fixture(
    ResultFacts::Diagnostic(ParseOutcome::Recovered, 4..5, "@"),
    &[
        ("source_file", 0..5, 1, RECOVERING, None),
        ("Expr", 0..5, 4, RECOVERING, None),
        ("Expr", 0..1, 1, RULE, None),
        (r"/\d+/", 0..1, 0, TOKEN, None),
        ("_/[-+*/]/", 2..3, 0, &["terminal"], None),
        ("end", 4..5, 0, ERROR, None),
        ("Expr", 5..5, 1, RECOVERING, None),
        ("end", 5..5, 0, MISSING, None),
    ],
);

#[cfg(feature = "glr")]
pub(super) const OVERFLOW: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..10, 1, RULE, None),
        ("Expr", 0..10, 1, RULE, None),
        (r"/\d+/", 0..10, 0, TOKEN, None),
    ],
);

// One field name on both list elements; the delimiter and the line break
// stay unfielded siblings, and the second element starts a new row.
pub(super) const DELIMITED: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..4, 1, RULE, None),
        ("CsvList", 0..4, 4, RULE, None),
        (
            "_/[a-zA-Z_][a-zA-Z0-9_]*/",
            0..1,
            0,
            &["terminal"],
            Some((3, "items")),
        ),
        (",", 1..2, 0, LITERAL, None),
        (r"_/\s/", 2..3, 0, EXTRA, None),
        (
            "_/[a-zA-Z_][a-zA-Z0-9_]*/",
            3..4,
            0,
            &["terminal"],
            Some((3, "items")),
        ),
    ],
);

pub(super) const OBJECT: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..5, 1, RULE, None),
        ("Object", 0..5, 5, RULE, None),
        ("{", 0..1, 0, LITERAL, Some((3, "_open"))),
        (
            "_/[a-zA-Z_][a-zA-Z0-9_]*/",
            1..2,
            0,
            &["terminal"],
            Some((5, "key")),
        ),
        (":", 2..3, 0, LITERAL, Some((2, "_colon"))),
        (r"_/\d+/", 3..4, 0, &["terminal"], Some((6, "value"))),
        ("}", 4..5, 0, LITERAL, Some((1, "_close"))),
    ],
);

pub(super) const OPTIONAL: Fixture = Fixture(
    ResultFacts::Clean,
    &[
        ("source_file", 0..4, 1, RULE, None),
        ("Language", 0..4, 4, RULE, None),
        (r"_/\d+/", 0..1, 0, &["terminal"], Some((4, "v"))),
        ("_", 1..2, 0, &["terminal"], Some((2, "_s"))),
        ("Number", 2..3, 1, RULE, Some((3, "t"))),
        (r"_/\d+/", 2..3, 0, &["terminal"], Some((4, "v"))),
        (".", 3..4, 0, LITERAL, Some((1, "_d"))),
    ],
);

/// What stands behind one fixture family of the matrix.
pub(super) enum Cell {
    /// A libtest name in the projection suite, including any module prefix.
    Test(&'static str),
    /// A projection proved by another integration test file, with what it adds.
    Elsewhere(&'static str, &'static str),
    /// A projection this matrix does not prove for the family, and why.
    Unsupported(&'static str, &'static str),
}

/// The #870 fixture families and the cells behind each one. A family may
/// list a test more than once across rows; every test in the suite appears
/// in at least one row, and the manifest test below keeps both in step.
pub(super) const MATRIX: &[(&str, &[Cell])] = &[
    (
        "deterministic arithmetic with precedence",
        &[
            Cell::Test("generated_document_ast_cst_and_json_projections_agree"),
            Cell::Test("tree_sitter_projection_matches_document_selected_tree"),
            Cell::Test("query_captures_name_the_same_document_nodes"),
            Cell::Test("glr_precedence_control_parse_document_ast_agree_without_ambiguity"),
        ],
    ),
    (
        "optional, repeated and delimited fields",
        &[
            Cell::Test("optional_fields_distinguish_outer_and_nested_numbers"),
            Cell::Test("trivia::ordered_fields_across_trivia_match_queries_typed_nodes_and_compat"),
            Cell::Test("delimited_field_repeats_across_a_line_break"),
            Cell::Elsewhere(
                "fielded_cardinality_generated.rs",
                "zero, one and several repeated children with transported cardinality",
            ),
        ],
    ),
    (
        "object-like named fields",
        &[Cell::Test("object_fields_share_the_declared_key_and_value")],
    ),
    (
        "visible aliases versus grammar identity",
        &[
            Cell::Test("alias_changes_operator_identity_without_moving_its_field"),
            Cell::Elsewhere(
                "../../tool/tests/native_start_identity.rs",
                "document, compatibility tree and queries of a generated alias, beside Tree-sitter",
            ),
            Cell::Unsupported(
                "typed AST and typed CST",
                "a Rust grammar has no attribute that declares an alias",
            ),
        ],
    ),
    (
        "extras, comments and whitespace",
        &[
            Cell::Test("trivia::ordered_fields_across_trivia_match_queries_typed_nodes_and_compat"),
            Cell::Test("multibyte_comment_and_line_break_are_separate_extras"),
            Cell::Test("delimited_field_repeats_across_a_line_break"),
        ],
    ),
    (
        "UTF-8 and multiline ranges",
        &[
            Cell::Test(
                "trivia::recovered_list_refuses_typed_fields_and_retains_the_multibyte_error",
            ),
            Cell::Test("multibyte_comment_and_line_break_are_separate_extras"),
            Cell::Test("delimited_field_repeats_across_a_line_break"),
            Cell::Test("glr_streaming_lex_modes_parse_document_ast_and_json_agree"),
        ],
    ),
    (
        "unexpected end of input and missing syntax",
        &[
            Cell::Test("diagnostic_document_and_json_projection_agree_for_recovered_input"),
            Cell::Test("glr_streaming_recovered_eof_projections_agree"),
        ],
    ),
    (
        "invalid and misplaced tokens",
        &[
            Cell::Test(
                "trivia::recovered_list_refuses_typed_fields_and_retains_the_multibyte_error",
            ),
            Cell::Test("recognized_token_error_is_on_the_second_plus"),
            Cell::Test("glr_ambiguous_expr_recovered_input_diagnostic_json_agrees"),
        ],
    ),
    (
        "shift/reduce and reduce/reduce ambiguity",
        &[
            Cell::Test("glr_ambiguous_expr_parse_document_ast_and_json_agree"),
            Cell::Test("glr_ambiguous_expr_tree_sitter_projection_matches_document"),
            Cell::Test("glr_ambiguous_expr_parser_parse_aligns_with_parse_document"),
            Cell::Test("glr_reduce_reduce_document_ambiguity_matches_json"),
            Cell::Test("glr_reduce_reduce_tree_sitter_projection_matches_document"),
            Cell::Test("glr_dangling_else_parse_document_ast_and_json_agree"),
            Cell::Test("glr_dangling_else_tree_sitter_projection_matches_document_recursively"),
            Cell::Test("glr_score_selects_the_declaration_in_every_projection"),
            Cell::Elsewhere(
                "../../tool/tests/ambiguous_equivalence.rs",
                "every derivation, listed from the rules, against Adze and Tree-sitter",
            ),
            Cell::Unsupported(
                "ts-compat and query alternatives",
                "both read the selected tree only; alternatives are native and JSON facts",
            ),
        ],
    ),
    (
        "repeated runs and reuse after a failure",
        &[
            Cell::Test("repeated_and_post_failure_parses_project_identically"),
            Cell::Test("glr_dangling_else_projection_digest_child"),
            Cell::Test("glr_dangling_else_separate_processes_agree_on_projection"),
        ],
    ),
    (
        "one conversion per typed projection",
        &[Cell::Test(
            "complete_streaming_syntax_converts_once_per_projection",
        )],
    ),
    (
        "query captures beyond named kinds and fields",
        &[
            Cell::Test("trivia::ordered_fields_across_trivia_match_queries_typed_nodes_and_compat"),
            Cell::Test(
                "trivia::recovered_list_refuses_typed_fields_and_retains_the_multibyte_error",
            ),
            Cell::Elsewhere(
                "upstream_query_independent_matrix.rs",
                "capture agreement against an independent upstream parser",
            ),
            Cell::Elsewhere(
                "query_document.rs",
                "a quoted literal in a named pattern, such as `(Expr_Add \"+\") @sum`, or as a pattern of its own",
            ),
            Cell::Unsupported("query", "`ERROR` and `MISSING` patterns do not compile"),
        ],
    ),
    (
        "external scanner",
        &[
            Cell::Test("scanner_tokens_keep_their_fields_and_empty_ranges"),
            Cell::Elsewhere(
                "../../tool/tests/external_scanners.rs",
                "C and Rust scanners, state for each GLR branch, and failed input",
            ),
        ],
    ),
];
