//! Matching must not hold a value for every pair of pattern and sibling.
//!
//! The counting allocator serves this whole binary, so it has one test.

#![cfg(feature = "pure-rust")]

use adze::glr_query;
use adze::parser_v4::ParseNode;
use adze::query::compile_query;
use adze::query::matcher::QueryMatcher;
use adze_ir::{Grammar, SymbolId, Token, TokenPattern};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to `System` unchanged. The counters do not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PEAK.fetch_max(
            LIVE.fetch_add(layout.size(), Relaxed) + layout.size(),
            Relaxed,
        );
        // SAFETY: the caller upholds the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: `pointer` came from `System` with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Most bytes held at once by `run`, beyond those held before it.
fn peak_bytes(run: impl FnOnce()) -> usize {
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    run();
    PEAK.load(Relaxed) - before
}

fn node(symbol: u16, children: Vec<ParseNode>) -> ParseNode {
    ParseNode {
        symbol: SymbolId(symbol),
        symbol_id: SymbolId(symbol),
        start_byte: 0,
        end_byte: 1,
        field_name: None,
        alias_symbol_id: None,
        children,
    }
}

fn subtree(symbol: u16, children: Vec<glr_query::Subtree>) -> glr_query::Subtree {
    glr_query::Subtree {
        symbol: SymbolId(symbol),
        children,
        start_byte: 0,
        end_byte: 1,
    }
}

#[test]
fn test_dense_sibling_search_uses_linear_memory() {
    const SIBLINGS: usize = 1_000;
    // The list of the nodes of the wide tree alone holds about 1 MB, whatever
    // the pattern is, so allow for that.
    const FAR_TERMS: usize = 3_500;
    // A list or memo entry per pair needs at least 4 MB for the dense rows.
    const LIMIT_PER_PATTERN: usize = 1024;

    let mut grammar = Grammar::new("letters".to_string());
    for (id, name) in [(1, "a"), (2, "b"), (3, "c")] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.to_string(),
                pattern: TokenPattern::String(name.to_string()),
                fragile: false,
            },
        );
    }
    let tree = node(1, vec![node(2, vec![]); SIBLINGS]);
    let forest = subtree(1, vec![subtree(2, vec![]); SIBLINGS]);
    // Each term fails only at the last child, far from the first.
    let kinds = || std::iter::repeat_n(2, 16_384).chain([3, 2]);
    let far_tree = node(1, kinds().map(|kind| node(kind, vec![])).collect());
    let far_forest = subtree(1, kinds().map(|kind| subtree(kind, vec![])).collect());

    let row = |term: &str, end: &str| format!("(a {}{end})", term.repeat(SIBLINGS));
    let far_row = |end: &str| format!("(a (c) {}{end})", "(c)? ".repeat(FAR_TERMS));
    let (far, far_anchored) = ((far_row("(c)+"), 0), (far_row(". (c)"), 0));
    let both = [
        (row("(b) ", ""), 1),
        (row("(b)? ", "(c)"), 0),
        (row("(b)* ", "(c)"), 0),
        (row("(b)? ", "(c)+"), 0),
        (row("(b)* ", "(c)+"), 0),
    ];
    // An anchor or a `+` can fail at one child and still match later.
    let anchored = [
        (row("(b)? ", ". (c)"), 0),
        (row("(b)* ", ". (c)"), 0),
        (row(". (b)? ", "(c)"), 0),
    ];

    // The first terms and the last ones, without the repetition between.
    let shape = |text: &str| format!("{}...{}", &text[..12], &text[text.len() - 12..]);

    // Spaces separate the child patterns, anchors included.
    let limit = |text: &str| text.matches(' ').count() * LIMIT_PER_PATTERN;

    let mut over = Vec::new();
    // Each term takes the longest run first and ends with a single child.
    let mut children = vec![node(2, vec![]); 1_000];
    for (term, pair) in children.chunks_mut(2).enumerate() {
        pair[1].field_name = Some(format!("f{term}"));
    }
    let named = node(1, children);
    for anchor in ["", ". "] {
        let terms: String = (0..500)
            .map(|term| format!("(b)+ {anchor}f{term}: (b) "))
            .collect();
        let text = format!("(a {terms})");
        let query = compile_query(&text, &grammar).unwrap();
        let peak = peak_bytes(|| {
            assert_eq!(QueryMatcher::new(&query).matches(&named).len(), 1);
        });
        if peak >= limit(&text) {
            over.push(("QueryMatcher", shape(&text), peak));
        }
    }
    // All ways to split the row between the terms capture the same nodes.
    // They must not wait in memory for the one match they lead to.
    let split = [
        (512, "(b)+ @x (b) @x".to_owned()),
        (1_000, "(b)+ @x (b) @x".to_owned()),
        (8, "(b)? @x ".repeat(8)),
        (10, "(b)? @x ".repeat(10)),
    ];
    for (width, terms) in split {
        let children = (0..width).map(|at| {
            let mut child = node(2, vec![]);
            (child.start_byte, child.end_byte) = (at, at + 1);
            child
        });
        let row = node(1, children.collect());
        let query = compile_query(&format!("(a {terms})"), &grammar).unwrap();
        let peak = peak_bytes(|| {
            let matches = QueryMatcher::new(&query).matches(&row);
            assert_eq!(matches.len(), 1);
            let starts = matches[0].captures.iter().map(|c| c.node.start_byte);
            assert!(starts.eq(0..width), "{width} {terms}");
        });
        if peak >= 2 * 1024 * 1024 {
            over.push(("QueryMatcher", format!("{width} {terms}"), peak));
        }
    }
    // Each repetition keeps its first way. Listing every pair first would
    // pass the match limit and lose the match.
    let nested = node(1, vec![node(2, vec![node(3, vec![]); 2_100])]);
    let query = compile_query("(a (b (c) @x (c) @y)+)", &grammar).unwrap();
    let peak = peak_bytes(|| {
        let matches = QueryMatcher::new(&query).matches(&nested);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].captures.len(), 2);
    });
    if peak >= 2 * 1024 * 1024 {
        over.push(("QueryMatcher", "nested pairs".to_owned(), peak));
    }
    let dense = both.iter().chain(&anchored).map(|case| (case, &tree));
    for ((text, expected), tree) in dense.chain([(&far, &far_tree), (&far_anchored, &far_tree)]) {
        let query = compile_query(text, &grammar).unwrap();
        let peak = peak_bytes(|| {
            assert_eq!(QueryMatcher::new(&query).matches(tree).len(), *expected);
        });
        if peak >= limit(text) {
            over.push(("QueryMatcher", shape(text), peak));
        }
    }
    let dense = both.iter().map(|case| (case, &forest));
    for ((text, expected), forest) in dense.chain([(&far, &far_forest)]) {
        let query = glr_query::QueryParser::new(&grammar, text).parse().unwrap();
        let peak = peak_bytes(|| {
            let cursor = glr_query::QueryCursor::new();
            assert_eq!(cursor.matches(&query, forest).count(), *expected);
        });
        if peak >= limit(text) {
            over.push(("glr_query", shape(text), peak));
        }
    }
    assert!(over.is_empty(), "{over:?}");
}
