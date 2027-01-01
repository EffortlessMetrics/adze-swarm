//! Languages for the engine crate, against the published C parser.
//!
//! `engine_language/json.rs` is the output for `tests/grammars/json/grammar.js`,
//! a copy of the grammar of the `tree-sitter-json` crate. The files beside it are
//! for grammars of the import test. After a change to the generator, write them
//! again with `ADZE_UPDATE_ENGINE_LANGUAGE=1` and run `rustfmt` on them.
#![cfg(feature = "build_parsers")]

use adze_engine::abi::{LexFn, TSLanguage, TSLexMode, TSLexer, TSLexerMode};
use adze_engine::generated::{LexStep, LexTable};
use adze_tablegen::tree_sitter_tables::RustOptions;
use adze_tool::pure_rust_builder::build_engine_language;
use std::ffi::c_void;
use std::path::Path;

#[path = "engine_language/json.rs"]
mod json;

fn published() -> *const TSLanguage {
    // SAFETY: the crate's function only returns the address of its language.
    unsafe { tree_sitter_json::LANGUAGE.into_raw()().cast() }
}

/// # Safety
///
/// `data` has `length` elements that live as long as the program.
unsafe fn slice<T>(data: *const T, length: usize) -> &'static [T] {
    // SAFETY: the caller promises it.
    unsafe { std::slice::from_raw_parts(data, length) }
}

#[test]
fn the_checked_in_language_is_current() {
    let json = include_str!("../../tests/grammars/json/grammar.js");
    is_current(json, "json", &[]);
    // `engine/parity` reads these with Tree-sitter 0.27.3.
    let blocks = include_str!("fixtures/upstream_grammar_import/blocks.js");
    let unnecessary = "unnecessary conflicts:\n  `name`, `callee`";
    is_current(blocks, "blocks", &[unnecessary]);
    // The import test makes the same change in its build script.
    let forked = blocks
        .replace("name: 'blocks'", "name: 'forked_blocks'")
        .replace(
            "choice($.name, $.call)",
            "choice($.name, $.call, seq($.name, '(', '!', ')'))",
        );
    is_current(&forked, "forked_blocks", &[]);
}

fn is_current(grammar: &str, name: &str, warnings: &[&str]) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("grammar.js");
    std::fs::write(&path, grammar).unwrap();
    let options = RustOptions::default();
    let language = build_engine_language(&path, directory.path(), &options).unwrap();
    assert_eq!(language.warnings, warnings);
    let source = std::fs::read_to_string(&language.path).unwrap();
    // The generated module also has to compile in crates of edition 2018.
    assert!(!source.contains("c\""), "{name} has a C string literal");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = root.join(format!("tests/engine_language/{name}.rs"));
    if std::env::var_os("ADZE_UPDATE_ENGINE_LANGUAGE").is_some() {
        std::fs::write(&expected, &source).unwrap();
    }
    // Do not print both files.
    assert!(
        without_layout(&source) == without_layout(&std::fs::read_to_string(expected).unwrap()),
        "the output for {name} changed: run this test with ADZE_UPDATE_ENGINE_LANGUAGE=1"
    );
}

/// The stored file has the layout of `rustfmt`, and the generator's output not.
fn without_layout(source: &str) -> String {
    let code: String = source.split_whitespace().collect();
    code.replace(",]", "]")
        .replace(",}", "}")
        .replace(",)", ")")
}

#[test]
fn the_tables_are_those_of_the_published_parser() {
    // SAFETY: both pointers are to complete languages.
    let (ours, theirs) = unsafe { (&*json::language(), &*published()) };
    macro_rules! same {
        ($($field:ident)*) => {
            $(assert_eq!(ours.$field, theirs.$field, stringify!($field));)*
        };
    }
    same!(symbol_count alias_count token_count external_token_count state_count
        large_state_count production_id_count field_count max_alias_sequence_length
        keyword_capture_token);

    let symbols = ours.symbol_count as usize;
    let states = ours.state_count as usize;
    let large = ours.large_state_count as usize;
    macro_rules! same_data {
        ($($field:ident[$length:expr])*) => {
            // SAFETY: the counts are equal, and these are the lengths they give.
            $(unsafe {
                assert_eq!(
                    slice(ours.$field, $length),
                    slice(theirs.$field, $length),
                    stringify!($field)
                );
            })*
        };
    }
    same_data!(
        parse_table[symbols * large]
        small_parse_table_map[states - large]
        public_symbol_map[symbols]
        primary_state_ids[states]
    );
    // SAFETY: both have one lex mode for each state. The published parser has
    // the smaller type of version 14.
    let (our_modes, their_modes) = unsafe {
        assert_eq!(theirs.abi_version, 14);
        (
            slice(ours.lex_modes.cast::<TSLexerMode>(), states),
            slice(theirs.lex_modes.cast::<TSLexMode>(), states),
        )
    };
    for (ours, theirs) in our_modes.iter().zip(their_modes) {
        assert_eq!(ours.lex_state, theirs.lex_state);
        assert_eq!(ours.external_lex_state, theirs.external_lex_state);
    }
}

/// A lexer over code points that records what the lex function does.
#[repr(C)]
struct Recorder {
    lexer: TSLexer,
    text: Vec<i32>,
    position: usize,
    calls: Vec<(&'static str, usize)>,
}

impl Recorder {
    fn run(lex: LexFn, state: u16, text: &[i32]) -> (Option<u16>, Vec<(&'static str, usize)>) {
        let mut recorder = Self {
            lexer: TSLexer {
                lookahead: text.first().copied().unwrap_or(0),
                result_symbol: 0,
                advance,
                mark_end,
                get_column,
                is_at_included_range_start,
                eof,
                log: std::ptr::null::<c_void>(),
            },
            text: text.to_vec(),
            position: 0,
            calls: Vec::new(),
        };
        // SAFETY: the lexer is the first field of a recorder, as the functions
        // expect, and the pointer may access all of it.
        let found = unsafe { lex((&raw mut recorder).cast(), state) };
        (
            found.then_some(recorder.lexer.result_symbol),
            recorder.calls,
        )
    }
}

unsafe extern "C" fn advance(lexer: *mut TSLexer, skip: bool) {
    // SAFETY: only `Recorder::run` passes this function to a lexer.
    let recorder = unsafe { &mut *lexer.cast::<Recorder>() };
    let call = if skip { "skip" } else { "advance" };
    recorder.calls.push((call, recorder.position));
    recorder.position = recorder.text.len().min(recorder.position + 1);
    recorder.lexer.lookahead = recorder.text.get(recorder.position).copied().unwrap_or(0);
}

unsafe extern "C" fn mark_end(lexer: *mut TSLexer) {
    // SAFETY: only `Recorder::run` passes this function to a lexer.
    let recorder = unsafe { &mut *lexer.cast::<Recorder>() };
    recorder.calls.push(("mark", recorder.position));
}

unsafe extern "C" fn get_column(_lexer: *mut TSLexer) -> u32 {
    0
}

unsafe extern "C" fn is_at_included_range_start(_lexer: *const TSLexer) -> bool {
    false
}

unsafe extern "C" fn eof(lexer: *const TSLexer) -> bool {
    // SAFETY: only `Recorder::run` passes this function to a lexer.
    let recorder = unsafe { &*lexer.cast::<Recorder>() };
    recorder.position >= recorder.text.len()
}

/// Every character that some state could treat in its own way: ASCII, an
/// invalid byte and both sides of the edges of each range.
fn characters(table: &LexTable) -> Vec<i32> {
    let mut characters: Vec<i32> = (-1..128).collect();
    for range in table.ranges {
        for edge in [range.start, range.end.min(0x10_FFFF)] {
            characters.extend([edge - 1, edge, (edge + 1).min(0x10_FFFF)]);
        }
    }
    characters.sort_unstable();
    characters.dedup();
    characters
}

#[test]
fn the_lexer_does_what_the_published_one_does() {
    // SAFETY: both pointers are to complete languages.
    let (ours, theirs) = unsafe { ((*json::language()).lex_fn, (*published()).lex_fn) };
    let (ours, theirs) = (ours.unwrap(), theirs.unwrap());
    let table = json::LANGUAGE.0.lexer;
    let characters = characters(table);
    for state in 0..u16::try_from(table.states.len()).unwrap() {
        // The end of the input, then each character alone and before another.
        let mut texts = vec![vec![]];
        for &first in &characters {
            texts.push(vec![first]);
            if table.step(state, first) != LexStep::STOP {
                texts.extend(characters.iter().map(|&second| vec![first, second]));
            }
        }
        for text in texts {
            assert_eq!(
                Recorder::run(ours, state, &text),
                Recorder::run(theirs, state, &text),
                "state {state}, text {text:?}"
            );
        }
    }
}

#[test]
fn c_tree_sitter_builds_the_same_trees_with_both() {
    let parser = |language: *const TSLanguage| {
        let mut parser = tree_sitter::Parser::new();
        // SAFETY: the pointer is to a complete language that is never freed.
        let language = unsafe { tree_sitter::Language::from_raw(language.cast()) };
        parser.set_language(&language).unwrap();
        parser
    };
    let (mut ours, mut theirs) = (parser(json::language()), parser(published()));
    let text = br#"{"a": [1, -2.5e3, "x\n\u00e9"], /* c */ "b": {"c": null, "d": [true, false]}}"#;
    let mut compare = |text: &[u8]| {
        let (ours, theirs) = (ours.parse(text, None), theirs.parse(text, None));
        let (ours, theirs) = (nodes(&ours.unwrap()), nodes(&theirs.unwrap()));
        assert_eq!(ours, theirs, "{}", String::from_utf8_lossy(text));
        ours.iter().any(|node| node.error)
    };
    assert!(!compare(text));
    // Take out, put in and change one byte at each place.
    let mut errors = 0;
    for place in 0..text.len() {
        let mut shorter = text.to_vec();
        shorter.remove(place);
        errors += usize::from(compare(&shorter));
        for byte in [b'{', b']', b'"', b',', b':', b'/', b'x', 0, 0xFF] {
            let mut longer = text.to_vec();
            longer.insert(place, byte);
            errors += usize::from(compare(&longer));
            let mut changed = text.to_vec();
            changed[place] = byte;
            errors += usize::from(compare(&changed));
        }
    }
    assert!(errors > 500, "only {errors} texts had errors");
}

#[derive(Debug, PartialEq)]
struct Node {
    kind: u16,
    range: std::ops::Range<usize>,
    state: u16,
    field: Option<u16>,
    missing: bool,
    extra: bool,
    error: bool,
}

fn nodes(tree: &tree_sitter::Tree) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        nodes.push(Node {
            kind: node.kind_id(),
            range: node.byte_range(),
            state: node.parse_state(),
            field: cursor.field_id().map(std::num::NonZero::get),
            missing: node.is_missing(),
            extra: node.is_extra(),
            error: node.has_error(),
        });
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return nodes;
            }
        }
    }
}
