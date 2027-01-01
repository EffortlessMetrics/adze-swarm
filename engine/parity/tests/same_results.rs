//! `adze-engine` gives the same results as Tree-sitter 0.27.3 for JSON.

use adze_engine_parity::{
    Answer, Change, Grammar, Input, Limits, Random, Seen, c, document, engine,
};

/// Both parsers, and a way to compare what they say about a text.
#[derive(Default)]
struct Both {
    c: c::Parser,
    engine: engine::Parser,
}

impl Both {
    fn parse(&mut self, text: &[u8], input: Input) -> (c::Tree, engine::Tree) {
        let trees = (
            self.c.parse(text, input, None),
            self.engine.parse(text, input, None),
        );
        compare(&trees, text);
        trees
    }
}

fn compare(trees: &(c::Tree, engine::Tree), text: &[u8]) {
    let (theirs, ours) = (trees.0.nodes(), trees.1.nodes());
    if let Some(index) =
        (0..theirs.len().max(ours.len())).find(|index| theirs.get(*index) != ours.get(*index))
    {
        panic!(
            "node {index} differs\nC:      {:?}\nengine: {:?}\ntext: {:?}",
            theirs.get(index),
            ours.get(index),
            String::from_utf8_lossy(text),
        );
    }
}

/// A text that fits on a few lines, whole or with some mistakes.
fn small_text(random: &mut Random, mistakes: usize) -> Vec<u8> {
    let size = 20 + random.below(400);
    let mut text = document(random, size).into_bytes();
    for _ in 0..mistakes {
        Change::random(random, &mut text);
    }
    text
}

#[test]
fn languages_have_the_same_facts() {
    assert_eq!(c::language_facts(), engine::language_facts());
}

#[test]
fn whole_texts_have_the_same_tree() {
    let mut both = Both::default();
    for seed in 0..300 {
        let text = small_text(&mut Random::new(seed), 0);
        let (theirs, ours) = both.parse(&text, Input::Whole);
        assert!(!theirs.nodes()[0].flags[4], "the text has no mistakes");
        assert_eq!(theirs.expression(), ours.expression());
        assert_eq!(theirs.neighbours(), ours.neighbours());
    }
    let text = document(&mut Random::new(7), 200_000);
    both.parse(text.as_bytes(), Input::Whole);
}

#[test]
fn broken_texts_have_the_same_tree() {
    let mut both = Both::default();
    let mut broken = 0;
    for seed in 0..3000 {
        let mut random = Random::new(seed);
        let mistakes = 1 + random.below(5);
        let text = small_text(&mut random, mistakes);
        let (theirs, ours) = both.parse(&text, Input::Whole);
        broken += u32::from(theirs.nodes()[0].flags[4]);
        assert_eq!(theirs.expression(), ours.expression());
        if seed % 10 == 0 {
            assert_eq!(theirs.neighbours(), ours.neighbours());
        }
    }
    assert!(broken > 2000, "only {broken} texts have a mistake");
    for text in [
        "",
        " ",
        "\0",
        "\"",
        "[[[[[[",
        "]",
        "\u{feff}[1]",
        "{\"a\":1,}",
        "tru",
    ] {
        both.parse(text.as_bytes(), Input::Whole);
    }
    for text in [&b"\xff"[..], b"[\"\xc3\", 1]", b"[1, \xf0\x9d\x84]"] {
        both.parse(text, Input::Whole);
    }
}

/// With `ts_parser_set_exact_reuse`, a tree after an edit is the one that C
/// makes from the same edited tree.
#[test]
fn edited_texts_have_the_same_tree() {
    let mut both = Both {
        c: c::Parser::default(),
        engine: engine::Parser::with_exact_reuse(),
    };
    edit_texts(&mut both, |both, text, old, new| {
        compare(old, text);
        let theirs = both.c.parse(text, Input::Whole, Some(&old.0));
        assert_eq!(
            old.0.changed_ranges(&theirs),
            old.1.changed_ranges(&new),
            "{}",
            String::from_utf8_lossy(text),
        );
        (theirs, new)
    });
}

/// By default it is the one that C makes from the new text alone. The edited
/// tree before that can call more nodes changed than C does, because here each
/// token knows how far its lexer looked.
#[test]
fn edited_texts_have_the_tree_of_a_fresh_parse() {
    edit_texts(&mut Both::default(), |both, text, _, new| {
        (both.c.parse(text, Input::Whole, None), new)
    });
}

/// Edit some texts a few times. `pair` puts C's tree beside each new tree.
fn edit_texts(
    both: &mut Both,
    pair: impl Fn(&mut Both, &[u8], &(c::Tree, engine::Tree), engine::Tree) -> (c::Tree, engine::Tree),
) {
    for seed in 0..600 {
        let mut random = Random::new(1_000_000 + seed);
        let mut text = small_text(&mut random, 0);
        let mut old = both.parse(&text, Input::Whole);
        for _ in 0..6 {
            for _ in 0..1 + random.below(2) {
                let change = Change::random(&mut random, &mut text);
                old.0.edit(&change);
                old.1.edit(&change);
            }
            let new = both.engine.parse(&text, Input::Whole, Some(&old.1));
            let new = pair(both, &text, &old, new);
            compare(&new, &text);
            assert_eq!(new.0.expression(), new.1.expression());
            if seed % 10 == 0 {
                assert_eq!(new.0.neighbours(), new.1.neighbours());
            }
            old = new;
        }
    }
}

/// After an edit the tree is that of a fresh parse. What the parser does at a
/// mistake depends on more than the text there, so this needs many mistakes that
/// stay, and edits before and between them.
#[test]
fn edited_texts_with_mistakes_have_the_tree_of_a_fresh_parse() {
    let mut both = Both::default();
    // In the last three, a version that lost has read a token first.
    for seed in (0..1500).chain([11_033, 37_316, 47_398]) {
        let mut random = Random::new(2_000_000 + seed);
        let mistakes = 2 + random.below(14);
        let mut text = small_text(&mut random, mistakes);
        let mut old = both.engine.parse(&text, Input::Whole, None);
        for _ in 0..12 {
            old.edit(&Change::random(&mut random, &mut text));
            let fresh = both.c.parse(&text, Input::Whole, None);
            let new = both.engine.parse(&text, Input::Whole, Some(&old));
            let trees = (fresh, new);
            compare(&trees, &text);
            old = trees.1;
        }
    }
}

#[test]
fn other_inputs_have_the_same_tree() {
    let mut both = Both::default();
    for seed in 0..300 {
        let mut random = Random::new(2_000_000 + seed);
        let mistakes = random.below(3);
        let text = small_text(&mut random, mistakes);
        both.parse(&text, Input::Pieces(1 + random.below(30)));
        let wide: Vec<u8> = (String::from_utf8_lossy(&text).encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        both.parse(&wide, Input::Utf16);
    }
    for seed in 0..300 {
        let mut random = Random::new(3_000_000 + seed);
        let text = small_text(&mut random, 0);
        let text: Vec<u8> = text.into_iter().filter(|byte| *byte != b'\n').collect();
        let mut ends: Vec<u32> = (0..2 * (1 + random.below(3)))
            .map(|_| random.below(text.len() + 1) as u32)
            .collect();
        ends.sort_unstable();
        let ranges: Vec<_> = ends.chunks(2).map(|pair| (pair[0], pair[1])).collect();
        let took = (both.c.include(&ranges), both.engine.include(&ranges));
        assert_eq!(took, (true, true));
        both.parse(&text, Input::Whole);
    }
    let backwards = [(5, 9), (2, 3)];
    assert!(!both.c.include(&backwards) && !both.engine.include(&backwards));
}

const QUERIES: [&str; 20] = [
    "(pair key: (_) @key value: (_) @value)",
    "(string) @s (number) @n [(null) (true) (false)] @c (escape_sequence) @e (comment) @o",
    "(array (number) @first . (number) @second)",
    "(array . (_) @first) (array (_) @last .)",
    "(object (pair)+ @pairs)",
    "(object (pair key: (string) @k (#eq? @k \"\\\"id\\\"\"))* @all) @object",
    "(array (_)? @maybe (string) @s)",
    "(_ (_ (_) @deep))",
    "(ERROR) @error (MISSING) @missing",
    "(array \"[\" @open \"]\" @close)",
    "[(array) (object)] @outer",
    "(pair !key) @no",
    "((number) @a . (comment)* @c)",
    "(array [(number) (string)]+ @list)",
    "(_value) @super",
    "(document (_)* @top)",
    "(array (number) @x (number) @y)",
    "(pair key: (number) @never)",
    "(unknown) @u",
    "(pair key: (string) @k",
];

#[test]
fn queries_have_the_same_results() {
    let mut both = Both::default();
    let (mut mistakes, mut matches) = (0, 0);
    for seed in 0..150 {
        let mut random = Random::new(4_000_000 + seed);
        let broken = random.below(3);
        let text = small_text(&mut random, broken);
        let (theirs, ours) = both.parse(&text, Input::Whole);
        for source in QUERIES {
            let mut range = || {
                let start = random.below(text.len() + 1);
                (start as u32, (start + random.below(100)) as u32)
            };
            let (bytes, inside) = (Some(range()), Some(range()));
            for limits in [
                Limits::default(),
                Limits {
                    bytes,
                    ..Limits::default()
                },
                Limits {
                    inside,
                    ..Limits::default()
                },
                Limits {
                    matches: Some(1 + seed as u32 % 4),
                    ..Limits::default()
                },
                Limits {
                    depth: Some(seed as u32 % 4),
                    ..Limits::default()
                },
            ] {
                let answer = theirs.query(source, limits);
                assert_eq!(answer, ours.query(source, limits), "{source} {limits:?}");
                match answer {
                    Answer::Mistake(..) => mistakes += 1,
                    Answer::Found(found, ..) => matches += found.len(),
                }
            }
        }
    }
    assert!(mistakes > 0 && matches > 10_000, "{mistakes} {matches}");
}

#[test]
fn broken_queries_have_the_same_mistake() {
    let mut parsers = Both::default();
    let text = document(&mut Random::new(5), 300);
    let (theirs, ours) = parsers.parse(text.as_bytes(), Input::Whole);
    let mut valid = 0;
    for seed in 0..4000 {
        let mut random = Random::new(5_000_000 + seed);
        let mut source = random.pick(&QUERIES).as_bytes().to_vec();
        for _ in 0..1 + random.below(3) {
            let at = random.below(source.len() + 1);
            if random.below(2) == 0 {
                let end = (at + 1 + random.below(6)).min(source.len());
                source.drain(at..end);
            } else {
                let new = random.pick(&[
                    "(", ")", "[", "]", "\"", "@", "@k", ".", "*", "+", "?", "!", "_", "key:",
                    "(_)", "(string)", "#eq?", ";", "/", " ",
                ]);
                source.splice(at..at, new.bytes());
            }
        }
        let source = String::from_utf8(source).expect("the queries are ASCII");
        let answer = theirs.query(&source, Limits::default());
        assert_eq!(answer, ours.query(&source, Limits::default()), "{source}");
        valid += u32::from(matches!(answer, Answer::Found(..)));
    }
    assert!((200..3800).contains(&valid), "{valid} queries are valid");
}

/// Where lines matter, a mistake can take others with it. The import test of
/// `adze-tool` says how many lines Adze keeps, and refers to this.
#[test]
fn an_open_bracket_keeps_the_same_lines() {
    let rest = "h(b, c)\n".repeat(12);
    for (grammar, first, lines) in [
        (Grammar::Blocks, "g(a, k(b)\n", 11),
        (Grammar::ForkedBlocks, "g(a, k(b)\n", 11),
        (Grammar::Blocks, "g(a,, b)\n", 12),
        (Grammar::ForkedBlocks, "g(a,, b)\n", 12),
        (Grammar::Blocks, "g(a\n", 10),
        (Grammar::ForkedBlocks, "g(a\n", 0),
    ] {
        let text = format!("{first}{rest}");
        let trees = (
            c::Parser::for_grammar(grammar).parse(text.as_bytes(), Input::Whole, None),
            engine::Parser::for_grammar(grammar).parse(text.as_bytes(), Input::Whole, None),
        );
        compare(&trees, text.as_bytes());
        let whole = |node: &&Seen| node.kinds[0] == "line" && !node.flags[4];
        let kept = trees.0.nodes().iter().filter(whole).count();
        assert_eq!(kept, lines, "{grammar:?}: {text:?}");
    }
}
