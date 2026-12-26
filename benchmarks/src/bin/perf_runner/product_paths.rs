//! Additional product-path measurements. Run every semantic check before starting a timer.
use super::{product_cases::*, time_iters};
use adze::{
    __private::{EngineDispatch, engine_dispatch_for_language},
    document::{AdzeDocument, ParseOutcome, SyntaxNode},
    glr_parser::SelectionReason,
    query::compile_query_for_document,
    ts_compat::{Language, Tree},
};
use adze_benchmarks::perf_timing::fixture_sha256;
use adze_example::{
    ambiguous_expr::grammar as expr, fielded_cardinality_contract::grammar as fields,
    native_failure_facts_1030::grammar as recovery, object_like_contract::grammar as object,
    reduce_reduce::grammar as choice, streaming_lex_modes::grammar as line, words::binding,
};
use adze_glr_core::{Action, FirstFollowSets, ParseTable, build_lr1_automaton};
use adze_ir::{Grammar, SymbolId, builder::GrammarBuilder};
use adze_tablegen::{abi_builder::AbiLanguageBuilder, compress::TableCompressor, helpers};
use serde_json::{Value, json};
use std::{hint::black_box, sync::Arc};

fn grammar() -> Grammar {
    GrammarBuilder::new("perf_pair")
        .token("a", "a")
        .token("plus", "+")
        .token("b", "b")
        .rule("pair", TABLE.source.split_ascii_whitespace().collect())
        .start("pair")
        .try_build()
        .unwrap()
}

fn build(grammar: &Grammar) -> ParseTable {
    let sets = FirstFollowSets::compute(grammar).unwrap();
    build_lr1_automaton(grammar, &sets).unwrap()
}

fn check_table(grammar: &Grammar, table: &ParseTable) {
    let mut state = table.initial_state;
    for name in ["a", "plus", "b"] {
        let (&id, _) = grammar.tokens.iter().find(|(_, t)| t.name == name).unwrap();
        let [Action::Shift(next)] = table.actions(state, id) else {
            panic!("missing shift of {name}")
        };
        state = *next;
    }
    let [Action::Reduce(id)] = table.actions(state, table.eof_symbol) else {
        panic!("missing pair reduction")
    };
    let rule = &table.rules[usize::from(id.0)];
    assert_eq!(rule.rhs_len, 3);
    assert_eq!(Some(rule.lhs), grammar.start_symbol());
    let end = table.goto(table.initial_state, rule.lhs).unwrap();
    assert_eq!(table.actions(end, table.eof_symbol), [Action::Accept]);
}

fn check_tie(doc: &AdzeDocument, symbol: u16, count: usize) {
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.diagnostics().is_empty());
    let [summary] = doc.ambiguities() else {
        panic!("expected one ambiguity")
    };
    assert_eq!(summary.span, 0..doc.source_text().len());
    assert_eq!(summary.selected, Some(0));
    assert_eq!(
        summary.selection_reason,
        SelectionReason::StableStructuralTieBreak
    );
    assert_eq!(summary.alternatives.len(), 2);
    for (index, alt) in summary.alternatives.iter().enumerate() {
        assert_eq!(alt.index, index);
        assert_eq!(alt.root_symbol, SymbolId(symbol));
        assert_eq!(alt.node_count, count);
        assert_eq!(alt.span, summary.span);
        assert!(!alt.in_error);
        assert_eq!((alt.dynamic_precedence, alt.cost), (0, 0));
    }
}

fn check_glr() {
    for language in [
        super::grammar::language(),
        fields::language(),
        binding::language(),
        object::language(),
    ] {
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::DeterministicLr
        );
    }
    for language in [
        expr::language(),
        choice::language(),
        recovery::language(),
        line::language(),
    ] {
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::StreamingGlr
        );
    }
    let left = expr::parse_document(SHIFT.source).unwrap();
    check_tie(&left, 6, 10);
    use expr::Expr::{Binary, Number};
    let add = |x, y| Binary(Box::new(x), "+".into(), Box::new(y));
    let expected = add(Number(1), add(Number(2), Number(3)));
    assert_eq!(expr::parse(SHIFT.source).unwrap(), expected);
    assert_eq!(left.ast::<expr::Expr>().unwrap(), expected);
    let rr = choice::parse_document(REDUCE.source).unwrap();
    check_tie(&rr, 5, 3);
    let selected = choice::parse(REDUCE.source).unwrap();
    assert!(matches!(selected, choice::Choice::FromA(_)));
    assert_eq!(rr.ast::<choice::Choice>().unwrap(), selected);

    let table = choice::START_IDENTITY
        .decode_for(choice::language())
        .unwrap();
    assert_eq!(
        table.start_symbol,
        SymbolId(choice::START_IDENTITY.analysis_start)
    );
    assert_eq!(
        table.grammar.document_start_symbol,
        Some(SymbolId(choice::START_IDENTITY.document_start))
    );
    assert!(table.action_table.iter().flatten().any(|cell| {
        cell.iter()
            .filter(|a| matches!(a, Action::Reduce(_)))
            .count()
            == 2
    }));
}

fn check_diagnostics() {
    let missing = recovery::parse_document(RECOVERY.source).unwrap();
    assert_eq!(missing.outcome(), ParseOutcome::Recovered);
    let [d] = missing.diagnostics() else {
        panic!("expected one EOF diagnostic")
    };
    assert_eq!(d.byte_span(), 7..7);
    assert_eq!(d.expected, ["number"]);
    assert_eq!(d.found.as_deref(), Some("end of input"));
    assert!(missing.ast::<recovery::Expr>().is_err());

    let invalid = recovery::parse_document(RENDER.source).unwrap();
    assert_eq!(invalid.outcome(), ParseOutcome::Failed);
    let [d] = invalid.diagnostics() else {
        panic!("expected one invalid token")
    };
    assert_eq!(d.byte_span(), 6..8);
    assert_eq!(d.expected, ["number"]);
    assert_eq!(d.found.as_deref(), Some("λ"));
    assert_eq!(
        (d.point_range.start.row, d.point_range.start.column),
        (1, 1)
    );
    let rendered = d.display_with_source(RENDER.source).to_string();
    assert!(
        rendered.contains("λ")
            && rendered.contains("number")
            && rendered.contains("6..8")
            && rendered.matches('^').count() == 1,
        "{rendered}"
    );
}

fn typed(doc: &AdzeDocument) -> (&str, &str, Vec<&str>) {
    let id = doc.tree().root().child(0).unwrap().node_id();
    let syntax = fields::syntax::Document::try_cast(doc, id)
        .unwrap()
        .unwrap();
    let pair = syntax.pair().unwrap();
    let items = syntax.list().unwrap().item();
    (
        pair.first().unwrap().text().unwrap(),
        pair.second().unwrap().text().unwrap(),
        items.iter().map(|n| n.text().unwrap()).collect(),
    )
}

fn language() -> Arc<Language> {
    Arc::new(
        Language::from_generated(
            fields::GRAMMAR_NAME,
            &fields::LANGUAGE_DESCRIPTOR_V2,
            &fields::START_IDENTITY,
        )
        .unwrap(),
    )
}

fn selected(lang: &Arc<Language>, doc: &AdzeDocument) -> [std::ops::Range<usize>; 2] {
    let tree = Tree::from_document(Arc::clone(lang), doc);
    let list = tree
        .root_node()
        .child(0)
        .unwrap()
        .child_by_field_name("list")
        .unwrap();
    let first = list.child_by_field_name("item").unwrap();
    [list.byte_range(), first.byte_range()]
}

fn check_object_and_line() {
    let doc = object::parse_document(OBJECT.source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.diagnostics().is_empty());
    let id = doc.tree().root().child(0).unwrap().node_id();
    let syntax = object::syntax::Object::try_cast(&doc, id).unwrap().unwrap();
    assert_eq!(syntax.key().unwrap().byte_range(), Some(1..2));
    assert_eq!(syntax.value().unwrap().byte_range(), Some(3..4));
    for ast in [
        object::parse(OBJECT.source).unwrap(),
        doc.ast::<object::Object>().unwrap(),
    ] {
        assert_eq!((ast.key.as_str(), ast.value), ("k", 4));
    }
    let overflow = "{k:2147483648}";
    let syntax_only = object::parse_document(overflow).unwrap();
    assert_eq!(syntax_only.outcome(), ParseOutcome::Complete);
    assert!(syntax_only.ast::<object::Object>().is_err());
    assert!(object::parse(overflow).is_err());

    let doc = line::parse_document(NEWLINE.source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.diagnostics().is_empty());
    let root = doc.tree().root().child(0).unwrap();
    assert_eq!(root.child(0).unwrap().byte_range(), 0..3);
    assert_eq!(root.child(1).unwrap().byte_range(), 3..4);
    let number = |n| Box::new(line::Expr::Number(n));
    let sum = line::Expr::Binary(number(1), "+".into(), number(2));
    let expected = line::Document::Line(Box::new(sum), ());
    assert_eq!(line::parse(NEWLINE.source).unwrap(), expected);
    assert_eq!(doc.ast::<line::Document>().unwrap(), expected);
    assert!(line::parse("1+2").is_err());
}

fn check_fields() {
    let doc = fields::parse_document(CST.source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    doc.validate_fields().unwrap();
    assert_eq!(typed(&doc), ("17", "id", vec!["cat", "12", "cat"]));
    let lang = language();
    let tree = Tree::from_document(Arc::clone(&lang), &doc);
    let list = tree
        .root_node()
        .child(0)
        .unwrap()
        .child_by_field_name("list")
        .unwrap();
    assert_eq!(list.kind(), "List");
    assert_eq!(list.child_by_field_name("item").unwrap().kind(), "Payload");
    assert_eq!(selected(&lang, &doc), [9..21, 10..13]);
    assert!(compile_query_for_document("(List item: (Pair))", &doc).is_err());
    let query = compile_query_for_document(PATTERN, &doc).unwrap();
    let matches = query.matches_document(&doc).unwrap();
    let [m] = matches.as_slice() else {
        panic!("expected a single list")
    };
    let spans = m
        .captures
        .iter()
        .map(|c| doc.tree().node(c.node_id).unwrap().byte_range())
        .collect::<Vec<_>>();
    assert_eq!(spans, [10..13, 14..16, 17..20]);
    let word = binding::parse(WORD.source).unwrap();
    assert_eq!(word.name.value, "_key");
    assert_eq!(word.name.span, (13, 17));
    assert_eq!(word.value, 42);
    assert!(binding::parse("letx=0").is_err());
}

pub(super) fn check_json(doc: &AdzeDocument, value: &Value) {
    use adze::document::ADZE_DOCUMENT_JSON_SCHEMA;
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(value["schema"], ADZE_DOCUMENT_JSON_SCHEMA);
    assert_eq!(value["source"]["byte_len"], doc.source_text().len());
    assert_eq!(value["metadata"]["error_count"], 0);
    assert_eq!(value["diagnostics"], json!([]));
    let mut stack = vec![(doc.tree().root(), &value["tree"]["root"])];
    while let Some((node, row)) = stack.pop() {
        assert_eq!(row["kind"], json!(node.identity().visible_name()));
        assert_eq!(row["id"], node.node_id().as_usize());
        assert_eq!(row["range"]["start_byte"], node.start_byte());
        assert_eq!(
            row["range"]["end_byte"],
            node.end_byte(),
            "incorrect projected byte range"
        );
        let children = row["children"].as_array().unwrap();
        assert_eq!(children.len(), node.child_count());
        if children.is_empty() {
            assert_eq!(row["text"], node.utf8_text().unwrap());
        }
        for (edge, projection) in node.child_edges().zip(children) {
            assert_eq!(projection["field_name"], json!(edge.field_name()));
            assert_eq!(projection["child_index"], edge.child_index());
            stack.push((edge.child().unwrap(), &projection["node"]));
        }
    }
}

pub(super) fn check() {
    check_fields();
    check_object_and_line();
    check_glr();
    check_diagnostics();
    let g = grammar();
    let table = build(&g);
    check_table(&g, &table);
    let packed = TableCompressor::new()
        .compress(
            &table,
            &helpers::collect_token_indices(&g, &table),
            helpers::eof_accepts_or_reduces(&table),
        )
        .unwrap();
    packed.validate(&table).unwrap();
    let abi = AbiLanguageBuilder::new(&g, &table)
        .with_compressed_tables(&packed)
        .try_generate()
        .unwrap()
        .to_string();
    for item in [
        "static LANGUAGE",
        "static SMALL_PARSE_TABLE",
        "tree_sitter_perf_pair",
    ] {
        assert!(abi.contains(item), "missing {item}");
    }
}

pub(super) fn measure(warmup: usize, iterations: usize, cases: &mut Vec<Value>) {
    let start = cases.len();
    let mut time = |case: Case, f: &mut dyn FnMut()| {
        let timing = time_iters(warmup, iterations, f);
        cases.push(json!({
            "surface":case.surface, "fixture":case.fixture,"origin":case.origin,
            "query":case.query(),
            "fixture_bytes":case.source.len(), "fixture_sha256":fixture_sha256(case.source.as_bytes()),
            "oracle":case.oracle, "claim_boundary":case.boundary,"timing":timing,
        }));
    };
    let doc = fields::parse_document(CST.source).unwrap();
    let lang = language();
    let query = compile_query_for_document(PATTERN, &doc).unwrap();
    time(CST, &mut || {
        black_box(typed(black_box(&doc)));
    });
    time(TREE, &mut || {
        black_box(selected(&lang, black_box(&doc)));
    });
    time(QUERY, &mut || {
        black_box(compile_query_for_document(black_box(PATTERN), &doc).unwrap());
    });
    time(MATCH, &mut || {
        black_box(query.matches_document(black_box(&doc)).unwrap());
    });
    time(WORD, &mut || {
        black_box(binding::parse(black_box(WORD.source)).unwrap());
    });
    let object_doc = object::parse_document(OBJECT.source).unwrap();
    time(OBJECT, &mut || {
        black_box(black_box(&object_doc).ast::<object::Object>().unwrap());
    });
    time(NEWLINE, &mut || {
        black_box(line::parse_document(black_box(NEWLINE.source)).unwrap());
    });
    time(RECOVERY, &mut || {
        black_box(recovery::parse_document(black_box(RECOVERY.source)).unwrap());
    });
    let failed = recovery::parse_document(RENDER.source).unwrap();
    time(RENDER, &mut || {
        black_box(
            failed.diagnostics()[0]
                .display_with_source(black_box(RENDER.source))
                .to_string(),
        );
    });
    time(SHIFT, &mut || {
        black_box(expr::parse_document(black_box(SHIFT.source)).unwrap());
    });
    time(REDUCE, &mut || {
        black_box(choice::parse_document(black_box(REDUCE.source)).unwrap());
    });
    let g = grammar();
    let table = build(&g);
    let indices = helpers::collect_token_indices(&g, &table);
    let empty = helpers::eof_accepts_or_reduces(&table);
    let compressor = TableCompressor::new();
    let compress = || {
        compressor
            .compress(black_box(&table), &indices, empty)
            .unwrap()
    };
    let packed = compress();
    time(TABLE, &mut || {
        black_box(build(black_box(&g)));
    });
    time(COMPRESS, &mut || {
        black_box(compress());
    });
    time(ENCODE, &mut || {
        black_box(
            AbiLanguageBuilder::new(&g, black_box(&table))
                .with_compressed_tables(&packed)
                .try_generate()
                .unwrap(),
        );
    });
    time(DECODE, &mut || {
        black_box(
            choice::START_IDENTITY
                .decode_for(black_box(choice::language()))
                .unwrap(),
        );
    });
    assert_eq!(cases.len() - start, CASES.len());
}

#[test]
fn product_path_oracles_cover_real_consumers() {
    check();
    let doc = super::grammar::parse_document(super::SMALL).unwrap();
    check_json(&doc, &doc.to_json_value());
}

#[test]
#[should_panic(expected = "incorrect projected byte range")]
fn projected_range_drift_prevents_measurement() {
    let doc = super::grammar::parse_document(super::SMALL).unwrap();
    let mut json = doc.to_json_value();
    json["tree"]["root"]["children"][0]["node"]["range"]["end_byte"] = json!(0);
    check_json(&doc, &json);
}
