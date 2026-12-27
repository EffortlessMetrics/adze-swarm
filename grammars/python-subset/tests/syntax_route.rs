//! Compare the standalone syntax caller with the generated Python APIs.
use adze::__private::engine_observation::{Event, observe};
use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::ParseOutcome;
use adze::errors::ParseError;
use adze_python_subset::{get_language, grammar as py, parse};

fn selected<T>(f: impl FnOnce() -> T) -> T {
    let route = engine_dispatch_for_language(get_language());
    #[cfg(feature = "glr")]
    assert_eq!(route, EngineDispatch::StreamingGlr);
    let input = match route {
        EngineDispatch::StreamingGlr => Event::StreamingInput,
        EngineDispatch::DeterministicLr => Event::LrInput,
        other => panic!("unexpected Python route {other:?}"),
    };
    let (result, events) = observe(f);
    assert_eq!(events, [Event::Selected(route), input]);
    result
}

#[test]
fn syntax_and_generated_views_parse_the_same_input_once() {
    println!(
        "Python route {:?}",
        engine_dispatch_for_language(get_language())
    );
    for source in [
        "",
        "pass",
        "pass\n",
        "π=3.14\n",
        "def hello(): pass\n",
        "def hello():\n    pass\n",
        "x = 1\ny = 2\n",
    ] {
        let raw = selected(|| parse(source)).unwrap_or_else(|error| panic!("{source:?}: {error}"));
        assert_eq!(raw.kind(), "Module");
        assert_eq!(raw.start_byte()..raw.end_byte(), 0..source.len());
        assert!(!raw.has_error());
        let document = selected(|| py::parse_document(source)).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert_eq!(document.source_bytes(), source.as_bytes());
        let direct = selected(|| py::parse(source)).unwrap();
        let projected = document.ast::<py::Module>().unwrap();
        let count = if source.is_empty() {
            0
        } else if source.starts_with("x =") {
            2
        } else {
            1
        };
        assert_eq!(direct.statements.len(), count);
        assert_eq!(projected.statements.len(), count);
    }
}

#[path = "support/delimited.rs"]
mod delimited;

fn assert_failed_once(source: &str, expected: std::ops::Range<usize>) {
    let error = selected(|| parse(source)).expect_err(source);
    let native = error
        .downcast_ref::<ParseError>()
        .unwrap_or_else(|| panic!("{source:?}: {error}"));
    let Err(typed) = selected(|| py::parse(source)) else {
        panic!("typed accepted {source:?}")
    };
    let document = selected(|| py::parse_document(source)).unwrap();
    assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
    assert_eq!(native.byte_span(), expected, "{source:?} {native}");
    assert_eq!(typed[0].byte_span(), native.byte_span());
    assert_eq!(typed[0].to_string(), native.to_string());
    assert_eq!(typed[0].expected, native.expected);
    assert_eq!(document.diagnostics()[0].byte_span(), native.byte_span());
    assert!(document.ast::<py::Module>().is_err());
    assert_eq!(selected(|| parse("x = 1")).unwrap().kind(), "Module");
}

#[test]
fn invalid_suffix_never_retries_or_returns_a_prefix() {
    for suffix in ["\0", "😀", "?", "@"] {
        let source = format!("x = 1 + 2 {suffix}");
        assert_failed_once(&source, 10..source.len());
    }
    for source in ["x = ", "def foo(\n"] {
        assert_failed_once(source, source.len()..source.len());
    }
    assert_failed_once("def hello(): pass;;\n", 18..19);
}

#[path = "support/refusal.rs"]
mod refusal;

#[test]
fn syntax_reports_the_missing_newline_at_the_insertion_point() {
    for (source, offset) in [
        ("pass pass\n", 4),
        ("pass \t  pass\n", 4),
        ("pass\x0bpass\n", 4),
        ("pass\x0cpass\n", 4),
        ("x = 1 y = 2\n", 5),
        ("π = 1 λ = 2\n", 6),
        ("pass def hello(): pass\n", 4),
        ("pass\npass pass\n", 9),
    ] {
        let error = selected(|| parse(source)).expect_err(source);
        let native = error
            .downcast_ref::<ParseError>()
            .unwrap_or_else(|| panic!("{source:?}: {error}"));
        assert_eq!(native.byte_span(), offset..offset, "{source:?} {native}");
        assert_eq!(native.expected, ["newline"], "{source:?} {native}");
    }
}

#[test]
fn selected_syntax_uses_the_grammar_whitespace_set() {
    for source in [
        "pass ",
        "pass\x0c",
        "pass\n\x0cpass\n",
        "pass\x0b",
        "pass\n\x0bpass\n",
        "pass\r\n",
        "pass\t",
    ] {
        let raw = selected(|| parse(source)).unwrap_or_else(|error| panic!("{source:?}: {error}"));
        assert!(!raw.has_error());
        let document = selected(|| py::parse_document(source)).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert_eq!(document.source_bytes(), source.as_bytes());
        let expected = if source.matches("pass").count() == 2 {
            2
        } else {
            1
        };
        assert_eq!(
            selected(|| py::parse(source)).unwrap().statements.len(),
            expected
        );
        assert_eq!(
            document.ast::<py::Module>().unwrap().statements.len(),
            expected
        );
    }
}

#[test]
fn raw_syntax_keeps_the_selected_engines_extra_policy() {
    let source = "  x = 1  ";
    let raw = selected(|| parse(source)).unwrap();
    let mut pending = vec![&raw];
    let mut spaces = Vec::new();
    let mut assignment = None;
    let mut empty = Vec::new();
    while let Some(node) = pending.pop() {
        if node.kind() == "Assignment" {
            assignment = Some(node.start_byte()..node.end_byte());
        }
        if node.start_byte() == node.end_byte() {
            empty.push(node.start_byte());
        }
        if node.is_extra() {
            spaces.push(node.start_byte()..node.end_byte());
        }
        pending.extend(node.children().iter().rev());
    }
    let span = raw.start_byte()..raw.end_byte();
    if engine_dispatch_for_language(get_language()) == EngineDispatch::DeterministicLr {
        assert_eq!(span, 0..9);
        assert_eq!(spaces, [0..1, 1..2, 3..4, 5..6, 7..8, 8..9]);
    } else {
        // Streaming records no extra nodes. The absent statement terminator is
        // an empty production, located at EOF after the skipped spaces, so it
        // carries the enclosing span past the assignment.
        assert_eq!(empty, [source.len()]);
        assert_eq!(span, 2..source.len());
        assert!(spaces.is_empty());
    }
    assert_eq!(assignment, Some(2..7));
    let document = selected(|| py::parse_document(source)).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.source_bytes(), source.as_bytes());
}

#[test]
fn conflict_uses_the_compiled_profile_once() {
    let source = "def hello(): pass;\n";
    if engine_dispatch_for_language(get_language()) == EngineDispatch::DeterministicLr {
        // The LR profile reads the semicolon as a separator and misses the
        // statement after it. It must neither return a prefix nor retry
        // through the streaming profile.
        assert_failed_once(source, source.len()..source.len());
        return;
    }
    let raw = selected(|| parse(source)).unwrap();
    let mut pending = vec![&raw];
    let mut semicolons = Vec::new();
    while let Some(node) = pending.pop() {
        if node.child_count() == 0 && node.utf8_text(source.as_bytes()) == Ok(";") {
            semicolons.push(node.start_byte()..node.end_byte());
        }
        pending.extend(node.children());
    }
    assert_eq!(semicolons.len(), 1);
    assert_eq!(semicolons[0], 17..18);
    let direct = selected(|| py::parse(source)).unwrap();
    let document = selected(|| py::parse_document(source)).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    for module in [direct, document.ast::<py::Module>().unwrap()] {
        let [py::Statement::Compound(py::CompoundStatement::Function(function))] =
            module.statements.as_slice()
        else {
            panic!("expected a single function");
        };
        let py::Suite::Inline(inline) = &function.body else {
            panic!("expected an inline suite")
        };
        assert!(matches!(
            inline.statements.as_slice(),
            [py::SimpleStmt::Pass(_)]
        ));
        assert_eq!(inline._trailing_semicolon, Some(()));
    }
}
