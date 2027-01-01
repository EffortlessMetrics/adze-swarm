#[cfg(test)]
mod inline_rules;
#[cfg(all(test, feature = "selected-trees"))]
mod selected;
#[cfg(all(test, feature = "glr"))]
mod candidate_fault {
    mod fork_modes {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_modes/parser_fork_modes.rs"
        ));
    }
    use adze::__private::{
        EngineDispatch, engine_dispatch_for_language, parse_document_with_identity,
        parse_with_identity,
    };
    use adze::errors::ParseErrorReason;
    use adze::lex::TsLexer;
    use adze::pure_parser::TSLexState;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    static FAULTS: AtomicUsize = AtomicUsize::new(0);
    static EXTRACTIONS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Debug)]
    struct Counted;
    impl adze::Extract<Counted> for Counted {
        type LeafFn = ();
        fn extract(
            _: Option<&adze::pure_parser::ParsedNode>,
            _: &[u8],
            _: usize,
            _: Option<&()>,
        ) -> Self {
            EXTRACTIONS.fetch_add(1, SeqCst);
            Self
        }
    }

    unsafe extern "C" fn early_eof(ptr: *mut core::ffi::c_void, mode: TSLexState) -> bool {
        let original = fork_modes::START_IDENTITY.language;
        let Some(scan) = original.lex_fn else {
            return false;
        };
        // SAFETY: generated parsing supplies a live lexer to this callback.
        unsafe {
            let lex = ptr.cast::<TsLexer>();
            let byte = ((*lex).lookahead)(lex);
            if scan(ptr, mode) {
                return true;
            }
            if byte == u32::from(b'q') || byte == u32::from(b'r') {
                // Only the opposite branch rejects this byte. Inject an invalid
                // one-byte EOF competing with the longer valid "qq" or "rr".
                FAULTS.fetch_add(1, SeqCst);
                ((*lex).advance)(lex, false);
                ((*lex).mark_end)(lex);
                (*lex).result_symbol = original.eof_symbol;
                return true;
            }
        }
        false
    }

    mod fork_gaps {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_gaps/parser_fork_gaps.rs"
        ));
    }

    mod fork_separator {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_separator/parser_fork_separator.rs"
        ));
    }

    mod fork_list {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_list/parser_fork_list.rs"
        ));
    }

    mod fork_wrapped {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_wrapped/parser_fork_wrapped.rs"
        ));
    }

    mod fork_line {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_line/parser_fork_line.rs"
        ));
    }

    #[test]
    fn test_shifted_newline_prevents_trailing_separator_rewrite() {
        let id = fork_line::START_IDENTITY;
        let language = id.language;
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::StreamingGlr
        );
        for source in ["x", "x;\nqq", "x;\nrr"] {
            let doc =
                parse_document_with_identity(source, language, Some(&id), "fork_line").unwrap();
            assert_eq!(
                doc.outcome(),
                adze::document::ParseOutcome::Complete,
                "{doc:?}"
            );
        }
        let source = "x;\n";
        let doc = parse_document_with_identity(source, language, Some(&id), "fork_line").unwrap();
        let [diagnostic] = doc.diagnostics() else {
            panic!("one missing terminal: {doc:?}")
        };
        assert_eq!(diagnostic.byte_span(), 3..3, "{diagnostic:?}");
        assert_eq!(diagnostic.found.as_deref(), Some("end of input"));
        assert!(diagnostic.expected.iter().any(|s| s == "qq" || s == "rr"));
        assert!(!diagnostic.expected.iter().any(|s| s == "end of input"));
        for errors in [
            parse_with_identity::<Counted>(source, language, Some(&id)).unwrap_err(),
            doc.ast::<Counted>().unwrap_err(),
        ] {
            let [error] = errors.as_slice() else {
                panic!("one EOF rejection: {errors:?}")
            };
            assert_eq!(error.byte_span(), 3..3, "{error:?}");
            assert_eq!(error.expected, diagnostic.expected);
        }
    }

    mod fork_pair {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_pair/parser_fork_pair.rs"
        ));
    }
    mod fork_list_pair {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_list_pair/parser_fork_list_pair.rs"
        ));
    }
    mod fork_list_triple {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_list_triple/parser_fork_list_triple.rs"
        ));
    }

    #[test]
    fn test_complete_prefix_preserves_trailing_separator_diagnostic() {
        for (name, mut id) in [
            ("fork_list", fork_list::START_IDENTITY),
            ("fork_list_pair", fork_list_pair::START_IDENTITY),
            ("fork_list_triple", fork_list_triple::START_IDENTITY),
        ] {
            let original = id.language;
            let mut fixed = *original;
            fixed.lex_fn = None;
            let fixed = Box::leak(Box::new(fixed));
            for language in [fixed as &_, original] {
                id.language = language;
                let complete =
                    parse_document_with_identity("x", language, Some(&id), name).unwrap();
                assert_eq!(complete.outcome(), adze::document::ParseOutcome::Complete);
                for source in ["x;", "x;t", "x; "] {
                    let doc =
                        parse_document_with_identity(source, language, Some(&id), name).unwrap();
                    let [diagnostic] = doc.diagnostics() else {
                        panic!("one trailing separator: {doc:?}")
                    };
                    // Only t is declared extra. The historical fixed-token
                    // lexer skips spaces, but the generated lexer rejects one.
                    let (span, found, expected): (_, _, &[&str]) =
                        if source == "x; " && language.lex_fn.is_some() {
                            (2..3, " ", &["qq", "rr"])
                        } else {
                            (1..2, ";", &["end of input"])
                        };
                    assert_eq!(
                        diagnostic.byte_span(),
                        span,
                        "{name} {source:?}: {diagnostic:?}"
                    );
                    assert_eq!(diagnostic.found.as_deref(), Some(found));
                    assert_eq!(diagnostic.expected, expected);
                    for errors in [
                        parse_with_identity::<Counted>(source, language, Some(&id)).unwrap_err(),
                        doc.ast::<Counted>().unwrap_err(),
                    ] {
                        let [error] = errors.as_slice() else {
                            panic!("one trailing separator: {errors:?}")
                        };
                        assert_eq!(error.byte_span(), span, "{error:?}");
                        assert_eq!(error.expected, diagnostic.expected);
                    }
                }
            }
        }
    }

    mod fork_prefix {
        include!(concat!(
            env!("OUT_DIR"),
            "/grammar_fork_prefix/parser_fork_prefix.rs"
        ));
    }

    #[test]
    fn test_completeness_precedes_ranking_and_ambiguity() {
        let mut id = fork_prefix::START_IDENTITY;
        let mut fixed = *id.language;
        fixed.lex_fn = None;
        id.language = Box::leak(Box::new(fixed));
        assert_eq!(
            engine_dispatch_for_language(id.language),
            EngineDispatch::LegacyGlrWithoutLexFn
        );
        for source in ["x", "x ", "xt"] {
            let doc = parse_document_with_identity(source, id.language, Some(&id), "fork_prefix")
                .unwrap();
            assert_eq!(
                doc.outcome(),
                adze::document::ParseOutcome::Complete,
                "{doc:?}"
            );
            assert_eq!(doc.tree().root().byte_range(), 0..source.len());
            if source.len() == 1 {
                let [ambiguity] = doc.ambiguities() else {
                    panic!("two complete reductions: {doc:?}")
                };
                assert_eq!(ambiguity.alternatives.len(), 2);
            } else {
                assert!(
                    doc.ambiguities().is_empty(),
                    "a prefix cannot compete with a complete root"
                );
                assert_eq!(doc.tree().root().child(1).unwrap().byte_range(), 2..2);
            }
        }
    }

    include!("declared_extras.rs");

    /// Children other than declared extras. A generated lexer keeps a named
    /// extra in the tree, and the root spans it, as in Tree-sitter. The fixed
    /// token bridge for languages without a lexer drops it.
    fn required_children<'doc>(
        doc: &'doc adze::document::AdzeDocument,
        lexed: bool,
    ) -> Vec<adze::document::AdzeNode<'doc>> {
        let root = doc.tree().root();
        let children: Vec<_> = (0..root.child_count())
            .map(|index| root.child(index).unwrap())
            .collect();
        assert!(lexed || children.iter().all(|child| !child.is_extra()));
        children
            .into_iter()
            .filter(|child| !child.is_extra())
            .collect()
    }

    #[derive(Debug)]
    struct RootSpan(std::ops::Range<usize>);
    impl adze::Extract<RootSpan> for RootSpan {
        type LeafFn = ();
        fn extract(
            node: Option<&adze::pure_parser::ParsedNode>,
            _: &[u8],
            _: usize,
            _: Option<&()>,
        ) -> Self {
            let node = node.expect("complete start");
            Self(node.start_byte..node.end_byte)
        }
    }

    #[test]
    fn test_declared_trailing_extras_require_contiguous_token_coverage() {
        // A declared extra can also come after the last semantic child.
        // The accepted start has no nullable pad on this branch.
        for (mut id, name) in [
            (fork_list::START_IDENTITY, "fork_list"),
            (fork_wrapped::START_IDENTITY, "fork_wrapped"),
        ] {
            let original = id.language;
            let mut fixed = *original;
            fixed.lex_fn = None;
            let fixed = Box::leak(Box::new(fixed));
            assert_eq!(
                engine_dispatch_for_language(fixed),
                EngineDispatch::LegacyGlrWithoutLexFn
            );
            for language in [original, fixed] {
                id.language = language;
                for (source, span) in [("x", 0..1), ("tx", 1..2), ("xt", 0..1), ("txtt", 1..2)] {
                    let doc =
                        parse_document_with_identity(source, language, Some(&id), name).unwrap();
                    assert_eq!(
                        doc.outcome(),
                        adze::document::ParseOutcome::Complete,
                        "{source:?} fixed={}: {doc:?}",
                        language.lex_fn.is_none()
                    );
                    let root = doc.tree().root();
                    let lexed = language.lex_fn.is_some();
                    let [item] = required_children(&doc, lexed)[..] else {
                        panic!("{source:?}: {doc:?}")
                    };
                    assert_eq!(item.byte_range(), span);
                    // The document extracts from the only required child.
                    assert_eq!(doc.ast::<RootSpan>().unwrap().0, span);
                    let span = if lexed { 0..source.len() } else { span };
                    assert_eq!(root.byte_range(), span);
                    assert!(doc.ambiguities().is_empty());
                    assert_eq!(
                        parse_with_identity::<RootSpan>(source, language, Some(&id))
                            .unwrap()
                            .0,
                        span
                    );
                }
            }
            id.language = fixed;
            for (source, span) in [
                ("x ", 1..2),
                ("x t", 1..2),
                ("xt ", 2..3),
                ("xt t", 2..3),
                ("xt@", 2..3),
                ("xt\0", 2..3),
                ("xt😀", 2..6),
            ] {
                let doc = parse_document_with_identity(source, fixed, Some(&id), name).unwrap();
                assert_ne!(
                    doc.outcome(),
                    adze::document::ParseOutcome::Complete,
                    "{source:?}"
                );
                assert_eq!(doc.diagnostics()[0].byte_span(), span, "{source:?}");
                for errors in [
                    doc.ast::<RootSpan>().unwrap_err(),
                    parse_with_identity::<RootSpan>(source, fixed, Some(&id)).unwrap_err(),
                ] {
                    assert_eq!(errors[0].byte_span(), span, "{source:?}");
                }
            }
        }
    }

    #[test]
    fn test_declared_extras_do_not_occupy_parse_stack_slots() {
        let mut id = fork_gaps::START_IDENTITY;
        let original = id.language;
        let mut fixed = *original;
        fixed.lex_fn = None;
        let fixed = Box::leak(Box::new(fixed));
        for language in [fixed as &_, original] {
            id.language = language;
            for (source, start) in [("xaa;qq", 0), ("txaa;qq", 1), ("xtaa;tqq", 0)] {
                let doc =
                    parse_document_with_identity(source, language, Some(&id), "fork_gaps").unwrap();
                assert_eq!(
                    doc.outcome(),
                    adze::document::ParseOutcome::Complete,
                    "{source}: {doc:?}"
                );
                let lexed = language.lex_fn.is_some();
                let children = required_children(&doc, lexed);
                let root_start = if lexed { 0 } else { start };
                assert_eq!(doc.tree().root().byte_range(), root_start..source.len());
                assert_eq!(children[0].byte_range(), start..start + 1);
                assert_eq!(children[2].byte_range(), source.len() - 2..source.len());
            }
        }
    }

    #[test]
    fn test_nullable_tail_uses_physical_eof_after_skipped_whitespace() {
        let mut id = fork_gaps::START_IDENTITY;
        let mut fixed = *id.language;
        fixed.lex_fn = None;
        id.language = Box::leak(Box::new(fixed));
        for source in ["xaa;qq ", "xaa;rr  "] {
            let doc =
                parse_document_with_identity(source, id.language, Some(&id), "fork_gaps").unwrap();
            assert_eq!(
                doc.outcome(),
                adze::document::ParseOutcome::Complete,
                "{doc:?}"
            );
            let root = doc.tree().root();
            assert_eq!(root.byte_range(), 0..source.len());
            assert_eq!(root.child(2).unwrap().byte_range(), 4..6);
            assert_eq!(
                root.child(3).unwrap().byte_range(),
                source.len()..source.len()
            );
        }
    }

    #[test]
    fn test_required_token_ending_in_semicolon_is_not_a_separator() {
        for (name, source, mut id) in [
            ("fork_gaps", "xaa;", fork_gaps::START_IDENTITY),
            ("fork_separator", "x;", fork_separator::START_IDENTITY),
            ("fork_pair", "x;", fork_pair::START_IDENTITY),
        ] {
            let eof = source.len();
            let original = id.language;
            let mut fixed = *original;
            fixed.lex_fn = None;
            let fixed = Box::leak(Box::new(fixed));
            for language in [fixed as &_, original] {
                id.language = language;
                let doc = parse_document_with_identity(source, language, Some(&id), name).unwrap();
                let [diagnostic] = doc.diagnostics() else {
                    panic!("one missing terminal at EOF: {doc:?}")
                };
                assert_eq!(diagnostic.byte_span(), eof..eof, "{diagnostic:?}");
                assert_eq!(diagnostic.found.as_deref(), Some("end of input"));
                assert!(
                    diagnostic.expected.iter().any(|s| s == "qq" || s == "rr"),
                    "{diagnostic:?}"
                );
                assert!(!diagnostic.expected.iter().any(|s| s == "end of input"));
                for errors in [
                    parse_with_identity::<Counted>(source, language, Some(&id)).unwrap_err(),
                    doc.ast::<Counted>().unwrap_err(),
                ] {
                    let [error] = errors.as_slice() else {
                        panic!("one EOF rejection: {errors:?}")
                    };
                    assert_eq!(error.byte_span(), eof..eof, "{error:?}");
                    assert_eq!(error.expected, diagnostic.expected);
                }
            }
        }
    }

    #[test]
    fn test_other_mode_cannot_hide_an_early_eof() {
        let mut id = fork_modes::START_IDENTITY;
        let original = id.language;
        assert_eq!(
            engine_dispatch_for_language(original),
            EngineDispatch::StreamingGlr
        );
        for input in ["xaqq", "xarr"] {
            assert_eq!(
                fork_modes::parse_document(input).unwrap().outcome(),
                adze::document::ParseOutcome::Complete
            );
            parse_with_identity::<Counted>(input, original, Some(&id)).unwrap();
        }
        assert_eq!(EXTRACTIONS.swap(0, SeqCst), 2);
        let mut raw = *original;
        raw.lex_fn = Some(early_eof);
        let lang = Box::leak(Box::new(raw));
        id.language = lang;
        // Swap which candidate succeeds without changing the prefix or the
        // reachable modes. The first fault location must survive either order.
        for input in ["xaqq", "xarr"] {
            let typed = parse_with_identity::<Counted>(input, lang, Some(&id));
            let retained = parse_document_with_identity(input, lang, Some(&id), "fork_modes");
            assert_eq!(FAULTS.swap(0, SeqCst), 2);
            assert_eq!(EXTRACTIONS.load(SeqCst), 0);
            let Err(doc_errors) = retained else {
                panic!("unexpected document")
            };
            for errors in [typed.unwrap_err(), doc_errors] {
                let [error] = errors.as_slice() else {
                    panic!("one failure expected")
                };
                assert!(
                    matches!(&error.reason,ParseErrorReason::GlrRuntimeFailure(detail) if detail.contains("EOF"))
                );
                assert_eq!(error.byte_span(), 2..2);
                assert!(error.expected.is_empty());
            }
        }
        parse_with_identity::<Counted>("xaqq", original, Some(&fork_modes::START_IDENTITY))
            .unwrap();
        assert_eq!(EXTRACTIONS.swap(0, SeqCst), 1);

        // The same fork without a generated lexer has two-byte terminals.
        // A repair before one must retain its full physical range.
        let mut fixed = *original;
        fixed.lex_fn = None;
        let fixed = Box::leak(Box::new(fixed));
        id.language = fixed;
        for input in ["xqq", "xrr"] {
            let errors = parse_with_identity::<Counted>(input, fixed, Some(&id)).unwrap_err();
            let doc = parse_document_with_identity(input, fixed, Some(&id), "fork_modes").unwrap();
            assert_eq!(
                doc.outcome(),
                adze::document::ParseOutcome::Recovered,
                "{doc:?}"
            );
            let [diagnostic] = doc.diagnostics() else {
                panic!("one missing a: {doc:?}");
            };
            assert_eq!(diagnostic.byte_span(), 1..3, "{diagnostic:?}");
            assert_eq!(diagnostic.found.as_deref(), Some(&input[1..]));
            assert_eq!(diagnostic.expected, ["a"]);
            // The displayed token is clean. The smallest recovered
            // construct covering it owns the zero-width insertion.
            let [owner] = diagnostic.related_nodes.as_slice() else {
                panic!("one recovered construct is required")
            };
            let recovered = doc.tree().node(*owner).unwrap();
            assert!(recovered.flags().has_error());
            assert_eq!(recovered.byte_range(), 0..3);
            let missing = recovered.child(1).unwrap();
            assert!(missing.flags().is_missing() && missing.flags().is_error());
            assert_eq!(missing.byte_range(), 1..1);
            assert_eq!(recovered.child(2).unwrap().byte_range(), 1..3);
            for rejected in [errors, doc.ast::<Counted>().unwrap_err()] {
                let [error] = rejected.as_slice() else {
                    panic!("one rejection expected")
                };
                assert_eq!(error.byte_span(), 1..3);
                assert_eq!(error.expected, ["a"]);
                assert!(
                    matches!(&error.reason, ParseErrorReason::UnexpectedToken(token)
                    if token.starts_with(&input[1..]))
                );
            }
            assert_eq!(EXTRACTIONS.load(SeqCst), 0);
        }
    }
}

macro_rules! imported {
    ($module:ident, $file:literal) => {
        mod $module {
            include!(concat!(env!("OUT_DIR"), "/", $file));
        }
    };
}
imported!(pattern_choice, "imported_pattern_choice.rs");
imported!(pattern_sequence, "imported_pattern_sequence.rs");
imported!(literal_choice, "imported_literal_choice.rs");
imported!(literal_sequence, "imported_literal_sequence.rs");
imported!(same_name_choice, "imported_same_name_choice.rs");
imported!(same_name_sequence, "imported_same_name_sequence.rs");
imported!(nested, "nested.rs");
imported!(forward, "forward.rs");
imported!(backward, "backward.rs");
imported!(marked, "grammar_marked/parser_marked.rs");
imported!(decimal, "decimal.rs");
imported!(boolean, "boolean.rs");
imported!(prefixed, "prefixed.rs");
imported!(one_kw, "grammar_one_kw/parser_one_kw.rs");
imported!(many_kw, "grammar_many_kw/parser_many_kw.rs");
imported!(named_kw, "grammar_named_kw/parser_named_kw.rs");
imported!(seq_kw, "grammar_seq_kw/parser_seq_kw.rs");
imported!(regex_kw, "grammar_regex_kw/parser_regex_kw.rs");
#[cfg(test)]
mod tests {
    use super::*;
    use adze::document::{AdzeDocument, NodeId, ParseOutcome};
    fn assert_leaf(document: &AdzeDocument, source: &str, binding: u16, wrapper: u16, start: u16) {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.tree().root().byte_range(), 0..source.len());
        let nodes: Vec<_> = (0..document.tree().node_count())
            .map(NodeId::new)
            .map(|id| document.tree().node(id).unwrap())
            .collect();
        // This control isolates the imported-reference lowering at the
        // declared semantic owner. The independently retained global root
        // identity red is not relaxed by this additional scoped oracle.
        let owners: Vec<_> = nodes
            .iter()
            .filter(|node| node.grammar_id().0 == start)
            .collect();
        assert_eq!(owners.len(), 1);
        assert_eq!(owners[0].byte_range(), 0..source.len());
        assert_eq!(owners[0].child_count(), 1);
        assert_ne!(owners[0].child(0).unwrap().grammar_id().0, wrapper);
        let selected: Vec<_> = nodes
            .iter()
            .filter(|node| node.grammar_id().0 == binding)
            .collect();
        assert_eq!(selected.len(), 1);
        assert!(selected[0].flags().is_terminal());
        assert_eq!(selected[0].utf8_text().unwrap(), source);
        assert_eq!(selected[0].byte_range(), 0..source.len());
        assert_eq!(owners[0].child(0).unwrap().node_id(), selected[0].node_id());
    }
    fn assert_other_choice(document: &AdzeDocument, binding: u16, wrapper: u16, start: u16) {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        let owner = (0..document.tree().node_count())
            .map(NodeId::new)
            .map(|id| document.tree().node(id).unwrap())
            .find(|node| node.grammar_id().0 == start)
            .unwrap();
        let child = owner.child(0).unwrap();
        assert!(child.flags().is_terminal());
        assert_eq!(child.utf8_text().unwrap(), "!");
        assert_eq!(child.byte_range(), 0..1);
        assert_ne!(child.grammar_id().0, binding);
        assert_ne!(child.grammar_id().0, wrapper);
    }
    #[test]
    fn test_keyword_boundaries_follow_what_a_token_matches() {
        type Parse = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;
        // Tree-sitter 0.27.3 gives a token that is a rule behind the `word` rule
        // no boundary, and so does the engine for imported grammars. See
        // `keywords_end_where_tree_sitter_ends_them`.
        for (parse, words, has_boundary) in [
            (one_kw::parse_document as Parse, &["if"][..], true),
            (seq_kw::parse_document, &["if"], true),
            (many_kw::parse_document, &["if", "for", "i"], true),
            (named_kw::parse_document, &["if", "for"], false),
            (regex_kw::parse_document, &["if", "for"], true),
        ] {
            for word in words {
                let doc = parse(&format!("{word} hello")).unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete, "{word}: {doc:?}");
                assert!(doc.diagnostics().is_empty());
                let mut leaves = (0..doc.tree().node_count())
                    .map(NodeId::new)
                    .map(|id| doc.tree().node(id).unwrap())
                    .filter(|node| node.flags().is_terminal());
                let selected = leaves.find(|node| node.byte_range().start == 0).unwrap();
                assert_eq!(selected.byte_range(), 0..word.len());
                assert_eq!(selected.utf8_text().unwrap(), *word);
                let bad = parse(&format!("{word}hello")).unwrap();
                if !has_boundary {
                    assert_eq!(bad.outcome(), ParseOutcome::Complete, "{word}hello");
                    assert!(bad.diagnostics().is_empty());
                    continue;
                }
                assert_ne!(bad.outcome(), ParseOutcome::Complete, "{word}hello");
                // The whole word is wrong, not its first letter.
                assert_eq!(bad.diagnostics()[0].byte_span(), 0..word.len() + 5);
            }
        }
    }

    #[test]
    fn test_wrapped_sequences_and_choices_are_one_full_token() {
        type Parse = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;
        for (parse, valid, invalid) in [
            (
                decimal::parse_document as Parse,
                &["12.5", "0.95"][..],
                &["1", ".2", "1.", "1x2", "1. 2", "1 .2"][..],
            ),
            (
                boolean::parse_document,
                &["true", "t", "false", "a.b"],
                &["tru", "t rue", "axb", "false!"],
            ),
            (
                prefixed::parse_document,
                &["abc", "abxyz"],
                &["ab", "ab3", "ab xy", "a bx"],
            ),
        ] {
            for &input in invalid {
                let doc = parse(input).unwrap();
                assert_ne!(doc.outcome(), ParseOutcome::Complete, "{input}");
                assert!(!doc.diagnostics().is_empty(), "{input}");
            }
            for &input in valid {
                let doc = parse(input).unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete, "{input}: {doc:?}");
                assert!(doc.diagnostics().is_empty());
                let root = doc.tree().root();
                assert_eq!(root.child_count(), 1);
                let leaf = root.child(0).unwrap();
                assert!(leaf.flags().is_terminal());
                assert_eq!(leaf.byte_range(), 0..input.len());
                assert_eq!(leaf.utf8_text().unwrap(), input);
                let bad = parse(&format!("{input}λ")).unwrap();
                assert_eq!(
                    bad.diagnostics()[0].byte_span(),
                    input.len()..input.len() + 2
                );
            }
        }
    }
    #[test]
    fn test_lexical_repeat_consumes_one_full_token() {
        for (input, expected) in [
            ("!xxx", ParseOutcome::Complete),
            ("!xxxλ", ParseOutcome::Failed),
            ("!x", ParseOutcome::Complete),
        ] {
            let doc = marked::parse_document(input).unwrap();
            assert_eq!(doc.outcome(), expected, "{input}");
            if expected == ParseOutcome::Complete {
                assert!(doc.diagnostics().is_empty());
                let leaves = (0..doc.tree().node_count())
                    .map(NodeId::new)
                    .map(|id| doc.tree().node(id).unwrap())
                    .filter(|n| n.flags().is_terminal())
                    .map(|n| (n.utf8_text().unwrap().to_owned(), n.byte_range()))
                    .collect::<Vec<_>>();
                assert_eq!(
                    leaves,
                    [
                        ("!".to_owned(), 0..1),
                        (input[1..].to_owned(), 1..input.len())
                    ]
                );
            } else {
                assert_eq!(doc.diagnostics()[0].byte_span(), 4..6);
            }
        }
    }
    #[test]
    fn test_nested_choice_keeps_both_literal_branches() {
        for source in ["a!", "b!"] {
            let doc = nested::parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete, "{source}");
            let leaves = (0..doc.tree().node_count())
                .map(NodeId::new)
                .map(|id| doc.tree().node(id).unwrap())
                .filter(|n| n.flags().is_terminal())
                .map(|n| (n.utf8_text().unwrap().to_string(), n.byte_range()))
                .collect::<Vec<_>>();
            assert_eq!(
                leaves,
                [(source[..1].to_string(), 0..1), ("!".into(), 1..2)]
            );
        }
        assert_ne!(
            nested::parse_document("c!").unwrap().outcome(),
            ParseOutcome::Complete
        );
    }
    #[test]
    fn test_optional_reference_keeps_its_empty_arm_in_either_order() {
        for source in ["!", "a!"] {
            for doc in [
                forward::parse_document(source).unwrap(),
                backward::parse_document(source).unwrap(),
            ] {
                assert_eq!(doc.outcome(), ParseOutcome::Complete, "{source}");
                assert_eq!(doc.tree().root().byte_range(), 0..source.len());
            }
        }
    }
    #[test]
    fn test_imported_literal_named_like_its_rule_preserves_the_choice() {
        use super::same_name_choice as language;
        assert_leaf(
            &language::parse_document("leaf").unwrap(),
            "leaf",
            language::BINDING,
            language::WRAPPER,
            language::START,
        );
        assert_other_choice(
            &language::parse_document("!").unwrap(),
            language::BINDING,
            language::WRAPPER,
            language::START,
        );
    }
    #[test]
    fn test_imported_literal_named_like_its_rule_rejects_an_invalid_suffix() {
        use super::same_name_sequence as language;
        let bad = language::parse_document("leafλ").unwrap();
        assert_ne!(bad.outcome(), ParseOutcome::Complete);
        assert_eq!(bad.diagnostics()[0].byte_span(), 4..6);
        assert_leaf(
            &language::parse_document("leaf").unwrap(),
            "leaf",
            language::BINDING,
            language::WRAPPER,
            language::START,
        );
    }
    #[test]
    fn test_imported_pattern_choice_preserves_direct_actual_token() {
        assert_leaf(
            &pattern_choice::parse_document(pattern_choice::SOURCE).unwrap(),
            pattern_choice::SOURCE,
            pattern_choice::BINDING,
            pattern_choice::WRAPPER,
            pattern_choice::START,
        );
        assert_other_choice(
            &pattern_choice::parse_document("!").unwrap(),
            pattern_choice::BINDING,
            pattern_choice::WRAPPER,
            pattern_choice::START,
        );
    }
    #[test]
    fn test_imported_pattern_sequence_preserves_direct_actual_token() {
        assert_leaf(
            &pattern_sequence::parse_document(pattern_sequence::SOURCE).unwrap(),
            pattern_sequence::SOURCE,
            pattern_sequence::BINDING,
            pattern_sequence::WRAPPER,
            pattern_sequence::START,
        );
    }
    #[test]
    fn test_imported_literal_choice_preserves_direct_actual_token() {
        assert_leaf(
            &literal_choice::parse_document(literal_choice::SOURCE).unwrap(),
            literal_choice::SOURCE,
            literal_choice::BINDING,
            literal_choice::WRAPPER,
            literal_choice::START,
        );
        assert_other_choice(
            &literal_choice::parse_document("!").unwrap(),
            literal_choice::BINDING,
            literal_choice::WRAPPER,
            literal_choice::START,
        );
    }
    #[test]
    fn test_imported_literal_sequence_preserves_direct_actual_token() {
        assert_leaf(
            &literal_sequence::parse_document(literal_sequence::SOURCE).unwrap(),
            literal_sequence::SOURCE,
            literal_sequence::BINDING,
            literal_sequence::WRAPPER,
            literal_sequence::START,
        );
    }
    fn assert_global_root(document: &AdzeDocument, start: u16, wrapper: u16) {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(
            document.tree().root().grammar_id().0,
            start,
            "native document root must preserve declared source identity: {document:?}"
        );
        assert!(
            (0..document.tree().node_count()).all(|index| document
                .tree()
                .node(NodeId::new(index))
                .unwrap()
                .grammar_id()
                .0
                != wrapper),
            "the original global no-semantic-intermediate oracle remains required"
        );
    }
    #[test]
    fn test_imported_pattern_choice_global_root_preserves_declared_start() {
        assert_global_root(
            &pattern_choice::parse_document(pattern_choice::SOURCE).unwrap(),
            pattern_choice::START,
            pattern_choice::WRAPPER,
        );
    }
    #[test]
    fn test_imported_literal_choice_global_root_preserves_declared_start() {
        assert_global_root(
            &literal_choice::parse_document(literal_choice::SOURCE).unwrap(),
            literal_choice::START,
            literal_choice::WRAPPER,
        );
    }
}

mod sparse_ambiguous {
    include!(concat!(env!("OUT_DIR"), "/sparse_ambiguous.rs"));
}

#[cfg(feature = "glr")]
mod branch_xy {
    include!(concat!(
        env!("OUT_DIR"),
        "/grammar_branch_xy/parser_branch_xy.rs"
    ));
}
#[cfg(feature = "glr")]
mod branch_yx {
    include!(concat!(
        env!("OUT_DIR"),
        "/grammar_branch_yx/parser_branch_yx.rs"
    ));
}

#[cfg(feature = "glr")]
mod rule_identity {
    use super::{branch_xy, branch_yx};
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze::document::{AdzeDocument, ParseOutcome};

    #[derive(Debug, PartialEq, Eq)]
    struct Atoms(
        Vec<(usize, usize, String, String)>,
        Vec<std::ops::Range<usize>>,
    );

    impl adze::Extract<Atoms> for Atoms {
        type LeafFn = ();
        fn extract(
            node: Option<&adze::pure_parser::ParsedNode>,
            _: &[u8],
            _: usize,
            _: Option<&()>,
        ) -> Self {
            let mut pending = vec![node.unwrap()];
            let mut out = Vec::new();
            let mut groups = Vec::new();
            while let Some(node) = pending.pop() {
                if node.kind() == "sum" && node.children.len() == 3 {
                    groups.push(node.start_byte()..node.end_byte());
                }
                if matches!(node.kind(), "letter_x" | "letter_y") {
                    out.push((
                        node.start_byte(),
                        node.end_byte(),
                        node.kind().into(),
                        node.field_name().unwrap_or_default().into(),
                    ));
                }
                pending.extend(node.children.iter().rev());
            }
            Self(out, groups)
        }
    }
    fn expected(input: &str) -> Atoms {
        Atoms(
            input
                .char_indices()
                .filter(|(_, c)| *c != '+')
                .map(|(i, c)| (i, i + 1, format!("letter_{c}"), format!("char_{c}")))
                .collect(),
            // The canonical smaller left child selects x + (y + x).
            (0..input.len().saturating_sub(1))
                .step_by(2)
                .map(|start| start..input.len())
                .collect(),
        )
    }
    #[test]
    fn test_legacy_documents_keep_the_alias_from_their_own_reduction() {
        for (mut raw, mut identity) in [
            (branch_xy::LANGUAGE, branch_xy::START_IDENTITY),
            (branch_yx::LANGUAGE, branch_yx::START_IDENTITY),
        ] {
            raw.lex_fn = None;
            let language = Box::leak(Box::new(raw));
            identity.language = language;
            let table = identity.decode_for(language).unwrap();
            assert_eq!(
                adze::__private::engine_dispatch_for_table(language, &table),
                EngineDispatch::LegacyGlrWithoutLexFn
            );
            // The no-lexer adapter reads the decoded token names.
            for (input, syntax, field, alias) in [
                ("letter_x", 99, "char_x", 17),
                ("letter_y", 150, "char_y", 48),
            ] {
                let doc = adze::__private::parse_document_with_identity(
                    input,
                    language,
                    Some(&identity),
                    "legacy",
                )
                .unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete, "{doc:?}");
                let value = doc.tree().root().child_by_field_name("value").unwrap();
                let leaf = value.child_by_field_name(field).unwrap();
                assert_eq!(leaf.grammar_id().0, syntax);
                assert_eq!(leaf.byte_range(), 0..input.len());
                assert_eq!(
                    leaf.identity().alias_symbol_id().map(|id| id.0),
                    Some(alias)
                );
            }
        }
    }

    #[test]
    fn test_streaming_typed_uses_selected_rule() {
        for identity in [&branch_xy::START_IDENTITY, &branch_yx::START_IDENTITY] {
            assert_eq!(
                engine_dispatch_for_language(identity.language),
                EngineDispatch::StreamingGlr
            );
            for input in ["x", "y", "x+y", "y+x+y", "x+y+x", "x"] {
                let direct = adze::__private::parse_with_identity::<Atoms>(
                    input,
                    identity.language,
                    Some(identity),
                )
                .unwrap();
                assert_eq!(direct, expected(input), "{input}");
            }
        }
    }

    #[test]
    fn test_streaming_document_uses_selected_rule() {
        type Parse = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;
        for (parse, identity) in [
            (
                branch_xy::parse_document as Parse,
                &branch_xy::START_IDENTITY,
            ),
            (branch_yx::parse_document, &branch_yx::START_IDENTITY),
        ] {
            let table = adze::decoder::decode_parse_table(identity.language);
            for input in ["x", "y", "x+y", "y+x+y", "x+y+x", "y"] {
                let doc = parse(input).unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete, "{input} {doc:?}");
                assert_eq!(!doc.ambiguities().is_empty(), input.len() == 5);
                let root = doc.tree().root();
                assert_eq!(root.grammar_id().0, 48);
                let expr = root.child_by_field_name("value").unwrap();
                // Independent public targets from the authored grammar.
                // Neither the alias nor a dense execution column is a
                // valid replacement for a syntax symbol here.
                for (owner, field, target, required) in [
                    (root.grammar_id(), "value", 17, true),
                    (expr.grammar_id(), "char_x", 99, false),
                    (expr.grammar_id(), "char_y", 150, false),
                    (expr.grammar_id(), "left", 17, false),
                    (expr.grammar_id(), "right", 17, false),
                ] {
                    let fact = doc
                        .language()
                        .checked_field_semantics(owner, field)
                        .unwrap()
                        .unwrap();
                    assert_eq!(fact.required, required, "{field}");
                    assert!(!fact.multiple, "{field}");
                    assert_eq!(
                        fact.target_kinds.iter().map(|id| id.0).collect::<Vec<_>>(),
                        [target],
                        "{field}"
                    );
                }
                assert_eq!(doc.validate_fields(), Ok(()));
                assert_eq!(doc.validate_fields_strict_at(root.node_id()), Ok(()));
                if input.len() == 5 {
                    let [summary] = doc.ambiguities() else {
                        panic!("one ambiguity expected")
                    };
                    assert_eq!(summary.span, 0..5);
                    assert_eq!(summary.selected, Some(0));
                    assert_eq!(summary.alternatives.len(), 2);
                    for alternative in &summary.alternatives {
                        assert_eq!(
                            table.index_to_symbol[usize::from(alternative.root_symbol.0)].0,
                            48
                        );
                        assert_eq!(alternative.node_count, 11);
                        assert_eq!(alternative.span, 0..5);
                    }
                }
                let mut pending = vec![expr];
                let mut seen = Vec::new();
                let mut groups = Vec::new();
                while let Some(node) = pending.pop() {
                    assert_eq!(node.grammar_id().0, 17);
                    assert_eq!(doc.validate_fields_strict_at(node.node_id()), Ok(()));
                    if node.child_count() == 3 {
                        groups.push(node.byte_range());
                        pending.push(node.child_by_field_name("right").unwrap());
                        pending.push(node.child_by_field_name("left").unwrap());
                        continue;
                    }
                    assert_eq!(node.child_count(), 1);
                    let leaf = node.child(0).unwrap();
                    let (id, name, alias, label) = match leaf.utf8_text().unwrap() {
                        "x" => (99, "letter_x", 17, "char_x"),
                        "y" => (150, "letter_y", 48, "char_y"),
                        other => panic!("wrong terminal {other}"),
                    };
                    assert_eq!(leaf.grammar_id().0, id);
                    assert_eq!(leaf.grammar_name(), Some(name));
                    assert_eq!(leaf.field_name(), Some(label), "{input}");
                    assert_eq!(
                        leaf.identity().alias_symbol_id().map(|s| s.0),
                        Some(alias),
                        "{input}"
                    );
                    seen.push((
                        leaf.byte_range().start,
                        leaf.byte_range().end,
                        name.to_owned(),
                        label.to_owned(),
                    ));
                }
                assert_eq!(Atoms(seen, groups), expected(input));
                assert_eq!(doc.ast::<Atoms>().unwrap(), expected(input));
                assert_eq!(
                    doc.ast_from_node::<Atoms>(root.node_id()).unwrap().value(),
                    &expected(input)
                );
                let bad = parse(&format!("{input}λ")).unwrap();
                assert_ne!(bad.outcome(), ParseOutcome::Complete);
                assert_eq!(
                    bad.diagnostics()[0].byte_span(),
                    input.len()..input.len() + 2
                );
            }
        }
    }
}

mod sparse {
    include!(concat!(env!("OUT_DIR"), "/sparse.rs"));
}

#[adze::grammar("checked_number")]
mod number {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Number {
        #[adze::leaf(pattern = "[0-9]+", transform = |s| s.parse::<u32>().unwrap())]
        pub value: u32,
    }
}

#[adze::grammar("checked_else")]
mod conditional {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Statement {
        IfThen(
            #[adze::leaf(text = "if")] (),
            Box<Expr>,
            #[adze::leaf(text = "then")] (),
            Box<Statement>,
        ),
        IfThenElse(
            #[adze::leaf(text = "if")] (),
            Box<Expr>,
            #[adze::leaf(text = "then")] (),
            Box<Statement>,
            #[adze::leaf(text = "else")] (),
            Box<Statement>,
        ),
        Other(#[adze::leaf(text = "other")] ()),
    }
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Var(#[adze::leaf(pattern = "[a-z]+")] String),
    }
    #[adze::extra]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

#[cfg(test)]
mod checked {
    use super::*;
    use adze::errors::ParseErrorReason;
    use adze::generated_identity::{NativeIdentityError as E, NativeLanguageIdentityV1};
    fn identity_failure(identity: Option<&NativeLanguageIdentityV1>) -> E {
        let errors = adze::__private::parse_document_with_identity(
            "x",
            &sparse::LANGUAGE,
            identity,
            "sparse_entry",
        )
        .unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!((errors[0].start, errors[0].end), (0, 0));
        let typed_errors = adze::__private::parse_with_identity::<number::Number>(
            "x",
            &sparse::LANGUAGE,
            identity,
        )
        .unwrap_err();
        assert_eq!(typed_errors.len(), 1);
        match (&errors[0].reason, &typed_errors[0].reason) {
            (
                ParseErrorReason::InvalidLanguageIdentity(error),
                ParseErrorReason::InvalidLanguageIdentity(typed_error),
            ) => {
                assert_eq!(error, typed_error);
                error.clone()
            }
            other => panic!("wrong initialization errors: {other:?}"),
        }
    }
    #[test]
    fn test_sparse_renamed_entry_uses_explicit_identity() {
        let identity = &sparse::START_IDENTITY;
        assert_eq!((identity.analysis_start, identity.document_start), (17, 17));
        assert!(identity.public_symbols.contains(&150));
        let table = identity.decode_for(&sparse::LANGUAGE).unwrap();
        assert_eq!(table.start_symbol.0, 17);
        assert_eq!(table.grammar.explicit_start_symbol().unwrap().0, 17);
        assert!(table.grammar.rules.contains_key(&table.start_symbol));
        assert_eq!(
            adze::__private::engine_dispatch_for_table(&sparse::LANGUAGE, &table),
            adze::__private::EngineDispatch::DeterministicLr
        );
        let doc = sparse::parse_document("x").unwrap();
        assert!(doc.diagnostics().is_empty());
        assert_eq!(doc.tree().root().grammar_id().0, 17);
        assert_eq!(doc.tree().root().kind().unwrap().name(), "renamed_entry");
        assert_eq!(doc.tree().root().byte_range(), 0..1);
        assert_eq!(doc.tree().root().child(0).unwrap().grammar_id().0, 99);
    }
    #[test]
    fn test_checked_identity_rejects_unavailable_version_and_foreign_pairing() {
        assert_eq!(identity_failure(None), E::Unavailable);
        let mut identity = sparse::START_IDENTITY;
        identity.version = 2;
        assert_eq!(identity_failure(Some(&identity)), E::UnsupportedVersion(2));
        identity = sparse::START_IDENTITY;
        identity.language = &pattern_choice::LANGUAGE;
        assert_eq!(identity_failure(Some(&identity)), E::LanguageMismatch);
        // Equal native bytes and equal names still do not identify one allocation.
        identity.language = Box::leak(Box::new(sparse::LANGUAGE));
        assert_eq!(identity_failure(Some(&identity)), E::LanguageMismatch);
    }
    #[test]
    fn test_checked_identity_rejects_unknown_terminal_and_stale_map() {
        let mut identity = sparse::START_IDENTITY;
        identity.analysis_start = 65535;
        assert_eq!(
            identity_failure(Some(&identity)),
            E::InvalidStart {
                role: "analysis",
                symbol: 65535
            }
        );
        identity = sparse::START_IDENTITY;
        identity.document_start = 99;
        assert_eq!(
            identity_failure(Some(&identity)),
            E::InvalidStart {
                role: "document",
                symbol: 99
            }
        );
        identity = sparse::START_IDENTITY;
        identity.public_symbols = &[0, 99, 150, 17, 2];
        assert_eq!(identity_failure(Some(&identity)), E::InvalidPublicMap);
        identity.public_symbols = &[0, 99, 99, 2, 17];
        assert_eq!(identity_failure(Some(&identity)), E::InvalidPublicMap);
        let mut duplicate_native = sparse::LANGUAGE;
        duplicate_native.public_symbol_map = identity.public_symbols.as_ptr();
        let duplicate_native = Box::leak(Box::new(duplicate_native));
        identity.language = duplicate_native;
        assert_eq!(
            identity.validate_for(duplicate_native),
            Err(E::InvalidPublicMap)
        );
    }
    #[test]
    fn test_generated_lr_typed_and_document_roles_are_distinct() {
        assert_eq!(number::parse("17").unwrap(), number::Number { value: 17 });
        let identity = &number::START_IDENTITY;
        assert_ne!(identity.analysis_start, identity.document_start);
        let doc = number::parse_document("17").unwrap();
        assert!(doc.diagnostics().is_empty());
        assert_eq!(doc.tree().root().grammar_id().0, identity.document_start);
        assert_eq!(doc.tree().root().kind().unwrap().name(), "source_file");
        assert_eq!(doc.tree().root().byte_range(), 0..2);
        assert_eq!(
            doc.ast::<number::Number>().unwrap(),
            number::Number { value: 17 }
        );
    }
    #[test]
    fn test_raw_helpers_remain_callable_without_canonical_identity_claim() {
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(&sparse::LANGUAGE).unwrap();
        let parsed = parser.parse_string("x");
        assert!(parsed.errors.is_empty());
        let raw_root = parsed.root.unwrap();
        assert_eq!(
            sparse::START_IDENTITY.public_symbols[raw_root.symbol as usize],
            17
        );
        assert_eq!(
            adze::__private::parse::<number::Number>("17", number::language).unwrap(),
            number::Number { value: 17 }
        );
        let _legacy_table = adze::decoder::decode_parse_table(&sparse::LANGUAGE);
        let _legacy_document =
            adze::__private::parse_document("x", || &sparse::LANGUAGE, "legacy").unwrap();
        // These old signatures are callable; no canonical start is inferred by this oracle.
    }
    #[cfg(feature = "glr")]
    #[test]
    fn test_generated_conflicted_route_retains_nearest_else_and_document_owner() {
        use conditional::{Expr, Statement as S};
        let source = "if a then if b then other else other";
        let identity = &conditional::START_IDENTITY;
        let table = identity.decode_for(&conditional::LANGUAGE).unwrap();
        assert_eq!(
            adze::__private::engine_dispatch_for_table(&conditional::LANGUAGE, &table),
            adze::__private::EngineDispatch::StreamingGlr
        );
        let expected = S::IfThen(
            (),
            Box::new(Expr::Var("a".into())),
            (),
            Box::new(S::IfThenElse(
                (),
                Box::new(Expr::Var("b".into())),
                (),
                Box::new(S::Other(())),
                (),
                Box::new(S::Other(())),
            )),
        );
        assert_eq!(conditional::parse(source).unwrap(), expected);
        let doc = conditional::parse_document(source).unwrap();
        assert!(doc.diagnostics().is_empty());
        assert!(!doc.ambiguities().is_empty());
        assert_eq!(doc.tree().root().grammar_id().0, identity.document_start);
        assert_eq!(doc.tree().root().kind().unwrap().name(), "source_file");
        assert_eq!(doc.tree().root().byte_range(), 0..source.len());
        assert_eq!(doc.ast::<S>().unwrap(), expected);
    }
    #[cfg(feature = "glr")]
    #[test]
    fn test_execution_view_keeps_rules_and_grammar_in_one_namespace() {
        let public = sparse::START_IDENTITY
            .decode_for(&sparse::LANGUAGE)
            .unwrap();
        let execution = adze::glr_streaming_runtime::prepare_streaming_parse_table(
            &sparse::LANGUAGE,
            public.clone(),
        );
        let raw_start = public.symbol_to_index[&public.start_symbol] as u16;
        assert_eq!(execution.start_symbol.0, raw_start);
        assert_eq!(
            execution.grammar.explicit_start_symbol().unwrap().0,
            raw_start
        );
        assert_eq!(
            execution.grammar.document_start_symbol.unwrap().0,
            raw_start
        );
        // This view promises the execution namespace, not a repair of the
        // legacy decoder's separate token-role classification.
        assert!(
            execution
                .grammar
                .tokens
                .keys()
                .all(|id| usize::from(id.0) < execution.symbol_count)
        );
        let public_token = *public.index_to_symbol.iter().find(|id| id.0 == 99).unwrap();
        let token_column = execution.index_to_symbol[public.symbol_to_index[&public_token]];
        assert!(execution.grammar.tokens.contains_key(&token_column));
        assert!(!execution.grammar.tokens.contains_key(&public_token));
        for (decoded, syntax) in execution.grammar.all_rules().zip(&execution.rules) {
            assert_eq!(decoded.lhs, syntax.lhs);
        }
        assert_eq!(public.grammar.explicit_start_symbol().unwrap().0, 17);
        assert!(public.grammar.tokens.keys().any(|id| id.0 == 99));
    }
    #[cfg(feature = "glr")]
    #[test]
    fn test_nonidentity_no_lex_native_route_keeps_execution_tokens_dense() {
        let mut raw = sparse_ambiguous::LANGUAGE;
        raw.lex_fn = None;
        let language = Box::leak(Box::new(raw));
        let mut identity = sparse_ambiguous::START_IDENTITY;
        identity.language = language;
        let table = identity.decode_for(language).unwrap();
        assert_eq!(
            adze::__private::engine_dispatch_for_table(language, &table),
            adze::__private::EngineDispatch::LegacyGlrWithoutLexFn
        );
        let doc = adze::__private::parse_document_with_identity(
            "x",
            language,
            Some(&identity),
            "sparse_ambiguous",
        )
        .unwrap();
        assert_eq!(
            doc.outcome(),
            adze::document::ParseOutcome::Complete,
            "{doc:?}"
        );
        assert!(doc.diagnostics().is_empty());
        assert_eq!(doc.tree().root().grammar_id().0, 17);
        assert_eq!(doc.tree().root().byte_range(), 0..1);
        let leaf = doc.tree().root().child(0).unwrap();
        assert_eq!(leaf.grammar_id().0, 99);
        assert_eq!(leaf.utf8_text().unwrap(), "x");
        assert!(leaf.flags().is_terminal());

        // The helper is a valid LHS but the table accepts renamed_entry.
        // A contradictory sidecar must never select a value or a document.
        identity.analysis_start = 2;
        assert!(identity.validate_for(language).is_ok());
        let direct =
            adze::__private::parse_with_identity::<number::Number>("x", language, Some(&identity))
                .unwrap_err();
        let retained = adze::__private::parse_document_with_identity(
            "x",
            language,
            Some(&identity),
            "sparse_ambiguous",
        )
        .unwrap_err();
        for errors in [direct, retained] {
            let [error] = errors.as_slice() else {
                panic!("one error expected")
            };
            assert!(
                matches!(&error.reason, ParseErrorReason::GlrRuntimeFailure(reason)
                if reason.contains("start")),
                "{error:?}"
            );
        }
    }
    #[cfg(feature = "glr")]
    #[test]
    fn test_checked_glr_bad_prefix_and_mid_input_have_exact_native_diagnostics_then_clean() {
        for (source, start) in [("$ if a then other", 0), ("if a then $ other", 10)] {
            let errors = conditional::parse(source).unwrap_err();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert_eq!((errors[0].start, errors[0].end), (start, start + 1));
            assert_eq!(errors[0].expected, vec!["if", "other"]);
            assert!(
                matches!(&errors[0].reason,ParseErrorReason::UnexpectedToken(message) if message.starts_with('$')),
                "{errors:?}"
            );
            let doc = conditional::parse_document(source).unwrap();
            assert_eq!(doc.diagnostics().len(), 1, "{doc:?}");
            let diagnostic = &doc.diagnostics()[0];
            assert_eq!(
                (diagnostic.start_byte, diagnostic.end_byte),
                (start, start + 1)
            );
            assert_eq!(diagnostic.expected, vec!["if", "other"]);
            assert_eq!(diagnostic.found.as_deref(), Some("$"));
            assert_eq!(
                doc.tree().root().grammar_id().0,
                conditional::START_IDENTITY.document_start
            );
        }
        use conditional::{Expr, Statement as S};
        let expected = S::IfThen(
            (),
            Box::new(Expr::Var("a".into())),
            (),
            Box::new(S::Other(())),
        );
        assert_eq!(conditional::parse("if a then other").unwrap(), expected);
        assert!(
            conditional::parse_document("if a then other")
                .unwrap()
                .diagnostics()
                .is_empty()
        );
    }
}
