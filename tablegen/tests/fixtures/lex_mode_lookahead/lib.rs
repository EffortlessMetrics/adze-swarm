const GRAMMAR_NAME: &str = "mode_lookahead";
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
mod external {
    const GRAMMAR_NAME: &str = "shell";
    include!(concat!(env!("OUT_DIR"), "/external.rs"));
}
mod boundary {
    const GRAMMAR_NAME: &str = "boundary";
    include!(concat!(env!("OUT_DIR"), "/boundary.rs"));
}
#[cfg(test)]
mod tests {
    mod fixture {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/grammar.rs"));
    }
    use adze::document::ParseOutcome;
    use adze::glr_streaming_internal_lexer::{
        lex_generated_internal_at, make_generated_internal_streaming_lexer,
    };
    use adze_glr_core::{
        Action, Driver, FirstFollowSets, LexMode, ParseTable, build_lr1_automaton,
    };
    use adze_ir::SymbolId;

    #[test]
    fn external_lookahead_enables_a_reduction_before_the_shift() {
        use adze::lex::TsLexer;
        use core::ffi::c_void;
        unsafe extern "C" fn scan(_: *mut c_void, ptr: *mut c_void, valid: *const bool) -> bool {
            let lexer = ptr.cast::<TsLexer>();
            // SAFETY: two scanner slots, one-based flag array, and a live
            // lexer borrowed from the parser for this call.
            unsafe {
                if *valid.add(1) || !*valid.add(2) || ((*lexer).lookahead)(lexer) != u32::from(b'!')
                {
                    return false;
                }
                ((*lexer).advance)(lexer, false);
                ((*lexer).mark_end)(lexer);
                (*lexer).result_symbol = 2;
            }
            true
        }
        let generated = &super::boundary::LANGUAGE;
        let table = super::boundary::START_IDENTITY
            .decode_for(generated)
            .unwrap();
        assert_eq!(generated.external_token_count, 2);
        let [unused, end] = table.grammar.externals.as_slice() else {
            panic!("scanner slots")
        };
        assert_eq!((unused.name.as_str(), end.name.as_str()), ("unused", "end"));
        let column = |id| u16::try_from(table.symbol_to_index[&id]).unwrap();
        let mut language = *generated;
        language.external_scanner.symbol_map = Box::leak(Box::new([
            0,
            column(unused.symbol_id),
            column(end.symbol_id),
        ]))
        .as_ptr();
        language.external_scanner.scan = Some(scan);
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(Box::leak(Box::new(language))).unwrap();
        for input in ["a!", "a", "!a", "a!!", "a?", "a!"] {
            let parsed = parser.parse_string(input);
            if input != "a!" {
                assert!(!parsed.errors.is_empty(), "accepted {input:?}");
                continue;
            }
            assert!(parsed.errors.is_empty(), "{input:?} {:?}", parsed.errors);
            let root = parsed.root.unwrap();
            let [prefix, last] = root.children() else {
                panic!("expected both children")
            };
            assert_eq!((prefix.start_byte(), prefix.end_byte()), (0, 1));
            assert_eq!(
                (last.symbol(), last.start_byte(), last.end_byte()),
                (column(end.symbol_id), 1, 2)
            );
        }
        let mut reductions = 0;
        for (state, row) in table.action_table.iter().enumerate() {
            if matches!(
                row[usize::from(column(end.symbol_id))].as_slice(),
                [Action::Reduce(_)]
            ) {
                assert_eq!(table.external_scanner_states[state], [false, true]);
                assert_eq!(table.lex_modes[state].external_lex_state, 2);
                reductions += 1;
            }
        }
        assert_eq!(reductions, 1);
    }

    #[test]
    fn native_external_first_grammar_keeps_distinct_columns_and_masks() {
        let language = &super::external::LANGUAGE;
        let table = super::external::START_IDENTITY
            .decode_for(language)
            .unwrap();
        assert_eq!(language.external_token_count, 2);
        let [body, template] = table.grammar.externals.as_slice() else {
            panic!("expected both scanner symbols")
        };
        assert_eq!(
            (body.name.as_str(), template.name.as_str()),
            ("HEREDOC_BODY", "TEMPLATE_STRING")
        );
        assert_eq!(
            (body.symbol_id, template.symbol_id),
            (SymbolId(100), SymbolId(101))
        );
        assert_eq!(
            [body.symbol_id, template.symbol_id].map(|id| table.symbol_to_index[&id]),
            [1, 2]
        );
        assert_eq!(table.start_symbol, SymbolId(5));
        let root = &table.symbol_metadata[table.symbol_to_index[&table.start_symbol]];
        assert_eq!(root.name, "document");
        assert_eq!(root.symbol_id, table.start_symbol);
        let initial = table.initial_state;
        let [Action::Shift(after_body)] = table.actions(initial, body.symbol_id) else {
            panic!("missing body shift")
        };
        let [Action::Shift(after_both)] = table.actions(*after_body, template.symbol_id) else {
            panic!("missing template shift")
        };
        assert_eq!(
            table.external_scanner_states[usize::from(initial.0)],
            [true, false]
        );
        assert_eq!(
            table.external_scanner_states[usize::from(after_body.0)],
            [false, true]
        );
        assert_eq!(
            table.external_scanner_states[usize::from(after_both.0)],
            [false, false]
        );
        assert_eq!(table.lex_mode(initial).external_lex_state, 1);
        assert_eq!(table.lex_mode(*after_body).external_lex_state, 2);
        assert_eq!(table.lex_mode(*after_both).external_lex_state, 0);
        // Supply exact tokens. This witness exercises the generated table
        // and driver without claiming a scanner implementation.
        let tokens = [
            (u32::from(body.symbol_id.0), 0, 3),
            (u32::from(template.symbol_id.0), 3, 5),
        ];
        let forest = Driver::new(&table).parse_tokens(tokens).unwrap();
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("expected exactly one document")
        };
        let fact = |id| {
            let span = view.span(id);
            let meta = view.error_meta(id);
            assert!(!meta.missing && !meta.is_error);
            assert_eq!(meta.cost, 0);
            (view.kind(id), span.start, span.end)
        };
        assert_eq!(fact(*root), (u32::from(table.start_symbol.0), 0, 5));
        let children = view.best_children(*root);
        assert_eq!(children.len(), tokens.len());
        for (&id, expected) in children.iter().zip(tokens) {
            assert_eq!(fact(id), expected);
            assert!(view.best_children(id).is_empty());
        }
    }

    fn table() -> ParseTable {
        let grammar = fixture::grammar();
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        build_lr1_automaton(&grammar, &sets)
            .unwrap()
            .normalize_eof_to_zero()
            .with_detected_goto_indexing()
    }
    fn states(table: &ParseTable) -> (usize, usize) {
        let number = table.symbol_to_index[&SymbolId(2)];
        let word = table.symbol_to_index[&SymbolId(1)];
        assert!(
            word < number,
            "overlapping word must win erroneous cross-state tie"
        );
        let a = table
            .action_table
            .iter()
            .position(|row| {
                row[number]
                    .iter()
                    .any(|action| matches!(action, Action::Shift(_)))
                    && row[word]
                        .iter()
                        .all(|action| matches!(action, Action::Error))
            })
            .unwrap();
        let b = table
            .action_table
            .iter()
            .position(|row| {
                row[number]
                    .iter()
                    .any(|action| matches!(action, Action::Shift(_)))
                    && row[word]
                        .iter()
                        .any(|action| matches!(action, Action::Reduce(_)))
            })
            .unwrap();
        (a, b)
    }
    fn assert_native(source: &str, leaf: &str, range: std::ops::Range<usize>) {
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(&super::LANGUAGE).unwrap();
        let parsed = parser.parse_string(source);
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let root = parsed.root.unwrap();
        assert_eq!(root.start_byte()..root.end_byte(), 0..source.len());
        let mut pending = vec![&root];
        let mut leaves = Vec::new();
        while let Some(node) = pending.pop() {
            if node.kind() == leaf {
                leaves.push(node.start_byte()..node.end_byte());
            }
            pending.extend(node.children());
        }
        assert_eq!(leaves, vec![range.clone()]);
        let document = super::parse_document(source).unwrap();
        assert_eq!(
            document.outcome(),
            ParseOutcome::Complete,
            "{:?}",
            document.diagnostics()
        );
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.tree().root().byte_range(), 0..source.len());
        let leaves: Vec<_> = (0..document.tree().node_count())
            .map(|i| {
                document
                    .tree()
                    .node(adze::document::NodeId::new(i))
                    .unwrap()
            })
            .filter(|node| node.kind_name() == Some(leaf))
            .map(|node| (node.byte_range(), node.utf8_text().unwrap().to_owned()))
            .collect();
        assert_eq!(leaves, vec![(range.clone(), source[range].to_owned())]);
    }
    #[test]
    fn test_canonical_and_abi_modes_separate_distinct_usable_lookahead() {
        let table = table();
        let (a, b) = states(&table);
        assert_ne!(
            table.lex_modes[a].lex_state, table.lex_modes[b].lex_state,
            "identical shifts cannot merge different reduction lookahead"
        );
        assert_eq!(super::LANGUAGE.state_count as usize, table.state_count);
        let modes =
            unsafe { std::slice::from_raw_parts(super::LANGUAGE.lex_modes, table.state_count) };
        for (state, mode) in table.lex_modes.iter().enumerate() {
            assert_eq!(
                (modes[state].lex_state, modes[state].external_lex_state),
                (mode.lex_state, mode.external_lex_state),
                "ABI and streaming state {state} mode must agree"
            );
        }
    }
    #[test]
    fn test_emitted_mode_does_not_leak_overlapping_reduction_token() {
        let table = table();
        let (a, b) = states(&table);
        let number = table.symbol_to_index[&SymbolId(2)] as u32;
        let word = table.symbol_to_index[&SymbolId(1)] as u32;
        let a_token = lex_generated_internal_at(&super::LANGUAGE, "12", 0, table.lex_modes[a])
            .unwrap()
            .unwrap();
        assert_eq!((a_token.kind, a_token.start, a_token.end), (number, 0, 2));
        let b_token = lex_generated_internal_at(&super::LANGUAGE, "12", 0, table.lex_modes[b])
            .unwrap()
            .unwrap();
        assert_eq!((b_token.kind, b_token.start, b_token.end), (word, 0, 2));
        assert!(lex_generated_internal_at(&super::LANGUAGE, "foo", 0, table.lex_modes[a]).is_err());
    }
    #[test]
    fn test_native_and_document_overlap_keep_numeric_shift_value() {
        assert_native("a12", "number", 1..3);
        assert_native("b12", "word", 1..3);
    }
    #[test]
    fn test_reduction_only_word_lookahead_remains_usable() {
        assert_native("bfoo", "word", 1..4);
    }
    #[test]
    fn test_streaming_driver_executes_generated_abi_modes() {
        let table = table();
        for source in ["a12", "b12", "bfoo"] {
            let (lexer, _) = make_generated_internal_streaming_lexer(&super::LANGUAGE);
            let result = Driver::new(&table).parse_streaming(
                source,
                lexer,
                None::<
                    fn(&str, usize, &[bool], LexMode) -> Option<adze_glr_core::ts_lexer::NextToken>,
                >,
            );
            assert!(
                result.is_ok(),
                "actual streaming mode parse {source}: {:?}",
                result.as_ref().err()
            );
        }
    }
}
