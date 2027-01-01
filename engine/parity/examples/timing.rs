//! Times both libraries with the same JSON document:
//!
//! ```text
//! cargo run --release --locked --manifest-path engine/parity/Cargo.toml --example timing
//! ```
//!
//! An argument sets the number of rounds. Each line has the shortest time of
//! all rounds in milliseconds, for Tree-sitter's C library and for the engine.

use adze_engine_parity::{Change, Input, Random, c, document, engine};
use std::hint::black_box;
use std::time::Instant;

const QUERY: &str = "(pair key: (_) @key value: (_) @value)
    (string) @string (number) @number [(null) (true) (false)] @constant
    (array (object (pair value: (number) @n)) @record)";

fn time(run: impl FnOnce()) -> f64 {
    let start = Instant::now();
    run();
    start.elapsed().as_secs_f64() * 1e3
}

/// The times of one library for each of the cases.
macro_rules! round {
    ($library:ident, $text:expr, $edited:expr, $change:expr) => {{
        let mut parser = $library::Parser::default();
        let mut tree = None;
        let parse = time(|| tree = Some(parser.parse($text, Input::Whole, None)));
        let mut tree = tree.expect("the parser gave a tree");
        let walk = time(|| _ = black_box(tree.count()));
        let query = time(|| _ = black_box(tree.count_matches(QUERY, 1)));
        let edit = time(|| {
            tree.edit(&$change);
            black_box(parser.parse($edited, Input::Whole, Some(&tree)));
        });
        let free = time(|| drop((tree, parser)));
        [parse, walk, query, edit, free]
    }};
}

fn main() {
    let rounds = std::env::args().nth(1);
    let rounds = rounds.map_or(25, |rounds| rounds.parse().expect("a number of rounds"));
    let text = document(&mut Random::new(1), 1_000_000).into_bytes();
    let mut edited = text.clone();
    let middle = (text.len() / 2..).find(|at| text[*at] == b'[');
    let middle = middle.expect("the text has an array") + 1;
    let change = Change::replace(&mut edited, middle, middle, b"[1], ");

    let (mut theirs, mut ours) = ([f64::MAX; 5], [f64::MAX; 5]);
    for _ in 0..rounds {
        let new = round!(c, &text, &edited, change);
        theirs = std::array::from_fn(|case| theirs[case].min(new[case]));
        let new = round!(engine, &text, &edited, change);
        ours = std::array::from_fn(|case| ours[case].min(new[case]));
    }
    println!("{} bytes of JSON, {rounds} rounds", text.len());
    println!("{:<22}{:>10}{:>10}{:>8}", "case", "C", "engine", "ratio");
    let cases = ["parse", "walk", "query", "edit and parse", "delete all"];
    for ((case, theirs), ours) in cases.iter().zip(theirs).zip(ours) {
        println!("{case:<22}{theirs:>10.3}{ours:>10.3}{:>8.2}", theirs / ours);
    }
}
