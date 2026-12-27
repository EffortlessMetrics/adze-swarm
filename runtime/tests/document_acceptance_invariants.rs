//! Exhaustive small-input acceptance invariants for generated documents.
//!
//! Every string over a small token alphabet, up to a fixed length, goes
//! through the real generated `parse` and `parse_document` entry points of
//! several example grammars. The expectations are stated from the source
//! text and from the public document contract, never from a second consumer
//! of the same implementation:
//!
//! - #898: `Complete`, empty diagnostics, a zero error count, an unflagged
//!   root and the absence of error/missing nodes are one fact; typed
//!   extraction is refused on every other outcome; JSON reports the same
//!   status and counts.
//! - #875: a diagnostic's related nodes exist and carry an error fact.
//! - #1068: byte and point ranges of every node and diagnostic match an
//!   independent scan of the source; children stay inside their parent, in
//!   source order.
//! - #1191: an extra is never attached below a lexical terminal, a lexical
//!   leaf never absorbs neighbouring whitespace, and the ts-compat view
//!   reports the same selected facts, including Tree-sitter's
//!   smallest-descendant lookup for every byte range.
//! - #1165: a `Complete` generated document conforms to the transported
//!   canonical field facts (grant, target kind, required and singular).
//!
//! Run with and without `glr` so that both generated engines are covered.

#![cfg(feature = "pure-rust")]

use adze::document::{AdzeDocument, AdzeNode, DocumentPoint, NodeId, ParseOutcome};
use std::collections::BTreeMap;

/// Independent byte-column point: rows break on LF only.
fn expected_point(source: &str, offset: usize) -> DocumentPoint {
    let prefix = &source.as_bytes()[..offset.min(source.len())];
    let row = prefix.iter().filter(|byte| **byte == b'\n').count();
    let line_start = prefix
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    DocumentPoint {
        row: row as u32,
        column: (prefix.len() - line_start) as u32,
    }
}

fn nodes(document: &AdzeDocument) -> Vec<AdzeNode<'_>> {
    (0..document.tree().node_count())
        .map(|index| {
            document
                .tree()
                .node(NodeId::new(index))
                .expect("every id below node_count resolves")
        })
        .collect()
}

#[cfg(feature = "ts-compat")]
#[path = "support/shown_children.rs"]
mod shown_children;
#[cfg(feature = "ts-compat")]
use shown_children::shown_children;

fn children<'doc>(node: &AdzeNode<'doc>) -> Vec<AdzeNode<'doc>> {
    node.child_edges().filter_map(|edge| edge.child()).collect()
}

/// #898 and #875.
fn check_outcome(
    document: &AdzeDocument,
    parse_ok: bool,
    ast_ok: bool,
    found: &mut Vec<&'static str>,
) {
    let complete = document.outcome() == ParseOutcome::Complete;
    let tree = document.tree();
    let all = nodes(document);
    let flagged = all.iter().any(|node| node.is_error() || node.is_missing());

    if complete != document.diagnostics().is_empty() {
        found.push("Complete must mean no diagnostics, and only that");
    }
    if complete != (document.metadata().error_count == 0) {
        found.push("Complete must mean a zero error count, and only that");
    }
    if complete == tree.root().has_error() {
        found.push("the root error flag must be set exactly when not Complete");
    }
    if complete == flagged {
        found.push("an error or missing node must exist exactly when not Complete");
    }
    if document.metadata().error_count != document.diagnostics().len() {
        found.push("error count must equal the number of diagnostics");
    }
    if parse_ok && !complete {
        found.push("parse() succeeded on a document that is not Complete");
    }
    if !complete && ast_ok {
        found.push("ast() succeeded on a document that is not Complete");
    }
    if complete && parse_ok != ast_ok {
        found.push("parse() and ast() disagree on a Complete document");
    }
    for node in &all {
        if (node.is_error() || node.is_missing()) && !node.has_error() {
            found.push("an error or missing node must report has_error");
        }
        if let Some(parent) = node.parent()
            && node.has_error()
            && !parent.has_error()
        {
            found.push("has_error must propagate to the parent");
        }
    }
    for diagnostic in document.diagnostics() {
        if diagnostic.related_nodes.is_empty() {
            found.push("a diagnostic must name a related node");
        }
        for id in &diagnostic.related_nodes {
            match tree.node(*id) {
                None => found.push("a related node id must resolve"),
                Some(node) => {
                    if !node.has_error() {
                        found.push("a related node must carry an error fact");
                    }
                }
            }
        }
    }
    #[cfg(feature = "serialization")]
    {
        let json = document.to_json_value();
        if json["metadata"]["outcome"].as_str() != Some(document.outcome().as_str()) {
            found.push("JSON outcome must match the native outcome");
        }
        if json["metadata"]["error_count"].as_u64() != Some(document.metadata().error_count as u64)
        {
            found.push("JSON error count must match the native count");
        }
        if json["diagnostics"].as_array().map(Vec::len) != Some(document.diagnostics().len()) {
            found.push("JSON diagnostics must match the native diagnostics");
        }
    }
}

/// #1068 and the structural half of #1191.
fn check_ranges(
    document: &AdzeDocument,
    source: &str,
    tokens_exclude_whitespace: bool,
    found: &mut Vec<&'static str>,
) {
    let root = document.tree().root();
    if root.byte_range() != (0..source.len()) {
        found.push("the root must span the whole source");
    }
    if root.kind_name() != Some("source_file") {
        found.push("the root must be the canonical source_file");
    }
    if document.tree().validate_structure().is_err() {
        found.push("flat records must validate structurally");
    }
    for node in nodes(document) {
        let range = node.byte_range();
        if range.start > range.end || range.end > source.len() {
            found.push("a node range must lie inside the source");
            continue;
        }
        let points = node.point_range();
        if points.start != expected_point(source, range.start)
            || points.end != expected_point(source, range.end)
        {
            found.push("a node point range must match its byte range");
        }
        let mut previous_end = range.start;
        for child in children(&node) {
            let child_range = child.byte_range();
            if child_range.start < previous_end || child_range.end > range.end {
                found.push("children must stay inside their parent, in source order");
            }
            previous_end = child_range.end.max(previous_end);
        }
        if node.is_extra() && node.parent().is_some_and(|parent| parent.is_terminal()) {
            found.push("an extra must not hang below a lexical terminal");
        }
        if tokens_exclude_whitespace
            && node.child_count() == 0
            && !node.is_extra()
            && !node.is_error()
            && source[range.clone()].trim() != &source[range]
        {
            found.push("a lexical leaf must not absorb neighbouring whitespace");
        }
    }
    for diagnostic in document.diagnostics() {
        if diagnostic.start_byte > diagnostic.end_byte || diagnostic.end_byte > source.len() {
            found.push("a diagnostic range must lie inside the source");
            continue;
        }
        if diagnostic.point_range.start != expected_point(source, diagnostic.start_byte)
            || diagnostic.point_range.end != expected_point(source, diagnostic.end_byte)
        {
            found.push("a diagnostic point range must match its byte range");
        }
    }
}

/// #1165: a tree the generated parser accepted conforms to the generated facts.
fn check_schema(document: &AdzeDocument, found: &mut Vec<&'static str>) {
    use adze::document::FieldProjectionError;

    if document.outcome() != ParseOutcome::Complete {
        return;
    }
    if document.validate_fields().is_err() {
        found.push("field grants must validate on a Complete document");
    }
    if document.validate_children().is_err() {
        found.push("child grants must validate on a Complete document");
    }
    let language = document.language();
    for node in nodes(document) {
        let owner = node.grammar_id();
        let mut occurrences: BTreeMap<&str, usize> = BTreeMap::new();
        for edge in node.child_edges() {
            let (Some(name), Some(child)) = (edge.field_name(), edge.child()) else {
                continue;
            };
            *occurrences.entry(name).or_default() += 1;
            let Some(facts) = language.field_semantics(owner, name) else {
                found.push("a selected field edge must have transported facts");
                continue;
            };
            // An absent optional element is selected as a zero-width hidden
            // carrier. It is the recorded "fielded zero-width None" form and
            // not a member of the field's target kinds.
            let absent_carrier = child.byte_range().is_empty() && !child.is_named();
            if !absent_carrier
                && !facts.target_kinds.contains(&child.grammar_id())
                && !facts.target_kinds.contains(&child.kind_id())
            {
                found.push("a selected field target must be one of the transported kinds");
            }
        }
        let mut has_facts = false;
        for name in language.fields() {
            let Some(facts) = language.field_semantics(owner, name) else {
                continue;
            };
            has_facts = true;
            let count = occurrences.get(name.as_str()).copied().unwrap_or(0);
            if facts.required && count == 0 {
                found.push("a required field must be selected");
            }
            if !facts.multiple && count > 1 {
                found.push("a singular field must be selected at most once");
            }
        }
        if has_facts {
            match document.validate_fields_strict_at(node.node_id()) {
                // Unsupported owners are refused explicitly, never guessed.
                Ok(())
                | Err(FieldProjectionError::Unavailable { .. })
                | Err(FieldProjectionError::Incomplete { .. }) => {}
                Err(_) => found.push("strict validation must not reject a Complete owner"),
            }
        }
    }
}

/// #1191: the ts-compat view reports the same selected facts.
#[cfg(feature = "ts-compat")]
fn check_ts_compat(
    document: &AdzeDocument,
    language: &std::sync::Arc<adze::ts_compat::Language>,
    source: &str,
    found: &mut Vec<&'static str>,
) {
    use adze::ts_compat::{Node, Tree};

    let tree = Tree::from_document(std::sync::Arc::clone(language), document);
    if tree.error_count() != document.metadata().error_count {
        found.push("ts-compat error count must match the document");
    }
    let mut pending: Vec<(AdzeNode<'_>, Node<'_>)> =
        vec![(document.tree().root(), tree.root_node())];
    while let Some((native, compat)) = pending.pop() {
        let points = native.point_range();
        let shown = shown_children(&native);
        let same = compat.kind() == native.kind_name().unwrap_or("")
            && compat.byte_range() == native.byte_range()
            && compat.start_position().row == points.start.row
            && compat.start_position().column == points.start.column
            && compat.end_position().row == points.end.row
            && compat.end_position().column == points.end.column
            && compat.is_named() == native.is_named()
            && compat.is_extra() == native.is_extra()
            && compat.is_error() == native.is_error()
            && compat.is_missing() == native.is_missing()
            && compat.has_error() == native.has_error()
            && compat.child_count() == shown.len();
        if !same {
            found.push("a ts-compat node must report the document node's facts");
            continue;
        }
        for (index, (native_child, edge)) in shown.into_iter().enumerate() {
            if compat.field_name_for_child(index) != edge.field_name() {
                found.push("a ts-compat child must keep its field name");
            }
            match compat.child(index) {
                Some(compat_child) => pending.push((native_child, compat_child)),
                None => found.push("a ts-compat child must resolve"),
            }
        }
    }

    // Tree-sitter's rule: descend while a child contains the range; at a
    // boundary a nonempty child ending at the range start does not contain it.
    let root = tree.root_node();
    for start in 0..=source.len() {
        for end in start..=source.len() {
            let Some(node) = root.descendant_for_byte_range(start, end) else {
                found.push("a range inside the root must have a descendant");
                continue;
            };
            let range = node.byte_range();
            if range.start > start || range.end < end {
                found.push("the descendant must contain the requested range");
            }
            let smaller = (0..node.child_count())
                .filter_map(|index| node.child(index))
                .map(|child| child.byte_range())
                .any(|child| {
                    child.start <= start
                        && end <= child.end
                        && (start < child.end || child.is_empty())
                });
            if smaller {
                found.push("the descendant must be the smallest containing node");
            }
        }
    }
}

/// Every string of at most `max` alphabet entries.
fn strings(alphabet: &[&str], max: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut frontier = vec![String::new()];
    for _ in 0..max {
        frontier = frontier
            .iter()
            .flat_map(|prefix| alphabet.iter().map(move |entry| format!("{prefix}{entry}")))
            .collect();
        all.extend(frontier.iter().cloned());
    }
    all
}

/// Valid cardinality documents plus every single deletion and insertion.
fn cardinality_inputs() -> Vec<String> {
    let mut valid = Vec::new();
    for pair in ["(1)", "(1a)", "( 12 ab )"] {
        for content in ["[1]", "[a]"] {
            for list in ["{}", "{1}", "{a}", "{1,a}", "{ a , 1 , b }"] {
                valid.push(format!("{pair}{content}{list}"));
            }
        }
    }
    let mut all = valid.clone();
    for source in &valid {
        for index in 0..source.len() {
            let mut deleted = source.clone();
            deleted.remove(index);
            all.push(deleted);
            for inserted in ["1", "a", ",", "(", "}"] {
                let mut edited = source.clone();
                edited.insert_str(index, inserted);
                all.push(edited);
            }
        }
    }
    all.sort();
    all.dedup();
    all
}

#[derive(Default)]
struct Report {
    documents: usize,
    complete: usize,
    findings: BTreeMap<(&'static str, &'static str), (usize, Vec<String>)>,
}

macro_rules! check_grammar {
    ($report:ident, $name:literal, $module:path, $root:ty, $inputs:expr, tokens_exclude_whitespace = $tokens:expr) => {{
        use $module as grammar;
        #[cfg(feature = "ts-compat")]
        let language = std::sync::Arc::new(adze::ts_compat::Language::from_ts_language(
            $name,
            grammar::language(),
        ));
        for source in $inputs {
            let parse_ok = grammar::parse(&source).is_ok();
            let document = grammar::parse_document(&source)
                .expect("parse_document retains failures inside the document");
            let ast_ok = document.ast::<$root>().is_ok();
            let mut found = Vec::new();
            check_outcome(&document, parse_ok, ast_ok, &mut found);
            check_ranges(&document, &source, $tokens, &mut found);
            check_schema(&document, &mut found);
            #[cfg(feature = "ts-compat")]
            check_ts_compat(&document, &language, &source, &mut found);
            $report.documents += 1;
            $report.complete += usize::from(document.outcome() == ParseOutcome::Complete);
            found.sort_unstable();
            found.dedup();
            for finding in found {
                let entry = $report.findings.entry(($name, finding)).or_default();
                entry.0 += 1;
                if entry.1.len() < 4 {
                    entry.1.push(source.clone());
                }
            }
        }
    }};
}

#[test]
fn test_generated_documents_small_inputs_hold_acceptance_invariants() {
    use adze_example as example;

    let mut report = Report::default();
    check_grammar!(
        report,
        "arithmetic",
        example::arithmetic::grammar,
        example::arithmetic::grammar::Expression,
        strings(&["1", "-", "*", " ", "@", "\n", "é"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "typed_ast_contract",
        example::typed_ast_contract::grammar,
        example::typed_ast_contract::grammar::Expr,
        strings(&["7", "+", " ", "x", "\n"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "optionals",
        example::optionals::grammar,
        example::optionals::grammar::Language,
        strings(&["1", "_", ".", "x"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "repetitions",
        example::repetitions::grammar,
        example::repetitions::grammar::NumberList,
        strings(&["1", ",", " ", "x"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "repetitions_optional_elem",
        example::repetitions::grammar3,
        example::repetitions::grammar3::NumberList,
        strings(&["1", ",", " ", "x"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "fielded_typed_cst_contract",
        example::fielded_typed_cst_contract::grammar,
        example::fielded_typed_cst_contract::grammar::Pair,
        strings(&["1", "+", " ", "x"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "fielded_precedence_typed_cst_contract",
        example::fielded_precedence_typed_cst_contract::grammar,
        example::fielded_precedence_typed_cst_contract::grammar::Expr,
        strings(&["1", "+", "*", " "], 5),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "fielded_cardinality_contract",
        example::fielded_cardinality_contract::grammar,
        example::fielded_cardinality_contract::grammar::Document,
        cardinality_inputs(),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "ambiguous_csv_row",
        example::csv_list::streaming,
        example::csv_list::streaming::Row,
        strings(&["a", ",", " ", "1"], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "native_extra_provenance_1191",
        example::native_extra_provenance_1191::grammar,
        example::native_extra_provenance_1191::grammar::Number,
        strings(&["1", " ", "#", "\n", "é"], 4),
        tokens_exclude_whitespace = false
    );
    check_grammar!(
        report,
        "ini_file",
        example::ini_file::grammar,
        example::ini_file::grammar::IniFile,
        strings(&["[", "]", "a", "=", "\n", "#", " "], 4),
        tokens_exclude_whitespace = false
    );
    check_grammar!(
        report,
        "ambiguous_expr",
        example::ambiguous_expr::grammar,
        example::ambiguous_expr::grammar::Expr,
        strings(&["1", "+", "*", " "], 4),
        tokens_exclude_whitespace = true
    );
    check_grammar!(
        report,
        "dangling_else",
        example::dangling_else::grammar,
        example::dangling_else::grammar::Statement,
        strings(&["if ", "then ", "else ", "other ", "a "], 4),
        tokens_exclude_whitespace = true
    );

    // The corpus must exercise both sides of every "exactly when" above.
    assert!(report.complete > 500, "complete: {}", report.complete);
    assert!(
        report.documents - report.complete > 5_000,
        "not complete: {}",
        report.documents - report.complete
    );
    let listing: Vec<String> = report
        .findings
        .iter()
        .map(|((grammar, finding), (count, examples))| {
            format!("{grammar}: {finding} ({count} inputs, e.g. {examples:?})")
        })
        .collect();
    assert!(
        listing.is_empty(),
        "{} of {} documents broke an invariant:\n{}",
        report.findings.values().map(|entry| entry.0).sum::<usize>(),
        report.documents,
        listing.join("\n")
    );
}
