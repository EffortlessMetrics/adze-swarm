// Generated language metadata is also read by the fixed-token bridge.
// Neither a suggestive spelling nor a whitespace regex grants permission
// to discard a required or otherwise unaccepted terminal.
#[test]
fn test_only_declared_extras_can_disappear() {
    for (mut id, name) in [
        (fork_list::START_IDENTITY, "fork_list"),
        (fork_wrapped::START_IDENTITY, "fork_wrapped"),
    ] {
        let original = id.language;
        let grammar = adze::decoder::decode_grammar(original);
        for (terminal, extra) in [
            ("t", true),
            ("notwhitespace", false),
            ("ordinary_space", false),
            ("mustWhitespace", false),
        ] {
            let (&symbol, _) = grammar
                .tokens
                .iter()
                .find(|(_, tok)| tok.name == terminal)
                .unwrap();
            assert_eq!(
                grammar.extras.contains(&symbol),
                extra,
                "{name}: {terminal}"
            );
        }
        let mut fixed = *original;
        fixed.lex_fn = None;
        let fixed = Box::leak(Box::new(fixed));
        for language in [original, fixed] {
            id.language = language;
            for (source, start) in [("xnotwhitespace", 1), ("notwhitespacex", 0)] {
                // Streaming has no eligible token in this mode, so the error
                // covers the text up to the declared extra `t`. The fixed
                // lexer supplies the whole unexpected literal to the driver.
                let end = start
                    + if language.lex_fn.is_some() {
                        "no".len()
                    } else {
                        "notwhitespace".len()
                    };
                let doc = parse_document_with_identity(source, language, Some(&id), name).unwrap();
                // The streaming parser leaves the text out and reports it. The
                // fixed-token route has no repairs.
                let outcome = if language.lex_fn.is_some() {
                    adze::document::ParseOutcome::Recovered
                } else {
                    adze::document::ParseOutcome::Failed
                };
                assert_eq!(
                    doc.outcome(),
                    outcome,
                    "{name} {source:?} fixed={}",
                    language.lex_fn.is_none()
                );
                assert_eq!(doc.diagnostics()[0].byte_span(), start..end);
                for errors in [
                    doc.ast::<RootSpan>().unwrap_err(),
                    parse_with_identity::<RootSpan>(source, language, Some(&id)).unwrap_err(),
                ] {
                    assert_eq!(errors[0].byte_span(), start..end);
                }
            }
            if name == "fork_wrapped" {
                let source = "xmustWhitespaceqq";
                let doc = parse_document_with_identity(source, language, Some(&id), name).unwrap();
                assert_eq!(
                    doc.outcome(),
                    adze::document::ParseOutcome::Complete,
                    "{doc:?}"
                );
                let root = doc.tree().root();
                assert_eq!(root.child(1).unwrap().byte_range(), 1..15);
                assert_eq!(root.byte_range(), 0..source.len());
                assert_eq!(doc.ast::<RootSpan>().unwrap().0, 0..source.len());
                assert_eq!(
                    parse_with_identity::<RootSpan>(source, language, Some(&id))
                        .unwrap()
                        .0,
                    0..source.len()
                );
            }
        }
    }
}
