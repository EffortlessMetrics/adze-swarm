//! Language mode must report what the parser actually did: a tree for the text
//! it was given, repairs that are visible on the nodes, and an enforced timeout.

use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token as IrToken, TokenPattern};
use adze_runtime::language::SymbolMetadata;
use adze_runtime::test_helpers::{linear_token_language, stub_language};
use adze_runtime::{Language, ParseErrorKind, Parser, Token, Tree};
use std::time::Duration;

fn parse(language: Language, input: &str) -> Tree {
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    parser.parse_utf8(input, None).unwrap()
}

/// `list -> 'a' | list 'a'`, so that an input can have any length.
fn list_language(
    tokenizer: impl Fn(&[u8]) -> Box<dyn Iterator<Item = Token> + '_> + 'static,
) -> Language {
    let mut grammar = Grammar::new("list".to_string());
    let a = SymbolId(1);
    let list = SymbolId(2);
    grammar.tokens.insert(
        a,
        IrToken {
            name: "a".into(),
            pattern: TokenPattern::String("a".into()),
            fragile: false,
        },
    );
    grammar.rule_names.insert(list, "list".into());
    let rule = |rhs, id| Rule {
        lhs: list,
        rhs,
        precedence: None,
        associativity: None,
        production_id: ProductionId(id),
        fields: vec![],
    };
    grammar.rules.insert(
        list,
        vec![
            rule(vec![Symbol::Terminal(a)], 0),
            rule(vec![Symbol::NonTerminal(list), Symbol::Terminal(a)], 1),
        ],
    );
    let table = build_lr1_automaton(&grammar, &FirstFollowSets::compute(&grammar).unwrap())
        .unwrap()
        .normalize_eof_to_zero();
    let visible = |is_terminal, is_visible| SymbolMetadata {
        is_terminal,
        is_visible,
        is_supertype: false,
    };
    Language::builder()
        .parse_table(Box::leak(Box::new(table)))
        .symbol_names(vec!["EOF".into(), "a".into(), "list".into()])
        .symbol_metadata(vec![
            visible(true, false),
            visible(true, false),
            visible(false, true),
        ])
        .tokenizer(tokenizer)
        .build()
        .unwrap()
}

fn tokens(input: &[u8]) -> impl Iterator<Item = Token> + '_ {
    let end = input.len() as u32;
    (0..end)
        .map(|start| Token {
            kind: 1,
            start,
            end: start + 1,
        })
        .chain(std::iter::once(Token {
            kind: 0,
            start: end,
            end,
        }))
}

#[test]
fn test_clean_parse_has_no_error_flags() {
    let tree = parse(linear_token_language("ab", &["a", "b"]), "ab");
    let root = tree.root_node();
    assert!(!root.has_error());
    assert!((0..root.child_count()).all(|i| !root.child(i).unwrap().is_missing()));
}

#[test]
fn test_inserted_token_is_missing_and_marks_its_ancestors() {
    let tree = parse(linear_token_language("ab", &["a", "b"]), "a");
    let root = tree.root_node();
    let inserted = root.child(1).unwrap();
    assert_eq!((inserted.kind(), inserted.byte_range()), ("b", 1..1));
    assert!(inserted.is_missing());
    assert!(!inserted.is_error());
    assert!(!root.child(0).unwrap().is_missing());
    assert!(!root.is_missing());
    assert!(root.has_error(), "the root must show that it was repaired");
}

#[test]
fn test_hidden_symbols_are_not_named() {
    let tree = parse(list_language(|input| Box::new(tokens(input))), "aa");
    let root = tree.root_node();
    assert!(root.is_named());
    assert_eq!((root.child_count(), root.named_child_count()), (2, 1));
    assert_eq!(root.named_child(0).unwrap().kind(), "list");
    assert!(root.named_child(1).is_none());
    assert!(!root.child(1).unwrap().is_named());
}

#[test]
fn test_timeout_stops_a_slow_tokenizer() {
    let mut parser = Parser::new();
    let slow = list_language(|input| {
        Box::new(tokens(input).inspect(|_| std::thread::sleep(Duration::from_millis(5))))
    });
    parser.set_language(slow).unwrap();
    parser.set_timeout(Duration::from_millis(20));
    let started = std::time::Instant::now();
    let error = parser.parse("a".repeat(2_000), None).unwrap_err();
    assert!(matches!(error.kind, ParseErrorKind::Timeout), "{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the full parse needs 10 s, so the timeout did not stop it"
    );
}

#[test]
fn test_timeout_that_expires_after_the_last_token_is_reported() {
    // `parse` stops the clock after the driver has taken the end of input: the
    // tokenizer is dropped only once the driver has returned.
    struct SlowDrop;
    impl Drop for SlowDrop {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    let mut parser = Parser::new();
    let slow = list_language(|input| {
        let guard = SlowDrop;
        Box::new(tokens(input).inspect(move |_| {
            let _ = &guard;
        }))
    });
    parser.set_language(slow).unwrap();
    parser.set_timeout(Duration::from_millis(200));
    let error = parser.parse("a", None).unwrap_err();
    assert!(matches!(error.kind, ParseErrorKind::Timeout), "{error:?}");
}

#[test]
fn test_generous_timeout_does_not_change_the_result() {
    let mut parser = Parser::new();
    parser
        .set_language(list_language(|input| Box::new(tokens(input))))
        .unwrap();
    parser.set_timeout(Duration::from_secs(600));
    let tree = parser.parse("aaa", None).unwrap();
    assert_eq!(tree.root_node().byte_range(), 0..3);
}

#[test]
fn test_empty_parse_table_is_an_error_and_not_a_panic() {
    let mut parser = Parser::new();
    parser.set_language(stub_language()).unwrap();
    let error = parser.parse("a", None).unwrap_err();
    assert!(error.to_string().contains("end of input"), "{error}");
}

#[test]
fn test_active_backend_is_the_glr_engine() {
    assert_eq!(
        adze_runtime::current_backend_for(true),
        Some(adze_runtime::ParserBackend::GLR)
    );
}

#[cfg(feature = "external_scanners")]
#[test]
fn test_language_with_external_scanner_is_refused() {
    use adze_runtime::{ExternalScanner, ScanResult};

    struct Never;
    impl ExternalScanner for Never {
        fn init(&mut self) {}
        fn scan(&mut self, _: &[bool], _: &[u8]) -> Option<ScanResult> {
            None
        }
        fn serialize(&self) -> Vec<u8> {
            Vec::new()
        }
        fn deserialize(&mut self, _: &[u8]) {}
    }

    let mut language = list_language(|input| Box::new(tokens(input)));
    language.external_scanner = Some(Box::new(Never));
    let error = Parser::new().set_language(language).unwrap_err();
    assert!(error.to_string().contains("external scanner"), "{error}");
}

#[cfg(feature = "incremental_glr")]
mod incremental {
    use super::*;
    use adze_runtime::{InputEdit, Point};

    #[test]
    fn test_reparse_after_edit_ignores_the_shifted_tree() {
        let mut parser = Parser::new();
        parser
            .set_language(linear_token_language("ab", &["a", "b"]))
            .unwrap();
        let mut old = parser.parse_utf8("ab", None).unwrap();
        old.edit(&InputEdit {
            start_byte: 0,
            old_end_byte: 0,
            new_end_byte: 5,
            start_position: Point::new(0, 0),
            old_end_position: Point::new(0, 0),
            new_end_position: Point::new(0, 5),
        })
        .unwrap();
        // The edit was undone before the parse, so the text is the old text.
        let new = parser.parse_utf8("ab", Some(&old)).unwrap();
        assert_eq!(new.root_node().byte_range(), 0..2);
        assert_eq!(new.root_node().child(1).unwrap().byte_range(), 1..2);
    }

    #[test]
    fn test_reparse_with_another_language_uses_that_language() {
        let mut parser = Parser::new();
        parser
            .set_language(linear_token_language("ab", &["a", "b"]))
            .unwrap();
        let old = parser.parse_utf8("ab", None).unwrap();
        // The new grammar reads the same text as one token.
        let one_token = list_language(|input| {
            let end = input.len() as u32;
            Box::new(
                [(1, 0, end), (0, end, end)]
                    .map(|(kind, start, end)| Token { kind, start, end })
                    .into_iter(),
            )
        });
        parser.set_language(one_token).unwrap();
        let new = parser.parse_utf8("ab", Some(&old)).unwrap();
        assert_eq!(new.root_node().kind(), "list");
        assert_eq!(new.root_node().child_count(), 1);
    }
}
