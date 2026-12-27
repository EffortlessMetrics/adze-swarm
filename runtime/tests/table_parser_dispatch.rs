//! Which `ts_compat` languages reach `parser_v4`, the LR engine that no
//! generated entry point uses.
#![cfg(all(feature = "pure-rust", feature = "runtime-e2e", feature = "ts-compat"))]

use adze::__private::EngineDispatch::DeterministicLr;
use adze::__private::engine_observation::{Event, observe};
use adze::ts_compat::{Language, Parser};
use adze_example::{ts_langs, typed_ast_contract::grammar as arithmetic};
use std::sync::Arc;

fn events(language: Arc<Language>, input: &str) -> Vec<Event> {
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    let (tree, events) = observe(|| parser.parse(input, None));
    assert!(!tree.expect("a tree").has_errors(), "{input}");
    events
}

#[test]
fn generated_language_uses_the_supported_engine() {
    let language = Language::from_generated(
        arithmetic::GRAMMAR_NAME,
        &arithmetic::LANGUAGE_DESCRIPTOR_V2,
        &arithmetic::START_IDENTITY,
    )
    .unwrap();
    assert_eq!(
        events(Arc::new(language), "1+2"),
        [Event::Selected(DeterministicLr), Event::LrInput]
    );
}

#[test]
fn grammar_and_table_language_uses_the_table_parser() {
    assert_eq!(
        events(ts_langs::arithmetic(), "1-2"),
        [Event::TableParserInput]
    );
}
