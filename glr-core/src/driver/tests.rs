//! Accounting for retained ambiguity, with an allowance small enough to reach.

use super::*;
use crate::{FirstFollowSets, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;

/// Parse one-byte tokens and return what the driver reports about its limits.
fn parse(
    builder: GrammarBuilder,
    input: &str,
    allowance: usize,
) -> (Result<Forest, GlrError>, Option<(usize, usize)>) {
    parse_with(builder, input, allowance, 0)
}

fn parse_with(
    builder: GrammarBuilder,
    input: &str,
    allowance: usize,
    per_token: usize,
) -> (Result<Forest, GlrError>, Option<(usize, usize)>) {
    let mut grammar = builder.start("S").build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let letters = input.char_indices().filter(|(_, letter)| *letter != ' ');
    let tokens = letters.map(|(at, letter)| {
        let symbol = grammar.find_symbol_by_name(&letter.to_string()).unwrap();
        (u32::from(symbol.0), at as u32, at as u32 + 1)
    });
    let mut driver = Driver::new(&table);
    driver.shared_link_limit = allowance;
    driver.shared_links_per_token = per_token;
    let result = driver.parse_tokens(tokens);
    (result, driver.active_stack_limit_failure())
}

#[test]
fn the_caller_can_stop_a_parse() {
    thread_local!(static LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    fn stop() -> bool {
        let left = LEFT.get();
        LEFT.set(left.saturating_sub(1));
        left == 0
    }
    let builder = GrammarBuilder::new("list").token("z", "z");
    let builder = builder.rule("S", vec!["z", "S"]).rule("S", vec![]);
    let mut grammar = builder.start("S").build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let z = u32::from(grammar.find_symbol_by_name("z").unwrap().0);
    let mut driver = Driver::new(&table);
    let mut parse = |stop: Option<fn() -> bool>, left| {
        LEFT.set(left);
        driver.stop_when(stop);
        let forest = driver.parse_tokens((0..9).map(|at| (z, at, at + 1)));
        forest.map(|forest| forest.view().span(forest.view().roots()[0]).end)
    };
    let stopped = (0..1000)
        .take_while(|left| parse(Some(stop), *left).is_err())
        .count();
    assert!((9..1000).contains(&stopped), "stopped at {stopped} places");
    assert_eq!(parse(None, 0).unwrap(), 9);
}

#[test]
fn a_long_deterministic_unwind_uses_no_allowance() {
    // Two empty symbols in a row stack one new parser state on another.
    for rule in [vec!["z", "S"], vec!["z", "A", "B", "S"]] {
        let builder = GrammarBuilder::new("right_recursive")
            .token("z", "z")
            .rule("S", rule)
            .rule("S", vec![])
            .rule("A", vec![])
            .rule("B", vec![]);
        let (result, limit) = parse(builder, &"z".repeat(500), 0);
        let forest = result.expect("one parse needs no allowance");
        assert_eq!(limit, None);
        assert_eq!(forest.view().span(forest.view().roots()[0]).end, 500);
    }
}

// At the end every `S` ends on one vertex, so it gains a link for each item.
// Looking at the earlier links again for each new one takes minutes here.
#[test]
fn a_long_right_recursive_list_takes_linear_time() {
    let builder = GrammarBuilder::new("right_recursive")
        .token("z", "z")
        .rule("S", vec!["z", "S"])
        .rule("S", vec![]);
    let (result, _) = parse(builder, &"z".repeat(60_000), 0);
    let forest = result.unwrap();
    assert_eq!(forest.view().span(forest.view().roots()[0]).end, 60_000);
}

// Every `e` can belong to any open `i`, so the forest grows with the square of
// the depth. An empty `T` starts after the space and a full one ends before it,
// so links with two spans join a state one by one. Each of them once made the
// driver look at all earlier links of that state again.
#[test]
fn nested_optional_parts_take_quadratic_time() {
    let steps = |depth: usize| {
        let builder = GrammarBuilder::new("dangling_else")
            .token("i", "i")
            .token("e", "e")
            .token("x", "x")
            .rule("S", vec!["i", "S", "T"])
            .rule("S", vec!["x"])
            .rule("T", vec!["e", "S"])
            .rule("T", vec![]);
        let input = format!("{}x{}", "i".repeat(depth), " e x".repeat(depth / 2));
        graph::PATH_STEPS.set(0);
        let (result, _) = parse(builder, &input, Driver::MAX_SHARED_LINKS);
        assert!(result.unwrap().is_packed());
        graph::PATH_STEPS.get()
    };
    // Twice the depth is 4 times the work, or 8 times if it is cubic.
    let (short, long) = (steps(80), steps(160));
    assert!(long < 5 * short, "{short} steps, then {long}");
}

#[test]
fn equal_rules_on_one_path_use_the_allowance() {
    let builder = || {
        GrammarBuilder::new("equal_rules")
            .token("a", "a")
            .rule("S", vec!["S", "A"])
            .rule("S", vec!["A"])
            .rule("A", vec!["a"])
            .rule("A", vec!["a"])
            .rule("A", vec!["a"])
    };
    // Every token retains two derivations beyond the first.
    assert!(parse(builder(), "aaaa", 8).0.is_ok());
    let (result, limit) = parse(builder(), "aaaaa", 8);
    assert!(result.is_err());
    assert_eq!(limit, Some((5, 8)));
}

#[test]
fn rules_on_one_lookahead_share_the_allowance() {
    let builder = |copies: usize| {
        let mut builder = GrammarBuilder::new("shared_allowance")
            .token("x", "x")
            .token("e", "e")
            .rule("A", vec!["x"])
            .rule("A", vec!["x", "x"]);
        for _ in 0..copies {
            builder = builder.rule("S", vec!["A", "A", "A", "A", "e"]);
        }
        builder
    };
    // Six x tokens split into four parts of one or two in six ways. The
    // links before `e` are the same however many equal rules follow it.
    let least = |copies| {
        (0..200)
            .find(|&allowance| parse(builder(copies), "xxxxxxe", allowance).0.is_ok())
            .expect("a small allowance is enough")
    };
    assert_eq!(least(3) - least(1), 12);
}

#[test]
fn abandoned_repairs_return_their_allowance() {
    let mut grammar = GrammarBuilder::new("abandoned_repairs")
        .token("a", "a")
        .token("x", "x")
        .token("y", "y")
        .token("q", "q")
        .rule("S", vec!["E", "x", "y"])
        .rule("S", vec!["q"])
        .rule("E", vec!["E", "E"])
        .rule("E", vec!["a"])
        .start("S")
        .build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let parses = |skipped: usize, allowance: usize| {
        let input = format!("aaaa{}xy", "q".repeat(skipped));
        let lex = |input: &str, pos: usize, _: crate::LexMode| {
            let letter = input.get(pos..pos + 1)?;
            Some(crate::ts_lexer::NextToken {
                kind: u32::from(grammar.find_symbol_by_name(letter)?.0),
                start: pos as u32,
                end: pos as u32 + 1,
            })
        };
        let mut driver = Driver::new(&table);
        driver.shared_link_limit = allowance;
        driver.shared_links_per_token = 0;
        let result = driver.parse_streaming(&input, lex, None::<fn(&str, usize, &[bool], _) -> _>);
        result.is_ok()
    };
    // Each q makes the driver try to insert x, which reduces the ambiguous
    // prefix again. No insertion lets it use the q, so it skips the q.
    let least = (0..500).find(|&allowance| parses(1, allowance));
    let least = least.expect("a small allowance is enough");
    assert!(least > 0);
    assert!(
        parses(40, least),
        "40 abandoned repairs need more than {least}"
    );
}

/// Eight contexts that only a later token tells apart: `x b* g c`, and so on.
fn waiting_contexts() -> GrammarBuilder {
    let mut builder = GrammarBuilder::new("waiting_contexts")
        .token("x", "x")
        .token("b", "b")
        .token("g", "g")
        .rule("L", vec!["L", "b"])
        .rule("L", vec!["b"]);
    for (context, last) in ["A", "B", "C", "D", "E", "F", "G", "H"].iter().zip('1'..) {
        let last = last.to_string();
        builder = builder
            .token(&last, &last)
            .rule("S", vec![context, "L", "g", &last])
            .rule(context, vec!["x"]);
    }
    builder
}

#[test]
fn waiting_contexts_do_not_run_out_of_allowance_on_long_input() {
    let input = |length: usize| format!("x{}g2", "b".repeat(length));
    // Seven links join the first context's stack at each b.
    assert!(parse(waiting_contexts(), &input(50), 400).0.is_ok());
    let (result, limit) = parse(waiting_contexts(), &input(80), 400);
    assert!(result.is_err());
    assert_eq!(limit.map(|(_, limit)| limit), Some(400));

    let (result, limit) = parse_with(waiting_contexts(), &input(80), 400, 8);
    assert_eq!(limit, None);
    let forest = result.expect("the allowance grows with the input");
    assert_eq!(forest.view().roots().len(), 1);
}

#[test]
fn many_empty_choices_are_packed_once_each() {
    // Choosing which 9 of 18 symbols take a token gives C(18, 9) derivations.
    let builder = GrammarBuilder::new("optional_row")
        .token("a", "a")
        .rule("S", vec!["O"; 18])
        .rule("O", vec!["a"])
        .rule("O", vec![]);
    let started = std::time::Instant::now();
    let (result, limit) = parse(builder, &"a".repeat(9), Driver::MAX_SHARED_LINKS);
    assert_eq!(limit, None);
    let forest = result.expect("48,620 derivations fit the allowance");
    let root = forest.view().roots()[0];
    let mut derivations: Vec<_> = forest.later_derivations(root);
    assert_eq!(derivations.len() + 1, 48_620);
    derivations.sort_by(|left, right| left.0.cmp(right.0));
    derivations.dedup_by(|left, right| left.0 == right.0);
    assert_eq!(derivations.len() + 1, 48_620);
    // Comparing every pair took over 20 seconds in an optimized build.
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn a_repeated_derivation_uses_no_allowance() {
    let row = || {
        GrammarBuilder::new("optional_row")
            .token("a", "a")
            .rule("S", vec!["O"; 10])
            .rule("O", vec!["a"])
            .rule("O", vec![])
    };
    let (result, _) = parse(row(), "aaaaa", Driver::MAX_SHARED_LINKS);
    let forest = result.unwrap();
    // Each retained link and later derivation belongs to one reduction.
    let retained: usize = (0..1000)
        .map(|id| {
            let first = usize::from(forest.reduction_rule(id).is_some());
            first + forest.later_derivations(id).len()
        })
        .sum();
    let (result, limit) = parse(row(), "aaaaa", retained);
    assert_eq!(limit, None);
    assert!(result.is_ok());
}

#[test]
fn nodes_that_cover_one_span_are_not_walked_for_every_derivation() {
    // `S` and `A` derive each other, so most derivations hold a child with
    // their own span, and many would contain themselves.
    let builder = GrammarBuilder::new("mutual")
        .token("a", "a")
        .token("b", "b")
        .rule("S", vec!["A"])
        .rule("S", vec!["S", "A", "A", "A", "S", "A", "S", "A"])
        .rule("S", vec!["S", "A"])
        .rule("S", vec!["A", "a"])
        .rule("A", vec!["a", "b", "a"])
        .rule("A", vec!["a", "a"])
        .rule("A", vec!["S"])
        .rule("A", vec![]);
    let started = std::time::Instant::now();
    let (result, limit) = parse(builder, &"a".repeat(8), Driver::MAX_SHARED_LINKS);
    assert_eq!(limit, None);
    let error = result.err().expect("the input has infinitely many parses");
    assert!(error.to_string().contains("can derive itself"), "{error}");
    // Walking every derivation took 4 seconds in an optimized build.
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// Parse one-byte tokens with recovery, where `p` joins two operands
/// and `o` and `c` enclose one. `#` is text that breaks the lexer.
fn recover(input: &str) -> Result<RecoveredParse, RecoveryFailure> {
    recover_reading(input, |at| at + 1)
}

/// The same, where `read_to` says how far a failed read from a byte goes.
fn recover_reading(
    input: &str,
    read_to: impl FnMut(usize) -> usize,
) -> Result<RecoveredParse, RecoveryFailure> {
    let grammar = GrammarBuilder::new("nested")
        .token("o", "o")
        .token("c", "c")
        .token("a", "a")
        .token("p", "p")
        .rule("S", vec!["o", "S", "c"])
        .rule("S", vec!["S", "p", "S"])
        .rule("S", vec!["a"])
        .start("S");
    recover_in(grammar, input, read_to)
}

fn recover_in(
    grammar: GrammarBuilder,
    input: &str,
    read_to: impl FnMut(usize) -> usize,
) -> Result<RecoveredParse, RecoveryFailure> {
    recover_counting(grammar, input, read_to, &std::cell::Cell::new(0))
}

/// Count how often the lexer reads a token.
fn recover_counting(
    grammar: GrammarBuilder,
    input: &str,
    mut read_to: impl FnMut(usize) -> usize,
    reads: &std::cell::Cell<usize>,
) -> Result<RecoveredParse, RecoveryFailure> {
    let mut grammar = grammar.build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let lexer = |source: &str, at, _, _| {
        reads.set(reads.get() + 1);
        let letter = source[at..].chars().next().unwrap();
        if letter == '#' {
            return Err(LexRefusal::Broken {
                at,
                message: "broken".into(),
            });
        }
        let symbol =
            grammar
                .find_symbol_by_name(&letter.to_string())
                .ok_or(LexRefusal::NoToken {
                    at,
                    read_to: read_to(at),
                })?;
        Ok(crate::ts_lexer::NextToken {
            kind: u32::from(symbol.0),
            start: at as u32,
            end: at as u32 + 1,
        })
    };
    Driver::new(&table).parse_with_recovery(input, lexer, None)
}

fn mistakes(input: &str) -> Vec<(usize, usize)> {
    let parsed = recover(input).unwrap_or_else(|failure| panic!("{input}: {failure:?}"));
    let view = parsed.forest.view();
    assert!(!view.roots().is_empty(), "{input}");
    let spans = parsed.errors.iter();
    spans
        .map(|error| (error.byte_start, error.byte_end))
        .collect()
}

#[test]
fn recovery_reports_each_mistake_once() {
    assert_eq!(mistakes("apoapacpa"), []);
    for (input, spans) in [
        ("appa", &[(2, 3)][..]),
        ("aa", &[(1, 2)]),
        ("ap??pa", &[(2, 4)]),
        ("acpa", &[(1, 2)]),
        ("oapa", &[(4, 4)]),
        // Nothing is left to reduce after the finished `oac`.
        ("oac?", &[(3, 4)]),
        ("ap?ap?a", &[(2, 3), (5, 6)]),
    ] {
        assert_eq!(mistakes(input), spans, "{input}");
    }
}

/// The part before a token can lack several symbols, here `ooa`.
#[test]
fn a_longer_missing_part_is_one_mistake() {
    assert_eq!(mistakes("cc"), [(0, 1)]);
}

/// `teas` may stand once after the sum. An unknown name before it must not
/// be read as that one, or the correct setting becomes a second mistake.
#[test]
fn a_guess_does_not_take_the_place_of_a_real_part() {
    for (unknown, at) in [("?eas", (1, 2)), ("?s", (1, 2)), ("eas", (1, 2))] {
        let grammar = GrammarBuilder::new("settings")
            .token("a", "a")
            .token("p", "p")
            .token("t", "t")
            .token("e", "e")
            .token("s", "s")
            .rule("S", vec!["E"])
            .rule("S", vec!["E", "t", "e", "a", "s"])
            .rule("E", vec!["E", "p", "E"])
            .rule("E", vec!["a"])
            .start("S");
        let input = format!("a{unknown}teas");
        let parsed = recover_in(grammar, &input, |at| at + 1)
            .unwrap_or_else(|failure| panic!("{input}: {failure:?}"));
        let spans: Vec<_> = parsed
            .errors
            .iter()
            .map(|error| (error.byte_start, error.byte_end))
            .collect();
        assert_eq!(spans, [at], "{input}");
    }
}

#[test]
fn recovery_closes_deep_nesting() {
    let depth = 2_000;
    assert_eq!(mistakes(&"o".repeat(depth)), [(depth, depth)]);
}

#[test]
fn recovery_never_passes_a_broken_lexer() {
    for (input, met) in [("ap#", 0), ("ap?#a", 1), ("a#papapa", 0)] {
        let Err(failure) = recover(input) else {
            panic!("{input} was accepted");
        };
        assert!(
            matches!(&failure.error, GlrError::Lex(message) if message == "broken"),
            "{input}: {failure:?}"
        );
        assert_eq!(failure.mistakes.len(), met, "{input}");
    }
}

#[test]
fn input_without_usable_text_fails_with_every_mistake() {
    let Err(failure) = recover("??") else {
        panic!("accepted");
    };
    assert_eq!(failure.mistakes.len(), 1);
    assert!(matches!(
        failure.error,
        GlrError::UnexpectedToken(error) if error.found_is_eof
    ));
    // An abandoned search does not count as reaching a limit.
    assert!(recover("a").is_ok());
}

#[test]
fn recovery_bounds_the_bytes_of_failed_reads() {
    let end = 100_000;
    let mut total = 0;
    // Every failed read covers the rest of the input. Without a bound, they
    // would read 5,000,000,000 bytes here.
    let input = format!("ap{}", "?".repeat(end - 2));
    let parsed = recover_reading(&input, |at| {
        total += end - at;
        end
    });
    let mistakes = parsed
        .unwrap_or_else(|failure| panic!("{failure:?}"))
        .errors;
    assert_eq!((mistakes[0].byte_start, mistakes[0].byte_end), (2, end));
    assert!(total < 100_000_000, "{total} bytes");
}

/// All of the unusable text is pending until some token can be read. Copying it
/// at every step takes time that grows with the square of the length. The text
/// is long enough for that to take several times the limit. The search for a
/// repair is bounded and takes most of the time, far more on a busy machine.
#[test]
fn recovery_takes_linear_time_on_a_long_run_of_unusable_tokens() {
    let input = format!("a{}", "c".repeat(800_000));
    let started = std::time::Instant::now();
    let parsed = recover(&input).unwrap_or_else(|failure| panic!("{failure:?}"));
    assert_eq!(parsed.errors.len(), 1);
    assert!(started.elapsed().as_secs() < 120, "{:?}", started.elapsed());
}

/// Both readings of `o` stay open to the end, on two stacks that share only the
/// bottom. Every trial there walked down all of the second one. So many parts are
/// missing that no repair is left, and only the time it takes to see that matters.
#[test]
fn recovery_soon_gives_up_on_deep_nesting_with_two_readings() {
    let grammar = GrammarBuilder::new("two_readings")
        .token("o", "o")
        .token("c", "c")
        .token("d", "d")
        .token("a", "a")
        .rule("S", vec!["X"])
        .rule("S", vec!["Y"])
        .rule("X", vec!["P", "X", "c"])
        .rule("X", vec!["a", "c"])
        .rule("Y", vec!["Q", "Y", "d"])
        .rule("Y", vec!["a", "d"])
        .rule("P", vec!["o"])
        .rule("Q", vec!["o"])
        .start("S");
    let input = "o".repeat(100_000);
    let started = std::time::Instant::now();
    let failure = recover_in(grammar, &input, |at| at + 1)
        .err()
        .expect("100,000 missing parts are not inserted");
    assert!(failure.mistakes.is_empty());
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

/// Every token follows many stack links here, so a trial costs far more than
/// one step for each token.
#[test]
fn recovery_pays_for_the_stack_links_it_follows() {
    let grammar = GrammarBuilder::new("dense")
        .token("a", "a")
        .token("b", "b")
        .token("c", "c")
        .rule("S", vec!["S", "S"])
        .rule("S", vec!["S", "S", "S"])
        .rule("S", vec!["a"])
        .rule("S", vec!["b", "S", "c"])
        .start("S");
    let input = "abc".repeat(31);
    let reads = std::cell::Cell::new(0);
    let parsed = recover_counting(grammar, &input, |at| at + 1, &reads);
    let parsed = parsed.unwrap_or_else(|failure| panic!("{failure:?}"));
    assert_eq!(parsed.errors.len(), 31);
    // Without a price for the links, this reads four times as many tokens.
    assert!(reads.get() < 1_100, "{} reads", reads.get());
}

/// Two stacks read `!` differently: as a comment or as the last token.
#[test]
fn a_stack_that_reads_an_extra_keeps_skipped_input() {
    let mut grammar = GrammarBuilder::new("apart")
        .token("a", "a")
        .token("b", "b")
        .token("c", "c")
        .token("d", "d")
        .token("e", "e")
        .extra("e")
        .rule("S", vec!["X", "b", "c"])
        .rule("S", vec!["Y", "b", "d"])
        .rule("X", vec!["a"])
        .rule("Y", vec!["a"])
        .start("S")
        .build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &ff).unwrap();
    let id = |name: &str| grammar.find_symbol_by_name(name).unwrap();
    for state in 0..table.state_count {
        let top = crate::StateId(state as u16);
        if leaf_actions(table.actions(top, id("d"))).next().is_some() {
            table.lex_modes[state].lex_state = 99;
        }
    }
    let lexer = |source: &str, at: usize, mode: crate::LexMode, _| {
        let letter = match source.as_bytes()[at] {
            // Recovery asks with words of its own whether a token is free text.
            b'?' | b'x' => {
                return Err(LexRefusal::NoToken {
                    at,
                    read_to: at + 1,
                });
            }
            b'!' if mode.lex_state == 99 => "d",
            b'!' => "e",
            _ => &source[at..=at],
        };
        Ok(crate::ts_lexer::NextToken {
            kind: u32::from(id(letter).0),
            start: at as u32,
            end: at as u32 + 1,
        })
    };
    let mut driver = Driver::new(&table);
    driver.read_tokens_per_stack();
    let parsed = driver.parse_with_recovery("ab?!c", lexer, None);
    let parsed = parsed.unwrap_or_else(|failure| panic!("{failure:?}"));
    assert_eq!(parsed.errors.len(), 1);
    let view = parsed.forest.view();
    let mut pending = view.roots().to_vec();
    let mut leaves = Vec::new();
    while let Some(id) = pending.pop() {
        let children = view.best_children(id);
        if children.is_empty() {
            leaves.push((view.span(id).start, view.error_meta(id).is_error));
        }
        pending.extend(children);
    }
    leaves.sort_unstable();
    assert_eq!(leaves, [(0, false), (1, false), (2, true), (4, false)]);
}

#[test]
fn recovery_bounds_the_bytes_of_long_tokens() {
    let mut grammar = GrammarBuilder::new("words")
        .token("a", "a")
        .token("w", "w")
        .rule("S", vec!["L"])
        .rule("S", vec!["w", "a"])
        .rule("L", vec!["a", "L"])
        .rule("L", vec!["a"])
        .start("S")
        .build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &ff).unwrap();
    let id = |name: &str| grammar.find_symbol_by_name(name).unwrap();
    for state in 0..table.state_count {
        let top = crate::StateId(state as u16);
        if leaf_actions(table.actions(top, id("w"))).next().is_some() {
            table.lex_modes[state].lex_state = 99;
        }
    }
    // Only the start reads `w`. It is free text, so it names no whole token.
    // Each byte starts one that takes the rest of the input. Without a bound,
    // they would read 5,000,000,000 bytes here.
    let input = format!("aa{}", "x".repeat(99_998));
    let mut total = 0;
    let lexer = |source: &str, at: usize, mode: crate::LexMode, _| {
        let (kind, end) = match source.as_bytes()[at] {
            b'a' => (id("a"), at + 1),
            _ if mode.lex_state != 99 => {
                return Err(LexRefusal::NoToken {
                    at,
                    read_to: at + 1,
                });
            }
            _ => (id("w"), source.len()),
        };
        total += end - at;
        Ok(crate::ts_lexer::NextToken {
            kind: u32::from(kind.0),
            start: at as u32,
            end: end as u32,
        })
    };
    let parsed = Driver::new(&table).parse_with_recovery(&input, lexer, None);
    let parsed = parsed.unwrap_or_else(|failure| panic!("{failure:?}"));
    assert_eq!(parsed.errors.len(), 1);
    assert!(total < 100_000_000, "{total} bytes");
}

// An imported grammar has one state after `n`, which reduces before a closing
// `r` whether or not an opening `l` came before it.
#[test]
fn expected_terminals_fit_the_whole_stack() {
    let mut grammar = GrammarBuilder::new("sum")
        .token("n", "n")
        .token("p", "p")
        .token("l", "l")
        .token("r", "r")
        .token("e", "e")
        .rule("S", vec!["E", "e"])
        .rule("E", vec!["E", "p", "E"])
        .rule("E", vec!["l", "E", "r"])
        .rule("E", vec!["n"])
        .start("S")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = crate::build_lr1_automaton_with_steps(
        &grammar,
        &sets,
        &Default::default(),
        &Default::default(),
    )
    .unwrap();
    for (input, expected) in [
        ("nr", ["e", "p"]),
        ("npnr", ["e", "p"]),
        // Too many open brackets for the driver to close by itself.
        ("lllllllllllllllllne", ["p", "r"]),
        ("lnrn", ["e", "p"]),
        ("lllllllllllllllllnr", ["p", "r"]),
    ] {
        let tokens = input.char_indices().map(|(at, letter)| {
            let symbol = grammar.find_symbol_by_name(&letter.to_string()).unwrap();
            (u32::from(symbol.0), at as u32, at as u32 + 1)
        });
        let result = Driver::new(&table).parse_tokens(tokens);
        let Err(GlrError::UnexpectedToken(error)) = result else {
            panic!("{input:?} is not a sum");
        };
        let mut names: Vec<_> = error
            .expected
            .iter()
            .map(|symbol| grammar.tokens[symbol].name.as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(names, expected, "{input:?}");
    }
}

// Tree-sitter joins states, so a state can read a keyword that only other
// places allow. Once the rule before it ends, the text is a word again.
#[test]
fn a_keyword_without_use_after_a_reduction_is_read_again() {
    let mut grammar = GrammarBuilder::new("words")
        .token("a", "a")
        .token("word", "w")
        .token("key", "k")
        .rule("S", vec!["X", "word"])
        .rule("S", vec!["key"])
        .rule("X", vec!["a"])
        .start("S")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &sets).unwrap();
    let id = |name: &str| grammar.find_symbol_by_name(name).unwrap();
    let (word, key) = (
        table.symbol_to_index[&id("word")],
        table.symbol_to_index[&id("key")],
    );
    for state in 0..table.state_count {
        let ends = table.action_table[state][word].clone();
        if ends
            .iter()
            .any(|action| matches!(action, Action::Reduce(_)))
        {
            table.action_table[state][key] = ends;
        } else if !ends.is_empty() {
            table.lex_modes[state].lex_state = 99;
        }
    }
    let lexer = |source: &str, at: usize, mode: crate::LexMode| {
        let kind = match source.as_bytes().get(at)? {
            b'a' => id("a"),
            _ if mode.lex_state == 99 => id("word"),
            _ => id("key"),
        };
        Some(crate::ts_lexer::NextToken {
            kind: u32::from(kind.0),
            start: at as u32,
            end: at as u32 + 1,
        })
    };
    type NoScanner = fn(&str, usize, &[bool], crate::LexMode) -> Option<crate::ts_lexer::NextToken>;
    let mut driver = Driver::new(&table);
    driver.read_tokens_per_stack();
    let parsed = driver.parse_streaming("ak", lexer, None::<NoScanner>);
    assert!(parsed.is_ok(), "{:?}", parsed.err());
}

#[test]
fn a_lone_quote_is_found_on_its_own_line_only() {
    for (line, end) in [
        ("a, 'b')", None),
        ("a', 'b')", Some(2)),
        ("a', \"b')", Some(5)),
        ("a)\n'", None),
        ("a\\', b'", Some(7)),
        ("a\\', b", None),
        ("a\\\\', b", Some(4)),
        ("", None),
    ] {
        assert_eq!(after_lone_quote(line.as_bytes(), 0), end, "{line}");
    }
    assert_eq!(after_lone_quote(b"'a'", 1), Some(3));
    assert_eq!(after_lone_quote(b"a", 9), None);
    // Every mistake asks, so a long line is not read to its end.
    let long = format!("'{}", "a".repeat(5_000));
    assert_eq!(after_lone_quote(long.as_bytes(), 0), None);
}

/// Gives a token without text wherever a state has an action for it.
struct EmptyEnd(SymbolId);

impl BranchExternalScanner for EmptyEnd {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        Some(ExternalScannerSnapshot(Vec::new()))
    }

    fn restore(&mut self, _: &ExternalScannerSnapshot) -> bool {
        true
    }

    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        _: crate::LexMode,
    ) -> Option<crate::ts_lexer::NextToken> {
        (valid == [true] && matches!(input.as_bytes().get(pos), None | Some(b'?'))).then_some(
            crate::ts_lexer::NextToken {
                kind: u32::from(self.0.0),
                start: pos as u32,
                end: pos as u32,
            },
        )
    }
}

// The state after `n` reduces before the scanner's `z`, which then has no use
// inside the brackets. The mistake is the text behind that empty token.
#[test]
fn recovery_reads_on_behind_an_empty_scanner_token() {
    let mut grammar = GrammarBuilder::new("ends")
        .token("n", "n")
        .token("l", "l")
        .token("r", "r")
        .external("z")
        .rule("S", vec!["E", "z"])
        .rule("E", vec!["l", "E", "r"])
        .rule("E", vec!["n"])
        .start("S")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &sets).unwrap();
    let id = |name: &str| grammar.find_symbol_by_name(name).unwrap();
    let (r, z) = (
        table.symbol_to_index[&id("r")],
        table.symbol_to_index[&id("z")],
    );
    for state in 0..table.state_count {
        table.lex_modes[state].external_lex_state = 1;
        let ends = table.action_table[state][r].clone();
        if matches!(ends.first(), Some(Action::Reduce(_))) {
            table.action_table[state][z] = ends;
            table.external_scanner_states[state] = vec![true];
        }
    }
    let lexer = |source: &str, at: usize, _, _| {
        let name = &source[at..=at];
        let symbol = grammar
            .find_symbol_by_name(name)
            .ok_or(LexRefusal::NoToken {
                at,
                read_to: at + 1,
            })?;
        Ok(crate::ts_lexer::NextToken {
            kind: u32::from(symbol.0),
            start: at as u32,
            end: at as u32 + 1,
        })
    };
    for (input, mistakes) in [
        ("lnr", &[][..]),
        ("ln?r", &[(2, 3)]),
        ("ln", &[(2, 2)]),
        // Both belong to one mistake.
        ("lln?", &[(3, 4)]),
    ] {
        let mut scanner = EmptyEnd(id("z"));
        let parsed = Driver::new(&table).parse_with_recovery(input, lexer, Some(&mut scanner));
        let parsed = parsed.unwrap_or_else(|failure| panic!("{input}: {failure:?}"));
        let errors = parsed.errors.iter();
        let spans: Vec<_> = errors.map(|e| (e.byte_start, e.byte_end)).collect();
        assert_eq!(spans, mistakes, "{input}");
        assert!(!parsed.forest.view().roots().is_empty(), "{input}");
    }
}

// Nothing is wrong with a scanner whose empty tokens fit only behind text that
// the driver has added. The mistake is the end of the input.
#[test]
fn empty_tokens_behind_an_insertion_are_a_mistake_in_the_input() {
    let mut grammar = GrammarBuilder::new("ends")
        .token("l", "l")
        .token("k", "k")
        .token("r", "r")
        .external("z")
        .rule("S", vec!["l", "k", "B", "r"])
        .rule("B", vec!["B", "z"])
        .rule("B", vec!["z"])
        .start("S")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &sets).unwrap();
    for mode in &mut table.lex_modes {
        mode.external_lex_state = 1;
    }
    let id = |name: &str| grammar.find_symbol_by_name(name).unwrap();
    let parse = |input: &str| {
        let lexer = |source: &str, at: usize, _| {
            Some(crate::ts_lexer::NextToken {
                kind: u32::from(id(source.get(at..=at)?).0),
                start: at as u32,
                end: at as u32 + 1,
            })
        };
        let mut scanner = EmptyEnd(id("z"));
        Driver::new(&table).parse_streaming_with_branch_scanner(input, lexer, Some(&mut scanner))
    };
    let Err(GlrError::UnexpectedToken(mistake)) = parse("l") else {
        panic!("the end of the input is the mistake");
    };
    assert_eq!((mistake.byte_start, mistake.found_is_eof), (1, true));
    assert_eq!(mistake.expected, [id("k")]);
    // Here the scanner repeats itself on its own.
    let Err(GlrError::Lex(message)) = parse("lk") else {
        panic!("the scanner never ends");
    };
    assert!(message.contains("too many zero-width tokens"), "{message}");
}

/// Gives a token for an `x` wherever a state has an action for it.
struct ScansX(EmptyEnd);

impl BranchExternalScanner for ScansX {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        self.0.snapshot()
    }

    fn restore(&mut self, snapshot: &ExternalScannerSnapshot) -> bool {
        self.0.restore(snapshot)
    }

    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        _: crate::LexMode,
    ) -> Option<crate::ts_lexer::NextToken> {
        (valid == [true] && input[pos..].starts_with('x')).then_some(crate::ts_lexer::NextToken {
            kind: u32::from(self.0.0.0),
            start: pos as u32,
            end: pos as u32 + 1,
        })
    }
}

// Both missing tokens are tried at `x`. The stack with `n` gives up on the
// scanner's token, and the one with `b` reads nothing. The driver then leaves
// out the `x` and must forget the stacks of both attempts.
#[test]
fn leaving_out_a_character_forgets_the_attempts_before_it() {
    let mut grammar = GrammarBuilder::new("attempts")
        .token("l", "l")
        .token("b", "b")
        .token("n", "n")
        .token("c", "c")
        .token("d", "d")
        .token("x", "x")
        .external("z")
        .rule("S", vec!["l", "N", "c"])
        .rule("S", vec!["l", "b", "d"])
        .rule("S", vec!["x", "z"])
        .rule("N", vec!["n"])
        .start("S")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &sets).unwrap();
    let id = |name: &str| grammar.find_symbol_by_name(name).unwrap();
    let column = |name: &str| table.symbol_to_index[&id(name)];
    let (c, d, z) = (column("c"), column("d"), column("z"));
    for state in 0..table.state_count {
        let ends = table.action_table[state][c].clone();
        if matches!(ends.first(), Some(Action::Reduce(_))) {
            table.action_table[state][z] = ends;
            table.external_scanner_states[state] = vec![true];
            table.lex_modes[state].external_lex_state = 1;
        }
        if !table.action_table[state][d].is_empty() {
            table.lex_modes[state].lex_state = 9;
        }
    }
    let lexer = |source: &str, at: usize, mode: crate::LexMode| {
        let name = source.get(at..=at)?;
        (mode.lex_state != 9 || name != "x").then_some(crate::ts_lexer::NextToken {
            kind: u32::from(id(name).0),
            start: at as u32,
            end: at as u32 + 1,
        })
    };
    let mut scanner = ScansX(EmptyEnd(id("z")));
    let parsed =
        Driver::new(&table).parse_streaming_with_branch_scanner("lxc", lexer, Some(&mut scanner));
    let forest = parsed.expect("the missing `n` is added behind the `x`");
    let view = forest.view();
    let mut pending = view.roots().to_vec();
    assert_eq!(view.kind(pending[0]), u32::from(id("S").0));
    let (mut missing, mut skipped) = (Vec::new(), Vec::new());
    while let Some(node) = pending.pop() {
        let (meta, span) = (view.error_meta(node), view.span(node));
        if meta.missing {
            missing.push((view.kind(node), span.start));
        } else if meta.is_error {
            skipped.push((span.start, span.end));
        }
        pending.extend(view.best_children(node));
    }
    assert_eq!(missing, [(u32::from(id("n").0), 2)]);
    assert_eq!(skipped, [(1, 2)]);
}
