//! A parse that stops and goes on has the same result as with Tree-sitter
//! 0.27.3, wherever it stops.

use adze_engine::abi::*;
use adze_engine_parity::{Change, Input, Random, Stop, c, document, engine};
use std::collections::HashSet;

/// Both parsers.
#[derive(Default)]
struct Both {
    c: c::Parser,
    engine: engine::Parser,
}

fn compare(theirs: &c::Tree, ours: &engine::Tree, text: &[u8], stop: Option<Stop>) {
    let (theirs, ours) = (theirs.nodes(), ours.nodes());
    if let Some(index) =
        (0..theirs.len().max(ours.len())).find(|index| theirs.get(*index) != ours.get(*index))
    {
        panic!(
            "node {index} differs, {stop:?}\nC:      {:?}\nengine: {:?}\ntext: {:?}",
            theirs.get(index),
            ours.get(index),
            String::from_utf8_lossy(text),
        );
    }
}

/// The text with each number of extras before it that moves the stops. A
/// parser asks for a stop at each hundredth step, and an extra is one step. So
/// each step of the text is the one of a stop once.
fn with_moved_stops(text: &[u8], extra: &[u8]) -> impl Iterator<Item = (usize, Vec<u8>)> {
    (0..100).map(move |count| {
        let before = extra.repeat(count);
        (before.len(), [&before, text].concat())
    })
}

/// `check` all stops of a parse: each one alone, then all together. It returns
/// where the parse stopped.
fn for_each_stop(mut check: impl FnMut(Stop) -> Vec<u32>) -> Vec<u32> {
    let mut places = Vec::new();
    for call in 1.. {
        let new = check(Stop::At(call));
        if new.is_empty() {
            break;
        }
        places.extend(new);
    }
    assert_eq!(check(Stop::Always).is_empty(), places.is_empty());
    places
}

/// A parse that stops goes on like the one of C. Both begin with the first
/// version again and may read its token again, so a text with mistakes can get
/// another tree than without the stop. In JSON, one without mistakes cannot.
#[test]
fn a_stop_anywhere_has_the_result_of_c() {
    let mut both = Both::default();
    for seed in 0..40 {
        let mut random = Random::new(6_000_000 + seed);
        let mut text = document(&mut random, 60).into_bytes();
        let mistakes = seed % 4;
        for _ in 0..mistakes {
            Change::random(&mut random, &mut text);
        }
        let mut seen = HashSet::new();
        for (before, text) in with_moved_stops(&text, b"/**/") {
            let whole = both.c.parse(&text, Input::Whole, None);
            let places = for_each_stop(|stop| {
                let (theirs, places) = both.c.parse_with_stops(&text, None, stop);
                let (ours, our_places) = both.engine.parse_with_stops(&text, None, stop);
                assert_eq!(places, our_places, "{stop:?}");
                compare(&theirs, &ours, &text, Some(stop));
                if mistakes == 0 {
                    compare(&whole, &ours, &text, Some(stop));
                }
                places
            });
            seen.extend(places.iter().filter_map(|at| at.checked_sub(before as u32)));
        }
        if mistakes == 0 {
            // The parser is at the end of the token before, when it takes one.
            let nodes = both.c.parse(&text, Input::Whole, None).nodes();
            for token in nodes.iter().filter(|node| node.counts[0] == 0) {
                assert!(seen.contains(&token.bytes[1]), "no stop behind {token:?}");
            }
        }
    }
}

/// After an edit, a stop changes nothing at all: not the tree, which is that of
/// a fresh parse, and not the changed ranges.
#[test]
fn a_stop_anywhere_after_an_edit_changes_nothing() {
    let mut both = Both::default();
    let mut count = 0;
    for seed in 0..40 {
        let mut random = Random::new(7_000_000 + seed);
        let mut text = document(&mut random, 60).into_bytes();
        for _ in 0..seed % 3 {
            Change::random(&mut random, &mut text);
        }
        let mut changed = text.clone();
        let change = Change::random(&mut random, &mut changed);
        let new = &changed[change.start as usize..change.new_end as usize];
        for (before, mut text) in with_moved_stops(&text, b"/**/") {
            let mut old = both.engine.parse(&text, Input::Whole, None);
            let (start, end) = (change.start as usize, change.old_end as usize);
            old.edit(&Change::replace(
                &mut text,
                before + start,
                before + end,
                new,
            ));
            let fresh = both.c.parse(&text, Input::Whole, None);
            let whole = both.engine.parse(&text, Input::Whole, Some(&old));
            compare(&fresh, &whole, &text, None);
            let ranges = old.changed_ranges(&whole);
            let places = for_each_stop(|stop| {
                let (tree, places) = both.engine.parse_with_stops(&text, Some(&old), stop);
                compare(&fresh, &tree, &text, Some(stop));
                assert_eq!(ranges, old.changed_ranges(&tree), "{stop:?}");
                places
            });
            count += places.len();
        }
    }
    assert!(count > 1000, "only {count} stops");
}

/// A tree from a parse that stopped can be another one than without the stop,
/// but after an edit it makes no difference any more.
#[test]
fn an_edit_after_a_stop_gives_the_tree_of_a_fresh_parse() {
    let mut both = Both::default();
    for seed in 0..40 {
        let mut random = Random::new(10_000_000 + seed);
        let mut text = document(&mut random, 60).into_bytes();
        for _ in 0..seed % 4 {
            Change::random(&mut random, &mut text);
        }
        let mut changed = text.clone();
        let change = Change::random(&mut random, &mut changed);
        let new = &changed[change.start as usize..change.new_end as usize];
        for (before, text) in with_moved_stops(&text, b"/**/") {
            let mut changed = text.clone();
            let (start, end) = (change.start as usize, change.old_end as usize);
            let change = Change::replace(&mut changed, before + start, before + end, new);
            let fresh = both.c.parse(&changed, Input::Whole, None);
            for_each_stop(|stop| {
                let (mut old, places) = both.engine.parse_with_stops(&text, None, stop);
                old.edit(&change);
                let tree = both.engine.parse(&changed, Input::Whole, Some(&old));
                compare(&fresh, &tree, &changed, Some(stop));
                places
            });
        }
    }
}

/// With `ts_parser_set_exact_reuse`, it is as in C after an edit too.
#[test]
fn a_stop_anywhere_after_an_edit_has_the_result_of_c() {
    let mut theirs = c::Parser::default();
    let mut ours = engine::Parser::with_exact_reuse();
    for seed in 0..40 {
        let mut random = Random::new(9_000_000 + seed);
        let mut text = document(&mut random, 60).into_bytes();
        for _ in 0..seed % 3 {
            Change::random(&mut random, &mut text);
        }
        let mut changed = text.clone();
        let change = Change::random(&mut random, &mut changed);
        let new = &changed[change.start as usize..change.new_end as usize];
        for (before, mut text) in with_moved_stops(&text, b"/**/") {
            let mut their_old = theirs.parse(&text, Input::Whole, None);
            let mut our_old = ours.parse(&text, Input::Whole, None);
            let (start, end) = (change.start as usize, change.old_end as usize);
            let change = Change::replace(&mut text, before + start, before + end, new);
            their_old.edit(&change);
            our_old.edit(&change);
            for_each_stop(|stop| {
                let (tree, places) = theirs.parse_with_stops(&text, Some(&their_old), stop);
                let (our_tree, our_places) = ours.parse_with_stops(&text, Some(&our_old), stop);
                assert_eq!(places, our_places, "{stop:?}");
                compare(&tree, &our_tree, &text, Some(stop));
                places
            });
        }
    }
}

const WORD: TSSymbol = 1;
const EMPTY: TSSymbol = 2;
const DOT: TSSymbol = 3;
const LONE: TSSymbol = 4;
const PAIR: TSSymbol = 5;
const SOURCE: TSSymbol = 6;
const SYMBOLS: usize = 7;

/// In the lexer state 1, each token is empty.
unsafe extern "C" fn lex(lexer: *mut TSLexer, state: TSStateId) -> bool {
    // SAFETY: the parser gives a valid lexer.
    unsafe {
        let next = || u8::try_from((*lexer).lookahead).unwrap_or(0);
        let symbol = if state == 1 {
            EMPTY
        } else {
            while next() == b' ' {
                ((*lexer).advance)(lexer, true);
            }
            match next() {
                b'.' => DOT,
                b'a'..=b'z' => WORD,
                _ => 0,
            }
        };
        if matches!(symbol, DOT | WORD) {
            ((*lexer).advance)(lexer, false);
        }
        ((*lexer).mark_end)(lexer);
        (*lexer).result_symbol = symbol;
        symbol != 0 || ((*lexer).eof)(lexer)
    }
}

fn leak<T>(items: Vec<T>) -> *const T {
    items.leak().as_ptr()
}

/// `source: pair word`, `pair: word empty`. Before the empty token, a word can
/// also be a `lone`, but nothing can follow that one. Dots are extras.
fn language_with_empty_tokens() -> *const TSLanguage {
    let count = |count| TSParseActionEntry {
        entry: EntryHeader {
            count,
            reusable: true,
        },
    };
    let shift = |state, extra| TSParseActionEntry {
        action: TSParseAction {
            shift: ShiftAction {
                kind: ACTION_SHIFT,
                state,
                extra,
                repetition: false,
            },
        },
    };
    let reduce = |symbol, child_count| TSParseActionEntry {
        action: TSParseAction {
            reduce: ReduceAction {
                kind: ACTION_REDUCE,
                child_count,
                symbol,
                dynamic_precedence: 0,
                production_id: 0,
            },
        },
    };
    let accept = TSParseActionEntry {
        action: TSParseAction {
            kind: ACTION_ACCEPT,
        },
    };
    let actions = vec![
        count(0),
        count(1), // 1
        shift(2, false),
        count(1), // 3
        shift(0, true),
        count(2), // 5
        reduce(LONE, 1),
        shift(3, false),
        count(1), // 8
        reduce(PAIR, 2),
        count(1), // 10
        shift(6, false),
        count(1), // 12
        reduce(SOURCE, 2),
        count(1), // 14
        accept,
    ];
    let table: Vec<[u16; SYMBOLS]> = vec![
        [0; SYMBOLS],
        [0, 1, 0, 3, 4, 5, 7],
        [0, 0, 5, 0, 0, 0, 0],
        [0, 8, 0, 0, 0, 0, 0],
        [0; SYMBOLS],
        [0, 10, 0, 0, 0, 0, 0],
        [12, 0, 0, 0, 0, 0, 0],
        [14, 0, 0, 0, 0, 0, 0],
    ];
    let lex_mode = |lex_state| TSLexerMode {
        lex_state,
        external_lex_state: 0,
        reserved_word_set_id: 0,
    };
    let names = [
        c"end", c"word", c"empty", c"dot", c"lone", c"pair", c"source",
    ];
    let metadata = TSSymbolMetadata {
        visible: true,
        named: true,
        supertype: false,
    };
    // SAFETY: null pointers and zeros are valid for all fields.
    let mut language: TSLanguage = unsafe { std::mem::zeroed() };
    language.abi_version = TREE_SITTER_LANGUAGE_VERSION;
    language.symbol_count = SYMBOLS as u32;
    language.token_count = 4;
    language.state_count = table.len() as u32;
    language.large_state_count = language.state_count;
    language.production_id_count = 1;
    language.max_alias_sequence_length = 2;
    language.lex_modes = leak([0, 0, 1, 0, 1, 0, 0, 0].map(lex_mode).to_vec()).cast();
    language.parse_table = leak(table).cast();
    language.parse_actions = leak(actions);
    language.symbol_names = leak(names.iter().map(|name| name.as_ptr()).collect());
    language.symbol_metadata = leak(vec![metadata; SYMBOLS]);
    language.public_symbol_map = leak((0..SYMBOLS as TSSymbol).collect());
    language.alias_map = leak(vec![0]);
    language.alias_sequences = leak(vec![0; 2]);
    language.field_map_slices = leak(vec![TSMapSlice {
        index: 0,
        length: 0,
    }]);
    language.primary_state_ids = leak((0..8).collect());
    language.lex_fn = Some(lex);
    Box::leak(Box::new(language))
}

/// After a stop, C forgets how far it was up to the next token that it takes,
/// also an empty one. So if it stops before the empty token, the version that
/// took the word for a `lone` is gone before the `pair` is made, and the pair
/// can be used again. Without the stop it is not.
#[test]
fn a_stop_before_an_empty_token_has_the_result_of_c() {
    let language = language_with_empty_tokens().cast();
    // SAFETY: the language is whole and lives forever.
    let (mut theirs, mut ours) = unsafe {
        (
            c::Parser::with_language(language),
            engine::Parser::with_language(language),
        )
    };
    let mut changes = 0;
    for (_, text) in with_moved_stops(b"a b", b".") {
        let whole = theirs.parse(&text, Input::Whole, None);
        assert!(!whole.nodes()[0].flags[4], "the text has no mistakes");
        compare(&whole, &ours.parse(&text, Input::Whole, None), &text, None);
        for_each_stop(|stop| {
            let (tree, places) = theirs.parse_with_stops(&text, None, stop);
            let (our_tree, our_places) = ours.parse_with_stops(&text, None, stop);
            assert_eq!(places, our_places, "{stop:?}");
            compare(&tree, &our_tree, &text, Some(stop));
            changes += u32::from(tree.nodes() != whole.nodes());
            places
        });
        let mut old = ours.parse(&text, Input::Whole, None);
        let mut text = text;
        let end = text.len();
        old.edit(&Change::replace(&mut text, end - 1, end, b" c"));
        let whole = theirs.parse(&text, Input::Whole, None);
        for_each_stop(|stop| {
            let (tree, places) = ours.parse_with_stops(&text, Some(&old), stop);
            compare(&whole, &tree, &text, Some(stop));
            places
        });
    }
    assert!(changes > 0, "no stop was before the empty token");
}
