//! Replay real conflicted input with external tokens and a generated lexer (#1071).
#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::{NodeId, ParseOutcome};
use adze::generated_schema::GeneratedLanguageDescriptorV2;
use adze::glr_streaming_runtime::{
    TrueGlrParseRoute, last_true_glr_parse_route, prepare_streaming_parse_table,
};
use adze::pure_parser::ParsedNode;
use adze_python_subset::grammar::{
    self as py, BinaryOperator, Expression, Literal, PrimaryExpression, SimpleStmt, Statement,
};

#[test]
fn streaming_preserves_generated_lexer_modes_and_scanner_masks() {
    let language = py::language();
    let mut table = adze::decoder::decode_parse_table(language);
    assert_eq!(
        engine_dispatch_for_language(language),
        EngineDispatch::StreamingGlr
    );
    assert!(table.external_token_count > 0);
    assert!(
        table
            .external_scanner_states
            .iter()
            .flatten()
            .any(|enabled| *enabled)
    );
    let modes = std::mem::take(&mut table.lex_modes);
    assert_eq!(modes.len(), table.state_count);
    assert!(modes.iter().any(|mode| mode.external_lex_state != 0));
    assert!(
        modes
            .iter()
            .any(|mode| mode.lex_state != modes[0].lex_state)
    );
    let prepared = prepare_streaming_parse_table(language, table);
    assert_eq!(prepared.lex_modes.len(), modes.len());
    for (state, expected) in modes.iter().enumerate() {
        assert_eq!(
            &prepared.lex_modes[state], expected,
            "lexer mode for parser state {state}"
        );
    }
}

#[test]
fn external_state_masks_are_still_reconstructed_without_an_abi_mode_table() {
    let language = Box::leak(Box::new(adze::pure_parser::TSLanguage {
        lex_modes: std::ptr::null(),
        ..*py::language()
    }));
    let table = adze::decoder::decode_parse_table(language);
    assert!(
        table
            .lex_modes
            .iter()
            .all(|mode| mode.external_lex_state == 0)
    );
    let prepared = prepare_streaming_parse_table(language, table);
    assert_eq!(prepared.lex_modes.len(), prepared.state_count);
    assert!(
        prepared
            .lex_modes
            .iter()
            .any(|mode| mode.external_lex_state != 0)
    );
    for (state, mask) in prepared.external_scanner_states.iter().enumerate() {
        let expected = mask
            .iter()
            .enumerate()
            .filter(|(_, enabled)| **enabled)
            .fold(0u16, |bits, (index, _)| bits | (1 << index));
        assert_eq!(
            prepared.lex_modes[state].external_lex_state, expected,
            "state {state}"
        );
    }
}

fn number(value: &Expression) -> &str {
    let Expression::Primary(PrimaryExpression::Literal(Literal::Number(number))) = value else {
        panic!("expected a numeric literal")
    };
    &number.value
}

fn assignment<'a>(statement: &'a Statement, expected: &str) -> &'a Expression {
    let Statement::Simple(simple) = statement else {
        panic!("expected a simple statement")
    };
    let SimpleStmt::Assignment(assignment) = &simple.statement else {
        panic!("expected assignment")
    };
    let Expression::Primary(PrimaryExpression::Identifier(name)) = &assignment.target else {
        panic!("expected an identifier")
    };
    assert_eq!(name.name, expected);
    &assignment.value
}

fn verify_module(module: py::Module) {
    let [first, second] = module.statements.as_slice() else {
        panic!("expected two statements")
    };
    let Expression::Binary(sum) = assignment(first, "x") else {
        panic!("expected a binary expression")
    };
    assert!(matches!(sum.operator, BinaryOperator::Add(_)));
    assert_eq!(number(&sum.left), "1");
    assert_eq!(number(&sum.right), "2");
    assert_eq!(number(assignment(second, "π")), "3.14");
}

#[test]
fn generated_streaming_keeps_operators_and_the_next_statement() {
    let source = "x = 1 + 2\nπ=3.14\n";
    assert_eq!(
        engine_dispatch_for_language(py::language()),
        EngineDispatch::StreamingGlr
    );
    verify_module(py::parse(source).expect("typed Python module"));
    assert_eq!(
        last_true_glr_parse_route(),
        Some(TrueGlrParseRoute::StreamingDriver)
    );
    let document = py::parse_document(source).expect("generated document");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    document.validate_children().unwrap();
    assert_eq!(document.tree().root().byte_range(), 0..source.len());
    verify_module(
        document
            .ast::<py::Module>()
            .expect("selected Python module"),
    );
    let mut leaves = (0..document.tree().node_count())
        .map(|index| document.tree().node(NodeId::new(index)).unwrap())
        .filter(|node| node.is_terminal() && !node.is_extra())
        .map(|node| (node.byte_range(), node.utf8_text().unwrap().to_owned()))
        .collect::<Vec<_>>();
    leaves.sort_by_key(|(range, _)| range.start);
    assert_eq!(
        leaves,
        [
            (0..1, "x"),
            (2..3, "="),
            (4..5, "1"),
            (6..7, "+"),
            (8..9, "2"),
            (9..10, "\n"),
            (10..12, "π"),
            (12..13, "="),
            (13..17, "3.14"),
            (17..18, "\n")
        ]
        .map(|(span, text)| (span, text.to_owned()))
    );
}

#[test]
fn generated_streaming_keeps_empty_parameters_and_inline_suite() {
    for (source, trailing) in [
        ("def hello(): pass\n", false),
        ("def hello(): pass;\n", true),
    ] {
        verify_inline_suite(source, trailing);
    }
}

fn verify_inline_suite(source: &str, trailing: bool) {
    let document = py::parse_document(source).unwrap();
    assert_eq!(
        document.outcome(),
        ParseOutcome::Complete,
        "{:?}",
        document.diagnostics()
    );
    for module in [
        py::parse(source).unwrap(),
        document.ast::<py::Module>().unwrap(),
    ] {
        let [Statement::Compound(py::CompoundStatement::Function(function))] =
            module.statements.as_slice()
        else {
            panic!("expected one function")
        };
        assert_eq!(function.name.name, "hello");
        assert!(function.parameters.params.is_empty());
        let py::Suite::Inline(suite) = &function.body else {
            panic!("expected an inline suite")
        };
        assert!(matches!(suite.statements.as_slice(), [SimpleStmt::Pass(_)]));
        assert_eq!(suite._trailing_semicolon.is_some(), trailing);
    }
}

#[test]
fn generated_streaming_reports_suffix_bytes_and_parses_clean_input_again() {
    for bad in ["\0", "😀"] {
        let source = format!("x = 1 + 2 {bad}");
        let Err(errors) = py::parse(&source) else {
            panic!("accepted an invalid suffix")
        };
        assert_eq!(errors[0].byte_span(), 10..source.len());
        let document = py::parse_document(&source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Recovered);
        assert_eq!(document.diagnostics()[0].byte_span(), 10..source.len());
        assert!(document.ast::<py::Module>().is_err());
        verify_module(py::parse("x = 1 + 2\nπ=3.14\n").unwrap());
    }
}

#[test]
fn retained_vector_carriers_preserve_parameters_and_base_classes() {
    use py::CompoundStatement;

    for (source, field, expected) in [
        ("def f(): pass\n", "params", vec![]),
        ("def f(x): pass;\n", "params", vec!["x"]),
        ("def f(x,y): pass;pass;\n", "params", vec!["x", "y"]),
        ("class C(): pass\n", "bases", vec![]),
        ("class C(A): pass\n", "bases", vec!["A"]),
        ("class C(A,B): pass\n", "bases", vec!["A", "B"]),
    ] {
        let document = py::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        let tree = document.tree();
        let owner = (0..tree.node_count())
            .map(NodeId::new)
            .find(|&id| {
                matches!(
                    tree.node(id).unwrap().kind_name(),
                    Some("Parameters" | "ClassBases")
                )
            })
            .unwrap();
        let projection = document.field_projection_view(owner, &[field]).unwrap();
        let labels = projection
            .nodes(field)
            .map(|item| tree.node(item.node_id()).unwrap().utf8_text().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(labels, expected);
        for module in [
            document.ast::<py::Module>().unwrap(),
            py::parse(source).unwrap(),
        ] {
            let [Statement::Compound(statement)] = module.statements.as_slice() else {
                panic!("expected one compound statement in {source:?}")
            };
            let values: Vec<_> = match statement {
                CompoundStatement::Function(function) if field == "params" => function
                    .parameters
                    .params
                    .iter()
                    .map(|p| p.name.name.as_str())
                    .collect(),
                CompoundStatement::Class(class) if field == "bases" => class
                    .bases
                    .as_ref()
                    .unwrap()
                    .bases
                    .iter()
                    .map(|base| {
                        let Expression::Primary(PrimaryExpression::Identifier(name)) = base else {
                            panic!("expected an identifier")
                        };
                        name.name.as_str()
                    })
                    .collect(),
                _ => panic!("wrong alternative in {source:?}"),
            };
            assert_eq!(values, expected, "{source:?}");
        }
    }
}

#[test]
fn decimal_field_labels_do_not_select_tuple_slots() {
    use adze::errors::ParseErrorReason;
    use adze_example::fielded_cardinality_contract::numeric_labels::{
        self as rows, Header, Record, Row,
    };
    assert_eq!(
        engine_dispatch_for_language(rows::language()),
        EngineDispatch::StreamingGlr
    );
    for (source, count, tag) in [
        ("[]", None, None),
        ("[abc]", None, Some("abc")),
        ("[17]", Some(17), None),
        ("[17abc]", Some(17), Some("abc")),
    ] {
        let document = rows::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        for row in [rows::parse(source).unwrap(), document.ast::<Row>().unwrap()] {
            let (Row::Header(Header(value)) | Row::Record(Record(value))) = row;
            let name = value.tag.as_ref().map(|tag| tag.name.as_str());
            assert_eq!((value.count, name), (count, tag), "{source:?}");
        }
    }
    let document = rows::parse_document("[256abc]").unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    for errors in [
        rows::parse("[256abc]").unwrap_err(),
        document.ast::<Row>().unwrap_err(),
    ] {
        assert_eq!(errors[0].byte_span(), 1..4);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
    }
}

#[test]
fn streaming_lists_convert_each_element_with_its_own_byte_span() {
    use adze::errors::ParseErrorReason;
    use adze_example::fielded_cardinality_contract::streaming_lists::{
        self as rows, Header, Record, Row,
    };
    assert_eq!(
        engine_dispatch_for_language(rows::language()),
        EngineDispatch::StreamingGlr
    );
    for (source, words, numbers) in [
        ("[:]", vec![], vec![]),
        ("[a,b:]", vec![("a", (1, 2)), ("b", (3, 4))], vec![]),
        ("[:1,2]", vec![], vec![(1, (2, 3)), (2, (4, 5))]),
        (
            "[ab,cd:1,22]",
            vec![("ab", (1, 3)), ("cd", (4, 6))],
            vec![(1, (7, 8)), (22, (9, 11))],
        ),
    ] {
        let document = rows::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        for row in [rows::parse(source).unwrap(), document.ast::<Row>().unwrap()] {
            let (Row::Header(Header(value)) | Row::Record(Record(value))) = row;
            let names: Vec<_> = value
                .words
                .value
                .iter()
                .map(|w| (w.value.as_str(), w.span))
                .collect();
            let values: Vec<_> = value
                .numbers
                .value
                .iter()
                .map(|n| (n.value, n.span))
                .collect();
            assert_eq!(names, words, "{source:?}");
            assert_eq!(values, numbers, "{source:?}");
        }
    }
    let document = rows::parse_document("[:1,256]").unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    for errors in [
        rows::parse("[:1,256]").unwrap_err(),
        document.ast::<Row>().unwrap_err(),
    ] {
        assert_eq!(errors[0].byte_span(), 4..7);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
    }
}

#[test]
fn incomplete_parameters_report_physical_eof_without_an_ast() {
    use adze::document::DocumentPoint;
    use adze::errors::ParseErrorReason;

    // Closing the parameters, adding a colon, a statement and a newline
    // requires four terminals. An earlier decoder lost the entire input and presented a single
    // invented identifier at 9..9 as a "recovered" module. Check content.
    let name = r"/[\p{XID_Start}_][\p{XID_Continue}_]*/";
    let inline_statement = vec![
        "(",
        "-",
        r"/(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?/",
        name,
        "False",
        "None",
        "True",
        "[",
        "break",
        "continue",
        "import",
        "newline",
        "not",
        "pass",
        "return",
        "string",
        "{",
    ];
    let after_name = vec![
        "!=", "%", "(", "*", "**", "+", "-", ".", "/", ";", "<", "=", "==", ">", "[", "and",
        "newline", "or",
    ];
    for (source, at, outcome, expected, missing) in [
        // Grammar extras cannot satisfy a missing parameter or close token.
        ("def foo(\n", 9, ParseOutcome::Recovered, vec![")", name], 4),
        ("def foo(\n)", 10, ParseOutcome::Recovered, vec![":"], 3),
        (
            "def foo(\n):",
            11,
            ParseOutcome::Recovered,
            inline_statement.clone(),
            2,
        ),
        ("def foo(\n):x", 12, ParseOutcome::Recovered, after_name, 1),
    ] {
        assert_eq!(source.len(), at);
        let Err(errors) = py::parse(source) else {
            panic!("accepted {source:?}")
        };
        let [direct] = errors.as_slice() else {
            panic!("one frontier required for {source:?}")
        };
        assert!(matches!(direct.reason, ParseErrorReason::UnexpectedEof));
        assert_eq!(direct.byte_span(), at..at);
        assert_eq!(direct.expected, expected);

        let document = py::parse_document(source).unwrap();
        assert_eq!(document.outcome(), outcome, "{source:?}");
        let tree = document.tree();
        let root = tree.root();
        assert_eq!(root.kind_name(), Some("source_file"));
        assert_eq!(root.byte_range(), 0..at);
        assert!(root.flags().has_error());
        let [diagnostic] = document.diagnostics() else {
            panic!("one diagnostic required")
        };
        assert_eq!(diagnostic.byte_span(), at..at);
        assert_eq!(diagnostic.found.as_deref(), Some("end of input"));
        assert_eq!(diagnostic.expected, expected);
        let point = DocumentPoint {
            row: 1,
            column: u32::try_from(at - 9).unwrap(),
        };
        assert_eq!(diagnostic.point_range.start, point);
        assert_eq!(diagnostic.point_range.end, point);

        let nodes = || (0..tree.node_count()).map(|i| tree.node(NodeId::new(i)).unwrap());
        let mut linked = Vec::new();
        for node in nodes().filter(|node| node.flags().is_error()) {
            assert!(node.flags().is_missing());
            assert_eq!(node.byte_range(), at..at);
            linked.push(node.node_id());
        }
        assert_eq!(linked.len(), missing, "{source:?}");
        assert_eq!(diagnostic.related_nodes, linked);
        let mut kept = vec![("def", 0..3), ("Identifier", 4..7)];
        if source.contains(')') {
            kept.push(("Parameters", 7..10));
        }
        for (kind, span) in kept {
            assert!(
                nodes().any(|n| n.kind_name() == Some(kind)
                    && n.byte_range() == span
                    && !n.flags().has_error()),
                "{source:?} lost {kind}"
            );
        }
        for errors in [
            document.ast::<py::Module>().map(|_| ()).unwrap_err(),
            document
                .ast_from_node::<py::Module>(tree.root_id())
                .map(|_| ())
                .unwrap_err(),
        ] {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), at..at);
            assert_eq!(errors[0].expected, expected);
        }
    }

    let complete = "def foo(\n):x\n";
    let document = py::parse_document(complete).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    for module in [
        py::parse(complete).unwrap(),
        document.ast::<py::Module>().unwrap(),
    ] {
        let [Statement::Compound(py::CompoundStatement::Function(function))] =
            module.statements.as_slice()
        else {
            panic!("expected the completed function")
        };
        assert_eq!(function.name.name, "foo");
        assert!(function.parameters.params.is_empty());
        let py::Suite::Inline(suite) = &function.body else {
            panic!("expected inline body")
        };
        assert_eq!(suite.statements.len(), 1);
    }
}

// Capture the exact native node passed to the public Extract trait.
struct Saved(ParsedNode);
impl adze::Extract<Saved> for Saved {
    type LeafFn = ();

    fn extract(node: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
        Self(node.unwrap().clone())
    }
}

#[test]
fn only_a_declared_vector_entry_can_replace_the_selected_carrier() {
    use adze_example::fielded_cardinality_contract::streaming_lists as rows;

    let source = "[ab,cd:1,2]";
    let Saved(root) = adze::__private::parse_with_identity::<Saved>(
        source,
        rows::language(),
        Some(&rows::START_IDENTITY),
    )
    .unwrap();
    let mut stack = vec![&root];
    let owner = loop {
        let node = stack.pop().expect("generated content node");
        if node.kind() == "Content" {
            break node;
        }
        stack.extend(&node.children);
    };
    let selected = |node: &ParsedNode, descriptor: &GeneratedLanguageDescriptorV2| {
        let (mut cursor, mut at) =
            adze::__private::extraction::fields_with_descriptor(node, descriptor);
        assert!(cursor.as_mut().unwrap().goto_next_sibling());
        adze::__private::extract_field_try::<Saved, Saved>(
            &mut cursor,
            source.as_bytes(),
            &mut at,
            "item",
            None,
        )
        .unwrap()
        .0
        .symbol
    };
    let descriptor = rows::LANGUAGE_DESCRIPTOR_V2;
    let wrapper = &owner.children[1];
    assert_eq!(wrapper.field_name(), Some("item"));
    let [entry] = wrapper.children.as_slice() else {
        panic!("expected one entry")
    };
    assert_ne!(wrapper.symbol, entry.symbol);
    assert_eq!(entry.field_id, None);
    assert_eq!(selected(owner, &descriptor), entry.symbol);
    let mut stale = descriptor;
    stale.field_projection.as_mut().unwrap().projection_revision = 4;
    assert_eq!(selected(owner, &stale), wrapper.symbol);
    let mut wrong = owner.clone();
    wrong.children[1].children[0].symbol = owner.children[3].children[0].symbol;
    assert_eq!(selected(&wrong, &descriptor), wrapper.symbol);
    let mut wrong = owner.clone();
    wrong.children[1].children[0].field_id = wrapper.field_id;
    assert_eq!(selected(&wrong, &descriptor), wrapper.symbol);
    let mut wrong = owner.clone();
    wrong.children[1].children.push(entry.clone());
    assert_eq!(selected(&wrong, &descriptor), wrapper.symbol);
    let mut wrong = owner.clone();
    wrong.children[1].children[0].is_missing = true;
    assert_eq!(selected(&wrong, &descriptor), wrapper.symbol);
}

#[test]
fn an_unrelated_wrapper_or_wrong_inner_edge_cannot_invent_an_optional_field() {
    let source = "def hello(): pass;\n";
    let document = py::parse_document(source).unwrap();
    let id = (0..document.tree().node_count())
        .map(NodeId::new)
        .find(|id| document.tree().node(*id).unwrap().kind_name() == Some("InlineSuite"))
        .unwrap();
    let Saved(owner) = document.ast_from_node::<Saved>(id).unwrap().into_value();
    let selected = |node: &ParsedNode, descriptor: &GeneratedLanguageDescriptorV2| {
        let (mut cursor, mut at) =
            adze::__private::extraction::fields_with_descriptor(node, descriptor);
        assert!(cursor.as_mut().unwrap().goto_next_sibling());
        adze::__private::extract_field_try::<Option<()>, Option<()>>(
            &mut cursor,
            source.as_bytes(),
            &mut at,
            "_trailing_semicolon",
            None,
        )
        .unwrap()
    };
    let descriptor = py::LANGUAGE_DESCRIPTOR_V2;
    assert_eq!(selected(&owner, &descriptor), Some(()));
    let mut stale = descriptor;
    stale.field_projection.as_mut().unwrap().projection_revision = u32::MAX;
    assert_eq!(selected(&owner, &stale), None);
    let mut foreign = descriptor;
    foreign.language = adze_example::arithmetic::grammar::language();
    assert_eq!(selected(&owner, &foreign), None);
    let mut wrong = owner.clone();
    wrong.children[1].symbol = owner.children[0].symbol;
    assert_eq!(selected(&wrong, &descriptor), None);
    let mut wrong = owner.clone();
    wrong.children[1].children[0].field_id = None;
    assert_eq!(selected(&wrong, &descriptor), None);
    let mut wrong = owner.clone();
    wrong.children[1].children[0].symbol = owner.children[2].symbol;
    assert_eq!(selected(&wrong, &descriptor), None);
    let mut wrong = owner.clone();
    wrong.children[1].children.push(owner.children[2].clone());
    assert_eq!(selected(&wrong, &descriptor), None);
}
