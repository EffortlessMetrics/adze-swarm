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
fn assert_tied_alternatives(
    document: &AdzeDocument,
    projected: &Value,
    end: usize,
    root_symbol: u16,
    node_count: usize,
) {
    use adze::{
        adze_ir::SymbolId,
        glr_parser::{AlternativeSummary, AmbiguitySummary, SelectionReason},
    };

    // The two parses have distinct structures but identical summary metrics.
    // Streaming counts exclude the synthetic source_file. The GLR root symbol
    // lives in the parse table's domain, separate from document grammar IDs.
    let expected = AmbiguitySummary {
        span: 0..end,
        selected: Some(0),
        selection_reason: SelectionReason::StableStructuralTieBreak,
        alternatives: [0, 1]
            .map(|index| AlternativeSummary {
                index,
                root_symbol: SymbolId(root_symbol),
                span: 0..end,
                dynamic_precedence: 0,
                in_error: false,
                cost: 0,
                node_count,
            })
            .to_vec(),
    };
    let source = document.source_text();
    assert_eq!(
        document.ambiguities(),
        [expected],
        "native ambiguity for {source:?}"
    );

    let span = json!({"start_byte": 0, "end_byte": end});
    let alternatives = [0, 1].map(|index| {
        json!({
            "index": index, "root_symbol": root_symbol, "span": span,
            "dynamic_precedence": 0, "in_error": false, "cost": 0, "node_count": node_count,
        })
    });
    assert_eq!(
        projected["ambiguities"],
        json!([{
            "span": span, "selected": 0, "selection_reason": "StableStructuralTieBreak",
            "alternatives": alternatives
        }]),
        "JSON ambiguity for {source:?}"
    );
}

// Every row checks native, JSON and ts-compat. Only native and JSON
// expose the alternative list. Conflicts here have two tied alternatives.
enum ResultFacts {
    Clean,
    #[cfg(feature = "glr")]
    Tie {
        root_symbol: u16,
        node_count: usize,
    },
    Diagnostic(ParseOutcome, Range<usize>, &'static str),
}

pub(super) struct Fixture(ResultFacts, &'static [Fact]);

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
            } => {
                assert_tied_alternatives(document, projected, source.len(), root_symbol, node_count)
            }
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

pub(super) const FAILED_EOF: Fixture = Fixture(
    ResultFacts::Diagnostic(ParseOutcome::Failed, 3..3, "end of input"),
    &[
        ("source_file", 0..3, 1, RECOVERING, None),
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
    ResultFacts::Diagnostic(ParseOutcome::Failed, 4..5, "@"),
    &[
        ("source_file", 0..5, 1, RECOVERING, None),
        ("end", 4..5, 0, ERROR, None),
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
