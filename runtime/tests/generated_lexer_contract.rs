//! Generated lexer integration on deterministic and streaming paths (#927, #1500).

#![cfg(all(test, feature = "pure-rust"))]

use adze_example::typed_ast_contract::grammar::{self, Expr};
use adze_example::words;

fn assert_generated_lexer_present(language: &adze::pure_parser::TSLanguage) {
    assert!(
        language.lex_fn.is_some(),
        "deterministic generated grammars must expose a mode-aware lex_fn"
    );
}

#[test]
fn generated_lexer_present_on_conflict_free_grammars() {
    assert_generated_lexer_present(grammar::language());
    assert_generated_lexer_present(words::grammar::language());
}

#[test]
fn parse_and_parse_document_agree_for_clean_input() {
    let source = "1 + 2 + 3";
    let typed = grammar::parse(source).expect("typed parse should succeed");
    let document = grammar::parse_document(source).expect("document parse should succeed");

    assert_eq!(
        typed,
        Expr::Add(
            Box::new(Expr::Add(
                Box::new(Expr::Number(1)),
                (),
                Box::new(Expr::Number(2)),
            )),
            (),
            Box::new(Expr::Number(3)),
        )
    );
    assert_eq!(document.ast::<Expr>().expect("document ast"), typed);
    assert!(document.diagnostics().is_empty());
}

#[test]
fn keyword_boundary_rejects_glued_identifier_prefix() {
    assert!(
        words::grammar::parse("ifhello").is_err(),
        "keyword prefix glued to identifier letters must not silently lex as keyword+word"
    );
}

#[test]
fn test_declared_word_delimits_only_matching_continuations() {
    use adze_example::lambda_calculus::grammar::{self as lambda, Expr as Lambda};

    // With both tokens eligible, a longer identifier wins.
    for source in ["letx", "let1"] {
        let expected = Lambda::Var(source.into());
        assert_eq!(lambda::parse(source).unwrap(), expected);
        let document = lambda::parse_document(source).unwrap();
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.ast::<Lambda>().unwrap(), expected);
    }

    // The words grammar requires "if" followed by [a-z_]+. Neither "9"
    // nor "λ" can extend that class. Only that scalar is invalid.
    for (source, span) in [("if9hello", 2..3), ("ifλhello", 2..4)] {
        let errors = words::grammar::parse(source).unwrap_err();
        assert_eq!(errors.len(), 1, "{source:?}");
        assert_eq!(errors[0].byte_span(), span);
        let document = words::grammar::parse_document(source).unwrap();
        assert_eq!(document.diagnostics().len(), 1);
        let diagnostic = &document.diagnostics()[0];
        assert_eq!(diagnostic.byte_span(), span);
        assert_eq!(diagnostic.found.as_deref(), Some(&source[span]));
        assert_eq!(diagnostic.expected, ["identifier"]);
        assert!(document.ast::<words::grammar::Words>().is_err());
    }
}

#[test]
fn invalid_lexical_input_returns_bounded_errors_without_panic() {
    let errors = grammar::parse("1 + @").expect_err("invalid token should fail typed parse");
    assert!(
        !errors.is_empty(),
        "expected at least one structured parse error"
    );
    assert!(
        errors.iter().all(|error| error.end >= error.start),
        "diagnostic spans must be bounded"
    );

    let document = grammar::parse_document("1 + @").expect("document parse should not panic");
    assert!(
        !document.diagnostics().is_empty(),
        "document path should surface lexical/parse diagnostics"
    );
}

#[test]
fn repeated_parse_is_deterministic() {
    let source = "10 + 20";
    let first = grammar::parse(source).expect("first parse");
    let second = grammar::parse(source).expect("second parse");
    assert_eq!(first, second);

    let doc_first = grammar::parse_document(source).expect("first document");
    let doc_second = grammar::parse_document(source).expect("second document");
    assert_eq!(
        doc_first.ast::<Expr>().expect("first document ast"),
        doc_second.ast::<Expr>().expect("second document ast")
    );
}

#[test]
fn meaningful_whitespace_is_skipped_via_generated_extras() {
    let spaced = grammar::parse("  1  +  2  ").expect("whitespace-surrounded expression");
    let tight = grammar::parse("1+2").expect("tight expression");
    assert_eq!(spaced, tight);
}

#[cfg(feature = "glr")]
#[test]
fn conflict_free_glr_routing_uses_generated_lexer_path() {
    // With glr enabled, conflict-free tables must route through pure_parser (generated lex_fn),
    // not parser_v4's legacy GrammarLexer.
    let language = grammar::language();
    assert_generated_lexer_present(language);

    let typed = grammar::parse("3 + 4").expect("glr-routed conflict-free parse");
    assert_eq!(
        typed,
        Expr::Add(Box::new(Expr::Number(3)), (), Box::new(Expr::Number(4)),)
    );
}

fn assert_bad_suffix<T: adze::Extract<T>>(
    source: &str,
    prefix_len: usize,
    errors: &[adze::errors::ParseError],
    document: &adze::document::AdzeDocument,
    outcome: adze::document::ParseOutcome,
) {
    use adze::errors::ParseErrorReason;

    let span = prefix_len..source.len();
    assert_eq!(errors.len(), 1, "{source:?}: {errors:?}");
    assert!(matches!(
        errors[0].reason,
        ParseErrorReason::UnexpectedToken(_)
    ));
    assert_eq!(errors[0].byte_span(), span, "{source:?}");
    assert_eq!(document.outcome(), outcome, "{source:?}");
    assert_eq!(document.diagnostics().len(), 1, "{source:?}");
    let diagnostic = &document.diagnostics()[0];
    assert_eq!(diagnostic.byte_span(), span, "{source:?}");
    assert_eq!(diagnostic.found.as_deref(), Some(&source[span.clone()]));
    let [related] = diagnostic.related_nodes.as_slice() else {
        panic!("expected one related error node for {source:?}");
    };
    let node = document.tree().node(*related).unwrap();
    assert_eq!(node.byte_range(), span);
    assert!(node.is_error() && !node.is_missing());
    assert_eq!(diagnostic.expected, errors[0].expected);
    assert_eq!(diagnostic.point_range.start.row, 0);
    assert_eq!(diagnostic.point_range.end.row, 0);
    assert_eq!(diagnostic.point_range.start.column as usize, prefix_len);
    assert_eq!(diagnostic.point_range.end.column as usize, source.len());
    assert!(document.tree().has_errors());
    assert!(document.ast::<T>().is_err());
}

#[test]
fn decimal_suffix_uses_the_scalar_after_the_complete_number() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze::document::ParseOutcome;
    use adze_python_subset::grammar as python;

    let engine = if cfg!(feature = "glr") {
        EngineDispatch::StreamingGlr
    } else {
        EngineDispatch::DeterministicLr
    };
    assert_eq!(engine_dispatch_for_language(python::language()), engine);
    assert_generated_lexer_present(python::language());

    for prefix in ["x = 50", "π = .5", "π = 1.5e-3"] {
        for suffix in ["😀", "，", "§", "\0"] {
            let source = format!("{prefix}{suffix}");
            let raw =
                adze_python_subset::parse(&source).expect_err("syntax accepted invalid suffix");
            let native = raw.downcast_ref::<adze::errors::ParseError>().unwrap();
            let Err(errors) = python::parse(&source) else {
                panic!("typed parse accepted {source:?}");
            };
            let document = python::parse_document(&source).unwrap();
            assert_eq!(native.byte_span(), prefix.len()..source.len(), "{source:?}");
            assert_bad_suffix::<python::Module>(
                &source,
                prefix.len(),
                &errors,
                &document,
                ParseOutcome::Recovered,
            );
            assert_eq!(native.expected, errors[0].expected);
        }
        assert!(!adze_python_subset::parse(prefix).unwrap().has_error());
        assert!(python::parse(prefix).is_ok());
        let document = python::parse_document(prefix).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.ast::<python::Module>().is_ok());
    }
}

#[test]
fn decimal_match_still_refuses_glued_identifiers_and_numbers() {
    use adze_python_subset::grammar as python;
    for suffix in ["a", "_", "$", "π", "中", "\u{301}", "٥", ".5"] {
        let source = format!("x = 1.5{suffix}");
        let raw = adze_python_subset::parse(&source).expect_err("syntax split a malformed number");
        let native = raw.downcast_ref::<adze::errors::ParseError>().unwrap();
        assert_eq!(native.byte_span().start, 4, "{source:?}");
        assert!(python::parse(&source).is_err(), "{source:?}");
        let document = python::parse_document(&source).unwrap();
        assert!(!document.diagnostics().is_empty(), "{source:?}");
        assert!(document.ast::<python::Module>().is_err(), "{source:?}");
    }
}

#[test]
fn test_literal_keyword_suffix_is_one_diagnostic_after_the_keyword() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze::document::ParseOutcome;
    use adze_example::boolean_expr::grammar::{self, BoolExpr};

    assert_eq!(
        engine_dispatch_for_language(grammar::language()),
        EngineDispatch::DeterministicLr
    );
    for suffix in ["😀", "\u{a0}", "x", "_", "9", "é", "\0"] {
        let source = format!("true{suffix}");
        let errors = grammar::parse(&source).unwrap_err();
        let document = grammar::parse_document(&source).unwrap();
        assert_bad_suffix::<BoolExpr>(&source, 4, &errors, &document, ParseOutcome::Recovered);
    }

    let clean = "true&&false";
    let expected = BoolExpr::And(
        Box::new(BoolExpr::Literal(true)),
        (),
        Box::new(BoolExpr::LiteralFalse(false)),
    );
    assert_eq!(grammar::parse(clean).unwrap(), expected);
    let document = grammar::parse_document(clean).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.ast::<BoolExpr>().unwrap(), expected);
}

#[cfg(feature = "glr")]
#[test]
fn test_streaming_keyword_suffix_is_one_diagnostic_after_the_keyword() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze::document::ParseOutcome;
    use adze_example::dangling_else::grammar::{self, Statement};

    assert_eq!(
        engine_dispatch_for_language(grammar::language()),
        EngineDispatch::StreamingGlr
    );
    for suffix in ["😀", "\u{a0}", "x", "9"] {
        let source = format!("other{suffix}");
        let errors = grammar::parse(&source).unwrap_err();
        let document = grammar::parse_document(&source).unwrap();
        assert_bad_suffix::<Statement>(&source, 5, &errors, &document, ParseOutcome::Recovered);
    }
    assert_eq!(grammar::parse("other").unwrap(), Statement::Other(()));
    assert_eq!(
        grammar::parse_document("other").unwrap().outcome(),
        ParseOutcome::Complete
    );
}
