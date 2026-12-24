//! Replay real conflicted input with external tokens and a generated lexer (#1071).
#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::{NodeId, ParseOutcome};
use adze::glr_streaming_runtime::{
    TrueGlrParseRoute, last_true_glr_parse_route, prepare_streaming_parse_table,
};
use adze_python::grammar::{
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
        assert_eq!(document.outcome(), ParseOutcome::Failed);
        assert_eq!(document.diagnostics()[0].byte_span(), 10..source.len());
        assert!(document.ast::<py::Module>().is_err());
        verify_module(py::parse("x = 1 + 2\nπ=3.14\n").unwrap());
    }
}

#[test]
fn incomplete_parameters_report_physical_eof_without_an_ast() {
    let source = "def foo(\n";
    let Err(errors) = py::parse(source) else {
        panic!("accepted incomplete parameters")
    };
    assert_eq!(errors[0].byte_span(), 9..9);
    let document = py::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    assert_eq!(document.diagnostics()[0].byte_span(), 9..9);
    assert!(document.ast::<py::Module>().is_err());
}

#[test]
fn an_unrelated_wrapper_or_wrong_inner_edge_cannot_invent_an_optional_field() {
    use adze::generated_schema::GeneratedLanguageDescriptorV2;
    use adze::pure_parser::ParsedNode;

    // Keep the exact native owner passed by the document to the public
    // Extract trait. Change one fact at a time on copies of that owner.
    struct Saved(ParsedNode);
    impl adze::Extract<Saved> for Saved {
        type LeafFn = ();

        fn extract(node: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
            Self(node.unwrap().clone())
        }
    }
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
