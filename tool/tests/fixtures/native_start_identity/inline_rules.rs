use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::{ParseOutcome, SyntaxNode};

macro_rules! generated {
    ($module:ident) => {
        mod $module {
            include!(concat!(
                env!("OUT_DIR"),
                "/grammar_",
                stringify!($module),
                "/parser_",
                stringify!($module),
                ".rs"
            ));
        }
    };
}
generated!(inline_dense);
generated!(inline_compressed);
#[cfg(feature = "glr")]
generated!(inline_streaming);
generated!(inline_hidden_dense);
generated!(inline_hidden_compressed);
#[cfg(feature = "glr")]
generated!(inline_hidden_streaming);
#[cfg(feature = "glr")]
generated!(inline_hidden_paired);
generated!(inline_json);
mod inline_file {
    include!("grammar_inline_file/parser_inline_file.rs");
}

macro_rules! check_substitution {
    ($module:ident, $engine:expr, $hidden:literal) => {{
        assert_eq!(
            engine_dispatch_for_language($module::START_IDENTITY.language),
            $engine
        );
        for (input, kind) in [("(123)!", "number"), ("(abc)!", "word")] {
            let doc = $module::parse_document(input).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete, "{doc:?}");
            assert!(doc.diagnostics().is_empty());
            let root = doc.tree().root();
            assert_eq!(root.kind_name(), Some("source_file"));
            assert_eq!(root.child_count(), 4);
            let (left, part, right, tail) = (
                root.child(0).unwrap(),
                root.child(1).unwrap(),
                root.child(2).unwrap(),
                root.child(3).unwrap(),
            );
            assert_eq!(left.byte_range(), 0..1);
            assert_eq!(left.grammar_id().0, 1);
            assert_eq!(left.identity().alias_symbol_id().unwrap().0, 2);
            assert_eq!(right.byte_range(), 4..5);
            assert_eq!(right.grammar_id().0, 2);
            assert!(right.identity().alias_symbol_id().is_none());
            assert_eq!(tail.grammar_id().0, 3);
            assert_eq!(tail.identity().alias_symbol_id().unwrap().0, 1);
            assert_eq!(part.field_name(), Some("part"));
            let part = if $hidden {
                doc.validate_fields_strict_at(root.node_id()).unwrap();
                let fact = doc
                    .language()
                    .checked_field_semantics(root.grammar_id(), "part")
                    .unwrap()
                    .unwrap();
                assert!(fact.required && !fact.multiple);
                assert_eq!(fact.target_kinds.len(), 1);
                let nominal = doc.language().symbol(fact.target_kinds[0]).unwrap();
                assert!(nominal.is_supertype());
                assert_eq!(nominal.name(), "_value");
                if $engine == EngineDispatch::StreamingGlr {
                    assert_eq!(part.kind_name(), Some("_wrapped"));
                    let inner = part.child(0).unwrap();
                    assert_eq!(inner.grammar_id(), fact.target_kinds[0]);
                    inner.child(0).unwrap()
                } else {
                    part
                }
            } else {
                part
            };
            assert_eq!(part.kind_name(), Some(kind));
            assert_eq!(tail.field_name(), Some("tail"));
            let typed = $module::syntax::source_file(&doc).unwrap();
            let number = typed.part_number();
            let word = typed.part_word();
            let item = match (number, word, kind) {
                (Some(n), None, "number") => n.node_id(),
                (None, Some(w), "word") => w.node_id(),
                _ => panic!("wrong selected field for {input}"),
            };
            assert_eq!(item, part.node_id());
            assert_eq!(part.byte_range(), 1..4);
            #[cfg(feature = "selected-trees")]
            if $hidden {
                for name in ["word", "number", "_value"] {
                    let query = adze::query::compile_query_for_document(
                        &format!("(source_file part: ({name} @v))"),
                        &doc,
                    )
                    .unwrap();
                    let matches = query.matches_document(&doc).unwrap();
                    if name == kind || name == "_value" {
                        assert_eq!(matches.len(), 1);
                        assert_eq!(matches[0].captures.len(), 1);
                        assert_eq!(matches[0].captures[0].node_id, item);
                    } else {
                        assert!(matches.is_empty());
                    }
                }
            }
            let end = typed.tail().unwrap();
            assert_eq!(end.node_id(), tail.node_id());
            assert_eq!(end.text(), Some("!"));
            assert_eq!(end.byte_range(), Some(5..6));
            if $hidden {
                for suffix in ["λ", "😀", "\0"] {
                    let bad = $module::parse_document(&format!("{input}{suffix}")).unwrap();
                    assert_ne!(bad.outcome(), ParseOutcome::Complete);
                    assert_eq!(bad.diagnostics()[0].byte_span(), 6..6 + suffix.len());
                }
            }
        }
        for input in ["123!", "(123!)", "(abc)!\0", "(123)!λ"] {
            let doc = $module::parse_document(input).unwrap();
            assert_ne!(doc.outcome(), ParseOutcome::Complete, "{input:?}");
            assert!(!doc.diagnostics().is_empty());
        }
    }};
}

#[test]
fn generated_fields_follow_both_substitutions() {
    check_substitution!(inline_dense, EngineDispatch::DeterministicLr, false);
    check_substitution!(inline_compressed, EngineDispatch::DeterministicLr, false);
    #[cfg(feature = "glr")]
    check_substitution!(inline_streaming, EngineDispatch::StreamingGlr, false);
}

#[test]
fn inlining_preserves_the_hidden_supertype_and_aliased_tail() {
    check_substitution!(inline_hidden_dense, EngineDispatch::DeterministicLr, true);
    check_substitution!(
        inline_hidden_compressed,
        EngineDispatch::DeterministicLr,
        true
    );
    #[cfg(feature = "glr")]
    {
        check_substitution!(inline_hidden_streaming, EngineDispatch::StreamingGlr, true);
        check_substitution!(inline_hidden_paired, EngineDispatch::StreamingGlr, true);
    }
}

#[test]
fn file_and_json_use_the_same_physical_sequence() {
    macro_rules! check {
        ($module:ident) => {{
            for (source, value) in [("()123!", "123"), ("()test!", "test")] {
                let doc = $module::parse_document(source).unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete);
                let root = doc.tree().root();
                assert_eq!(root.child_count(), 4);
                let spans: Vec<_> = (0..4)
                    .map(|i| root.child(i).unwrap().byte_range())
                    .collect();
                assert_eq!(
                    spans,
                    [
                        0..1,
                        1..2,
                        2..2 + value.len(),
                        source.len() - 1..source.len()
                    ]
                );
                assert_eq!(&source[spans[2].clone()], value);
                for kind in doc.language().symbols() {
                    assert!(
                        !matches!(kind.name(), "bridge" | "prefix"),
                        "{}",
                        kind.name()
                    );
                }
            }
            for bad in ["123!", "(123!", "()!", "()123!λ"] {
                let doc = $module::parse_document(bad).unwrap();
                assert_ne!(doc.outcome(), ParseOutcome::Complete, "{bad:?}");
                assert!(!doc.diagnostics().is_empty());
            }
        }};
    }
    check!(inline_file);
    check!(inline_json);
}
