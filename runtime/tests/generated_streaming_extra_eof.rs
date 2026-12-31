//! Generated native streaming EOF after declared extras (#1030/#875).
#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::document::{AdzeDocument, NodeId, ParseOutcome};
use adze_example::csv_list::{grammar as ordinary, streaming as grammar};

#[test]
fn test_generated_lists_preserve_field_edges_in_both_engines() {
    let source = "  alpha , beta  ";
    let lr = ordinary::parse_document(source).unwrap();
    let glr = grammar::parse_document(source).unwrap();
    assert!(lr.ambiguities().is_empty());
    let [summary] = glr.ambiguities() else {
        panic!("a header and a data record share the same spelling");
    };
    assert_eq!(summary.span, 2..14);
    assert_eq!(summary.alternatives.len(), 2);
    for doc in [&lr, &glr] {
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert_eq!(doc.validate_fields(), Ok(()));
        assert_eq!(doc.validate_children(), Ok(()));
        let owner = list_owner(doc);
        let view = doc.field_projection_view(owner, &["items"]).unwrap();
        let items: Vec<_> = view
            .nodes("items")
            .map(|target| {
                let child = doc.tree().node(target.node_id()).unwrap();
                assert_eq!(child.parent_id(), Some(owner));
                assert_eq!(child.field_name(), Some("items"));
                (child.utf8_text().unwrap(), child.byte_range())
            })
            .collect();
        assert_eq!(items, [("alpha", 2..7), ("beta", 10..14)]);
    }
}

fn list_owner(doc: &AdzeDocument) -> NodeId {
    (0..doc.tree().node_count())
        .map(NodeId::new)
        .find(|&id| doc.tree().node(id).unwrap().kind_name() == Some("CsvList"))
        .expect("document retains the list owner")
}

fn clean(source: &str) {
    assert_eq!(
        adze::__private::engine_dispatch_for_language(grammar::language()),
        adze::__private::EngineDispatch::StreamingGlr
    );
    let parsed =
        grammar::parse(source).expect("declared trailing extras after valid CSV must accept");
    let items: Vec<_> = parsed
        .fields()
        .items
        .value
        .iter()
        .map(|i| (i.value.as_str(), i.span))
        .collect();
    assert_eq!(items, vec![("alpha", (0, 5))]);
    let document = grammar::parse_document(source).expect("document must be available");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    let extracted: grammar::Row = document.ast().expect("document AST must accept");
    assert_eq!(extracted.fields().items.value[0].value, "alpha");
    assert_eq!(extracted.fields().items.value[0].span, (0, 5));
}
#[test]
fn test_generated_csv_accepts_trailing_lf_extra() {
    clean("alpha\n");
}
#[test]
fn test_generated_csv_accepts_trailing_crlf_extras() {
    clean("alpha\r\n");
}

#[test]
fn test_generated_csv_accepts_long_runs_of_single_character_extras() {
    // Each space matches one declared extra. Exercise both sides of the
    // former 256-token boundary before a real token and before physical EOF.
    for count in [256, 257, 1024] {
        let spaces = " ".repeat(count);
        clean(&format!("alpha{spaces}"));
        let source = format!("{spaces}alpha,{spaces}beta");
        let expected = [
            ("alpha", (count, count + 5)),
            ("beta", (2 * count + 6, 2 * count + 10)),
        ];
        let doc = grammar::parse_document(&source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty());
        for list in [
            grammar::parse(&source).unwrap(),
            doc.ast::<grammar::Row>().unwrap(),
        ] {
            let items: Vec<_> = list
                .fields()
                .items
                .value
                .iter()
                .map(|item| (item.value.as_str(), item.span))
                .collect();
            assert_eq!(items, expected);
        }
    }
}

#[test]
fn test_generated_csv_reports_the_invalid_token_after_long_extras() {
    let source = format!("alpha{}λ", " ".repeat(257));
    let errors = grammar::parse(&source).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].byte_span(), 262..264);
    assert!(matches!(
        errors[0].reason,
        adze::errors::ParseErrorReason::UnexpectedToken(_)
    ));
    let doc = grammar::parse_document(&source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Recovered);
    assert_eq!(doc.diagnostics().len(), 1);
    assert_eq!(doc.diagnostics()[0].byte_span(), 262..264);
    assert_eq!(doc.diagnostics()[0].found.as_deref(), Some("λ"));
    assert!(doc.ast::<grammar::Row>().is_err());
}

#[test]
fn test_unknown_suffix_utf8_and_real_nul_are_not_eof() {
    for (source, range) in [
        ("alpha\n@", 6..7),
        ("alpha\nλ", 6..8),
        ("alpha\n\0", 6..7),
        ("alpha\0", 5..6),
        ("alpha😀", 5..9),
    ] {
        let errors = grammar::parse(source).expect_err("unknown or NUL suffix must reject");
        assert_eq!(errors.len(), 1, "{source:?}: {errors:?}");
        assert_eq!(errors[0].byte_span(), range, "{source:?}");
        assert!(
            matches!(
                errors[0].reason,
                adze::errors::ParseErrorReason::UnexpectedToken(_)
            ),
            "{source:?}: {errors:?}"
        );
        assert_eq!(
            errors[0].expected,
            vec![",".to_string(), "end of input".to_string()]
        );
        let doc = grammar::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Recovered);
        assert_eq!(doc.diagnostics().len(), 1);
        assert_eq!(doc.diagnostics()[0].byte_span(), range);
        assert_eq!(
            doc.diagnostics()[0].found.as_deref(),
            Some(&source[range.clone()])
        );
        assert!(doc.ast::<grammar::Row>().is_err());

        // The deterministic list may keep the prefix as recovered syntax.
        // It cannot extract that prefix or turn a bad scalar into EOF.
        let lr = ordinary::parse_document(source).unwrap();
        assert_eq!(lr.outcome(), ParseOutcome::Recovered);
        assert!(lr.tree().has_errors());
        assert_eq!(lr.diagnostics().len(), 1);
        assert_eq!(lr.diagnostics()[0].byte_span(), range);
        assert_eq!(
            lr.diagnostics()[0].found.as_deref(),
            Some(&source[range.clone()])
        );
        assert_eq!(ordinary::parse(source).unwrap_err()[0].byte_span(), range);
        assert!(lr.ast::<ordinary::CsvList>().is_err());
        assert!(
            lr.field_projection_view(list_owner(&lr), &["items"])
                .is_err()
        );
    }
}

fn prepared_table() -> adze_glr_core::ParseTable {
    let language = grammar::language();
    let mut table = adze::decoder::decode_parse_table(language);
    adze::__private::align_true_glr_parse_table_to_language_symbols(language, &mut table);
    adze::glr_streaming_runtime::prepare_streaming_parse_table(language, table)
}

#[test]
fn test_generated_adapter_proves_eof_after_declared_extras_and_clears_stall() {
    use adze::glr_streaming_internal_lexer::{
        StreamingInternalLexError, lex_generated_internal_at,
        make_generated_internal_streaming_lexer,
    };
    let language = grammar::language();
    let table = prepared_table();
    let mode = table.lex_mode(table.initial_state);
    // The public single-call API retains its existing explicit end-of-source None.
    assert_eq!(
        lex_generated_internal_at(language, "\r\n", 0, mode),
        Ok(None)
    );
    let (mut lexer, stall) = make_generated_internal_streaming_lexer(language);
    assert!(lexer("\n@", 0, mode).is_none());
    assert_eq!(stall.get(), Some(1));
    let eof = lexer("\r\n", 0, mode).expect("successful extra scan must deliver EOF to Driver");
    assert_eq!(
        (eof.kind, eof.start, eof.end),
        (u32::from(language.eof_symbol), 2, 2)
    );
    assert_eq!(stall.get(), None);
    assert!(
        lexer("\r\n", 3, mode).is_none(),
        "out-of-range request is not EOF evidence"
    );
    for source in ["\n@", "\nλ", "\n\0"] {
        assert_eq!(
            lex_generated_internal_at(language, source, 0, mode),
            Err(StreamingInternalLexError::NoProgress { pos: 1 })
        );
        assert!(lexer(source, 0, mode).is_none());
        assert_eq!(stall.get(), Some(1));
    }
}

#[test]
fn test_generated_adapter_keeps_requested_mode_and_absolute_token_ranges() {
    use adze::glr_streaming_internal_lexer::lex_generated_internal_at;
    let language = grammar::language();
    let table = prepared_table();
    let initial = table.lex_mode(table.initial_state);
    let first = lex_generated_internal_at(language, "zalpha", 1, initial)
        .unwrap()
        .unwrap();
    assert_eq!((first.start, first.end), (1, 6));
    assert_eq!(
        lex_generated_internal_at(language, "zalpha", 1, initial).unwrap(),
        Some(first)
    );
    assert!(lex_generated_internal_at(language, ",", 0, initial).is_err());
    let mode = table
        .lex_modes
        .iter()
        .copied()
        .find(|mode| {
            lex_generated_internal_at(language, ",", 0, *mode).is_ok_and(|token| token.is_some())
        })
        .expect("CSV comma has an admitted noninitial lex mode");
    assert_ne!(mode.lex_state, initial.lex_state);
    let delimiter = lex_generated_internal_at(language, ",", 0, mode)
        .unwrap()
        .unwrap();
    assert_ne!(delimiter.kind, u32::from(language.eof_symbol));
    assert_eq!((delimiter.start, delimiter.end), (0, 1));
}

#[test]
fn test_streaming_missing_item_after_trailing_extras_uses_physical_eof() {
    use adze::glr_streaming_internal_lexer::make_generated_internal_streaming_lexer;
    use adze_glr_core::ts_lexer::NextToken;
    use adze_glr_core::{Driver, LexMode};
    for source in ["alpha,", "alpha,\n", "alpha,\r\n"] {
        let table = prepared_table();
        let (lexer, _) = make_generated_internal_streaming_lexer(grammar::language());
        let forest = Driver::new(&table)
            .parse_streaming(
                source,
                lexer,
                None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
            )
            .expect("native missing-item recovery must see actual EOF");
        let view = forest.view();
        let mut work = view.roots().to_vec();
        let mut seen = std::collections::HashSet::new();
        let mut missing = std::collections::BTreeSet::new();
        while let Some(id) = work.pop() {
            if !seen.insert(id) {
                continue;
            }
            if view.error_meta(id).missing {
                let span = view.span(id);
                missing.insert((span.start as usize, span.end as usize));
            }
            work.extend_from_slice(view.best_children(id));
        }
        assert_eq!(
            missing,
            std::collections::BTreeSet::from([(source.len(), source.len())]),
            "{source:?}"
        );
        let typed = grammar::parse(source).expect_err("missing item cannot extract a valid CSV");
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].byte_span(), 5..6);
        assert_eq!(typed[0].expected, ["end of input"]);
        let doc = grammar::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Recovered);
        assert_eq!(doc.diagnostics().len(), 1);
        assert_eq!(doc.diagnostics()[0].byte_span(), 5..6);
        assert_eq!(doc.diagnostics()[0].found.as_deref(), Some(","));
        assert_eq!(doc.diagnostics()[0].expected, ["end of input"]);
    }
}
