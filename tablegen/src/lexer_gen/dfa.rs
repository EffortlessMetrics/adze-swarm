//! General regex tokens. A pattern with no exact matcher is compiled to an
//! anchored byte DFA at generation time and emitted as static tables.
//!
//! The matcher returns the length `regex` would report for the same pattern
//! anchored at the cursor: leftmost-first alternation, greedy and lazy
//! repetition, and Unicode classes over valid UTF-8 only. Look-around
//! (`^`, `$`, `\b`) has no meaning for a token and stays refused, as do
//! zero-width patterns and automata over the size limits below.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};
use regex_automata::{
    Anchored, Input, MatchKind,
    dfa::{Automaton, StartKind, dense},
    nfa::thompson,
    util::primitives::StateID,
};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};

/// Most states one token may use. Transitions are stored as `u16`.
const MAX_STATES: usize = 4096;
/// Most transition entries (states × byte classes) one token may emit.
const MAX_TRANSITIONS: usize = 1 << 18;
/// Bound generation work: the Thompson compiler has no default limit, so a
/// counted repetition is refused here before any automaton is determinized.
const NFA_SIZE_LIMIT: usize = 1 << 20;
/// Determinization stops at these sizes. `regex-automata` does not minimize the
/// automaton, because that takes minutes on some patterns.
const DFA_SIZE_LIMIT: usize = 2 << 20;
const DETERMINIZE_SIZE_LIMIT: usize = 8 << 20;
/// How much larger an automaton can be before its equal states are merged. The
/// HTML entities of Markdown shrink to a third, and the macro text of
/// SystemVerilog from 4,656 states to 195.
const MERGED_FROM: usize = 4;

/// Most bytes of automata to keep. The tokens of a large grammar take far less.
const MAX_KNOWN: usize = 32 << 20;

/// Index of the dead state in every emitted table.
const DEAD: u16 = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DfaPattern {
    /// Stable helper name derived from the pattern text.
    name: String,
    /// Byte to equivalence class.
    classes: Vec<u8>,
    class_count: usize,
    /// Row-major `states × class_count`; state 0 is dead.
    transitions: Vec<u16>,
    /// A match ended just before the byte that entered this state.
    matched: Vec<bool>,
    /// A match ends here when the input ends.
    matched_at_end: Vec<bool>,
    start: u16,
    pub(super) max_length: usize,
    /// The first byte of each run that shares a class.
    runs: ByteSet,
}

/// One bit per byte.
pub(super) type ByteSet = [u64; 4];

pub(super) fn add_byte(set: &mut ByteSet, byte: u8) {
    if let Some(word) = set.get_mut(usize::from(byte / 64)) {
        *word |= 1 << (byte % 64);
    }
}

/// The bytes of a set in ascending order.
pub(super) fn bytes_of(set: ByteSet) -> impl Iterator<Item = u8> {
    let firsts = [0u8, 64, 128, 192].into_iter();
    firsts.zip(set).flat_map(|(first, mut word)| {
        std::iter::from_fn(move || {
            let bit = (word != 0).then(|| word.trailing_zeros() as u8)?;
            word &= word - 1;
            Some(first + bit)
        })
    })
}

/// Map each state to the first of those that accept the same input. States
/// that report the same matches start in one group. A group is split where its
/// states lead to different groups, until none is.
fn merge_equal_states(
    dfa: &dense::DFA<Vec<u32>>,
    start: StateID,
) -> Option<HashMap<StateID, StateID>> {
    let bytes: Vec<u8> = (dfa.byte_classes().representatives(0..=u8::MAX))
        .filter_map(|unit| unit.as_u8())
        .collect();
    let mut numbers = HashMap::from([(start, 0)]);
    let mut states = vec![start];
    let mut rows: Vec<Vec<usize>> = Vec::new();
    while let Some(&state) = states.get(rows.len()) {
        let targets = bytes.iter().map(|&byte| dfa.next_state(state, byte));
        let row = targets.map(|target| {
            *numbers.entry(target).or_insert_with(|| {
                states.push(target);
                states.len() - 1
            })
        });
        rows.push(row.collect());
    }
    let ends = |state| dfa.is_match_state(dfa.next_eoi_state(state));
    let mut groups: Vec<usize> = states
        .iter()
        .map(|&state| match (dfa.is_match_state(state), ends(state)) {
            _ if dfa.is_dead_state(state) => 0,
            _ if dfa.is_quit_state(state) => 1,
            (matched, ends) => 2 + usize::from(matched) + 2 * usize::from(ends),
        })
        .collect();
    let mut count = 0;
    loop {
        let mut split: HashMap<(usize, Vec<usize>), usize> = HashMap::new();
        let mut next = Vec::with_capacity(groups.len());
        for (group, row) in groups.iter().zip(&rows) {
            let row = row.iter().map(|target| groups.get(*target).copied());
            let fresh = split.len();
            next.push(
                *split
                    .entry((*group, row.collect::<Option<_>>()?))
                    .or_insert(fresh),
            );
        }
        groups = next;
        if split.len() == count {
            break;
        }
        count = split.len();
    }
    let mut first = HashMap::new();
    let merged = states.iter().zip(&groups);
    Some(
        merged
            .map(|(&state, group)| (state, *first.entry(*group).or_insert(state)))
            .collect(),
    )
}

impl DfaPattern {
    /// The automaton of a pattern. Each step of the generator asks for those of
    /// all tokens again, so this keeps the recent ones.
    pub(super) fn lower(pattern: &str) -> Option<Self> {
        thread_local! {
            static KNOWN: RefCell<(usize, HashMap<String, Option<DfaPattern>>)> = RefCell::default();
        }
        if let Some(known) = KNOWN.with_borrow(|(_, known)| known.get(pattern).cloned()) {
            return known;
        }
        let lowered = Self::lower_as(pattern, false).or_else(|| Self::lower_as(pattern, true));
        let size = pattern.len() + lowered.as_ref().map_or(0, Self::size);
        KNOWN.with_borrow_mut(|(total, known)| {
            if *total + size > MAX_KNOWN {
                known.clear();
                *total = 0;
            }
            *total += size;
            known.insert(pattern.to_owned(), lowered.clone());
        });
        lowered
    }

    /// Roughly how many bytes this automaton takes.
    fn size(&self) -> usize {
        size_of::<Self>()
            + self.name.len()
            + self.classes.len()
            + size_of_val(self.transitions.as_slice())
            + self.matched.len()
            + self.matched_at_end.len()
    }

    fn lower_as(pattern: &str, merge: bool) -> Option<Self> {
        let larger = if merge { MERGED_FROM } else { 1 };
        let hir = regex_syntax::Parser::new().parse(pattern).ok()?;
        let properties = hir.properties();
        if properties.minimum_len()? == 0 || !properties.look_set().is_empty() {
            return None;
        }
        let nfa = thompson::Compiler::new()
            .configure(
                thompson::Config::new()
                    .utf8(true)
                    .nfa_size_limit(Some(NFA_SIZE_LIMIT)),
            )
            .build_from_hir(&hir)
            .ok()?;
        let dfa = dense::Builder::new()
            .configure(
                dense::Config::new()
                    .start_kind(StartKind::Anchored)
                    .match_kind(if pattern.starts_with(super::LONGEST_MATCH_PREFIX) {
                        MatchKind::All
                    } else {
                        MatchKind::LeftmostFirst
                    })
                    .accelerate(false)
                    .minimize(false)
                    .dfa_size_limit(Some(DFA_SIZE_LIMIT * larger))
                    .determinize_size_limit(Some(DETERMINIZE_SIZE_LIMIT * larger)),
            )
            .build_from_nfa(&nfa)
            .ok()?;
        let start = dfa
            .start_state_forward(&Input::new("").anchored(Anchored::Yes))
            .ok()?;

        let merged = if merge {
            merge_equal_states(&dfa, start)?
        } else {
            HashMap::new()
        };

        // Renumber reachable states breadth-first so the emitted tables do
        // not depend on the automaton's internal layout. Dead is always 0,
        // and each state's row is pushed in the order its id was assigned.
        let mut ids: BTreeMap<StateID, u16> = BTreeMap::new();
        let mut queue: VecDeque<StateID> = VecDeque::new();
        let mut intern = |state: StateID, queue: &mut VecDeque<StateID>| -> Option<u16> {
            let state = merged.get(&state).copied().unwrap_or(state);
            if dfa.is_dead_state(state) {
                return Some(DEAD);
            }
            if dfa.is_quit_state(state) {
                return None;
            }
            if let Some(id) = ids.get(&state) {
                return Some(*id);
            }
            if ids.len() + 1 >= MAX_STATES {
                return None;
            }
            let id = u16::try_from(ids.len() + 1).ok()?;
            ids.insert(state, id);
            queue.push_back(state);
            Some(id)
        };
        let start = intern(start, &mut queue)?;
        if start == DEAD {
            return None;
        }
        let mut rows: Vec<[u16; 256]> = vec![[DEAD; 256]];
        let mut matched = vec![false];
        let mut matched_at_end = vec![false];
        while let Some(state) = queue.pop_front() {
            matched.push(dfa.is_match_state(state));
            matched_at_end.push(dfa.is_match_state(dfa.next_eoi_state(state)));
            let mut row = [DEAD; 256];
            for (byte, target) in (0..=u8::MAX).zip(row.iter_mut()) {
                *target = intern(dfa.next_state(state, byte), &mut queue)?;
            }
            rows.push(row);
        }

        // Bytes with identical columns share a class.
        let mut columns: BTreeMap<Vec<u16>, u8> = BTreeMap::new();
        let mut classes = Vec::with_capacity(256);
        let mut representatives = Vec::new();
        for byte in 0..=u8::MAX {
            let column = rows
                .iter()
                .filter_map(|row| row.get(usize::from(byte)).copied())
                .collect::<Vec<_>>();
            let fresh = u8::try_from(columns.len()).ok()?;
            classes.push(*columns.entry(column).or_insert_with(|| {
                representatives.push(usize::from(byte));
                fresh
            }));
        }
        let class_count = representatives.len();
        if rows.len() * class_count > MAX_TRANSITIONS {
            return None;
        }
        let transitions = rows
            .iter()
            .flat_map(|row| {
                representatives
                    .iter()
                    .filter_map(|byte| row.get(*byte).copied())
            })
            .collect();

        let name = Sha256::digest(pattern.as_bytes()).iter().take(8).fold(
            String::from("adze_regex_token_"),
            |mut name, byte| {
                name.push_str(&format!("{byte:02x}"));
                name
            },
        );
        let mut runs = [0; 4];
        let mut last = None;
        for (byte, class) in (0..=u8::MAX).zip(&classes) {
            if last != Some(class) {
                add_byte(&mut runs, byte);
            }
            last = Some(class);
        }
        Some(Self {
            name,
            runs,
            classes,
            class_count,
            transitions,
            matched,
            matched_at_end,
            start,
            max_length: properties.maximum_len().unwrap_or(usize::MAX),
        })
    }

    pub(super) fn start(&self) -> u16 {
        self.start
    }

    /// The first byte of each run on which every state goes to one place. A walk
    /// over the states can leave out the other bytes.
    pub(super) fn runs(&self) -> ByteSet {
        self.runs
    }

    /// As [`Self::runs`], in ascending order, for a walk over two automata.
    pub(super) fn runs_with(&self, other: &Self) -> Vec<u8> {
        let mut runs = self.runs;
        for (into, from) in runs.iter_mut().zip(other.runs) {
            *into |= from;
        }
        bytes_of(runs).collect()
    }

    pub(super) fn is_dead(state: u16) -> bool {
        state == DEAD
    }

    pub(super) fn next(&self, state: u16, byte: u8) -> u16 {
        self.classes
            .get(usize::from(byte))
            .map(|class| usize::from(state) * self.class_count + usize::from(*class))
            .and_then(|index| self.transitions.get(index).copied())
            .unwrap_or(DEAD)
    }

    /// Whether the input read so far is a complete match.
    pub(super) fn matches(&self, state: u16) -> bool {
        self.matched_at_end
            .get(usize::from(state))
            .copied()
            .unwrap_or(false)
    }

    /// Whether some further input, or none, completes a match. A state that
    /// only reports the match in front of its last byte is not live.
    pub(super) fn live_states(&self) -> Vec<bool> {
        let rows = self.transitions.chunks(self.class_count.max(1));
        rows.zip(&self.matched_at_end)
            .map(|(row, ends)| *ends || row.iter().any(|next| *next != DEAD))
            .collect()
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Call the helper emitted by [`Self::helper`].
    pub(super) fn generate(&self) -> TokenStream {
        let name = format_ident!("{}", self.name);
        quote! { #name(lexer) }
    }

    /// Module-level matcher shared by every lex mode that uses this token.
    pub(super) fn helper(&self) -> TokenStream {
        let name = format_ident!("{}", self.name);
        let class_count = self.class_count;
        let classes = self
            .classes
            .iter()
            .map(|class| Literal::u8_unsuffixed(*class));
        let transition_count = self.transitions.len();
        let transitions = crate::packed::u16_array_of(&self.transitions, Literal::u16_unsuffixed);
        let state_count = self.matched.len();
        let matched = crate::packed::bool_array(&self.matched);
        let matched_at_end = crate::packed::bool_array(&self.matched_at_end);
        let start = usize::from(self.start);
        quote! {
            /// SAFETY: `lexer` is valid and its backing view matches `LexerBackingView`.
            unsafe fn #name(lexer: *mut adze::lex::TsLexer) -> Option<usize> {
                static CLASSES: [u8; 256] = [#(#classes),*];
                static TRANSITIONS: [u16; #transition_count] = #transitions;
                static MATCHED: [bool; #state_count] = #matched;
                static MATCHED_AT_END: [bool; #state_count] = #matched_at_end;
                let remaining = unsafe {
                    (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer))
                };
                let mut state = #start;
                let mut last = None;
                let mut pos = 0usize;
                loop {
                    if pos >= remaining {
                        if MATCHED_AT_END[state] {
                            last = Some(pos);
                        }
                        break;
                    }
                    let byte = unsafe { lexer_byte_at_rel(lexer, pos) } as u8;
                    state = usize::from(
                        TRANSITIONS[state * #class_count + usize::from(CLASSES[usize::from(byte)])],
                    );
                    if state == 0 {
                        break;
                    }
                    if MATCHED[state] {
                        last = Some(pos);
                    }
                    pos += 1;
                }
                last
            }
        }
    }

    /// Run the tables exactly as the emitted helper does.
    #[cfg(test)]
    pub(super) fn match_len(&self, input: &[u8]) -> Option<usize> {
        let mut state = usize::from(self.start);
        let mut last = None;
        let mut pos = 0;
        loop {
            if pos >= input.len() {
                if self.matched_at_end[state] {
                    last = Some(pos);
                }
                break;
            }
            let class = usize::from(self.classes[usize::from(input[pos])]);
            state = usize::from(self.transitions[state * self.class_count + class]);
            if state == usize::from(DEAD) {
                break;
            }
            if self.matched[state] {
                last = Some(pos);
            }
            pos += 1;
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::DfaPattern;

    /// The length `regex` reports for the pattern anchored at offset zero.
    fn reference(pattern: &str, input: &[u8]) -> Option<usize> {
        regex::bytes::Regex::new(&format!(r"\A(?:{pattern})"))
            .expect("reference regex")
            .find(input)
            .map(|found| found.end())
    }

    const PATTERNS: &[&str] = &[
        r"\$\d+",
        r"[a-z]+(-[a-z]+)*",
        r"-?\d+",
        r#""(\\.|[^"\\])*""#,
        r"/\*([^*]|\*[^/])*\*/",
        r"/\*.*?\*/",
        r"(?s)/\*.*?\*/",
        r"[0-9]+[eE][0-9]+",
        r"'[^']'",
        r"[^\s,]+",
        r"\d{4}-\d{2}-\d{2}",
        r"[a-zA-Z_][a-zA-Z0-9_]*[?!]?",
        r"(true|false)",
        r"\r?\n",
        r"\p{L}+",
        r"(?i)select",
        r"\d+[a-z]*",
        r"[a-z]+\d",
        r"a|ab",
        r"(a|ab)(c|bcd)",
        r"a+?b*",
        r"0x[0-9a-f]+|0b[01]+|\d+",
        r"[^\x00-\x7f]+",
        // Whitespace followed by text is its own token, never a whitespace run.
        r"\s+or_more",
    ];

    const INPUTS: &[&str] = &[
        "",
        "$12x",
        "$",
        "ab-cd-ef-",
        "ab--cd",
        "-12",
        "-",
        "12",
        r#""a\"b" tail"#,
        r#""unterminated"#,
        "/* a * b **/ rest */",
        "/* line\nbreak */",
        "/* open",
        "12e5",
        "12e",
        "'x'",
        "'é'",
        "''",
        "a b,c",
        "2026-12-24T",
        "2026-12-2",
        "name? x",
        "name!!",
        "true",
        "falsey",
        "\r\n",
        "\n",
        "\r",
        "héllo wörld",
        "日本語 text",
        "SeLeCt",
        "selec",
        "12abc3",
        "abc1def2",
        "abc",
        "ab",
        "abcd",
        "aaab",
        "0x1fg",
        "0b102",
        " \tor_more",
        "  or_mor",
        "0",
        "é",
    ];

    #[test]
    fn test_tables_agree_with_regex_for_every_pattern_and_prefix() {
        let mut matches = 0;
        let mut refusals = 0;
        for pattern in PATTERNS {
            let lowered = DfaPattern::lower(pattern)
                .unwrap_or_else(|| panic!("{pattern} must lower to tables"));
            for input in INPUTS {
                let bytes = input.as_bytes();
                // Every suffix start, including offsets inside a UTF-8 scalar.
                for start in 0..=bytes.len() {
                    let tail = &bytes[start..];
                    let expected = reference(pattern, tail);
                    assert_eq!(
                        lowered.match_len(tail),
                        expected,
                        "{pattern} on {:?}",
                        String::from_utf8_lossy(tail)
                    );
                    match expected {
                        Some(_) => matches += 1,
                        None => refusals += 1,
                    }
                }
            }
        }
        assert!(matches > 500, "only {matches} matching cases ran");
        assert!(refusals > 500, "only {refusals} refusing cases ran");
    }

    #[test]
    fn test_leftmost_first_and_lazy_semantics_are_preserved() {
        let lower = |pattern| DfaPattern::lower(pattern).expect("lowers");
        assert_eq!(lower("a|ab").match_len(b"ab"), Some(1));
        assert_eq!(lower("ab|a").match_len(b"ab"), Some(2));
        assert_eq!(lower(r"/\*.*?\*/").match_len(b"/* a */ b */"), Some(7));
        assert_eq!(lower(r"/\*.*\*/").match_len(b"/* a */ b */"), Some(12));
        assert_eq!(lower(r"-?\d+").match_len(b"-"), None);
    }

    #[test]
    fn test_invalid_utf8_never_matches_a_unicode_class() {
        let letters = DfaPattern::lower(r"\p{L}+").expect("lowers");
        assert_eq!(letters.match_len(b"\xff"), None);
        assert_eq!(letters.match_len(b"\xc3"), None);
        assert_eq!(letters.match_len(b"a\xc3"), Some(1));
        assert_eq!(letters.match_len("aé".as_bytes()), Some(3));
    }

    #[test]
    fn test_zero_width_and_look_around_are_refused() {
        for pattern in [r"\s*", r"a?", r"\b[a-z]+\b", r"^x", r"x$", r"(?m)^x", "["] {
            assert!(DfaPattern::lower(pattern).is_none(), "{pattern}");
        }
    }

    #[test]
    fn test_oversized_automaton_is_refused_quickly() {
        let started = std::time::Instant::now();
        assert!(DfaPattern::lower(r"[01]*1[01]{14}").is_none());
        assert!(DfaPattern::lower(r"\p{L}{1,40}\d{1,40}\p{L}{1,40}").is_none());
        // Without a loop, equal states are merged first.
        assert!(DfaPattern::lower(r"[01]{1,15}1[01]{14}").is_none());
        // Generous bound: the limits stop work long before minutes pass.
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }

    #[test]
    fn test_long_list_of_words_is_merged_to_fit() {
        // Markdown has a token like this one, for the HTML entities.
        let word = |number: usize| -> String {
            let scrambled = number * 7919 % 17576;
            let letters = [scrambled % 26, scrambled / 26 % 26, scrambled / 676];
            let head: String = letters
                .iter()
                .map(|&at| char::from(b'a' + at as u8))
                .collect();
            format!("{head}acutecap;")
        };
        let words: Vec<String> = (0..1300).map(word).collect();
        let pattern = format!("&({})", words.join("|"));
        assert_eq!(DfaPattern::lower_as(&pattern, false), None);
        let lowered = DfaPattern::lower(&pattern).expect("fits when merged");
        for word in &words {
            let text = format!("&{word}x");
            assert_eq!(lowered.match_len(text.as_bytes()), Some(text.len() - 1));
        }
        assert_eq!(lowered.match_len(b"&aaaacutecap"), None);
    }

    /// Before equal states are merged, they remember which of `a` and `b` each
    /// of the last twelve characters was, although nothing depends on it.
    #[test]
    fn test_a_loop_with_many_equal_states_is_merged_to_fit() {
        let pattern = format!(
            "{}[ab]*(?:a[ab]{{11}}|b[ab]{{11}})",
            super::super::LONGEST_MATCH_PREFIX
        );
        assert_eq!(DfaPattern::lower_as(&pattern, false), None);
        let lowered = DfaPattern::lower(&pattern).expect("fits when merged");
        assert!(lowered.matched.len() < 20, "{}", lowered.matched.len());
        assert_eq!(lowered.match_len(b"abababababa"), None);
        assert_eq!(lowered.match_len(b"ababababababc"), Some(12));
        assert_eq!(lowered.match_len(&[b'b'; 100]), Some(100));
        // Here every state is of use.
        assert_eq!(DfaPattern::lower("[01]*1[01]{14}"), None);
    }

    #[test]
    fn test_counted_repetition_over_the_construction_bound_is_refused_quickly() {
        let started = std::time::Instant::now();
        // The HIR is tiny; only the compiled program is large.
        assert_eq!(DfaPattern::lower("(?:[a-z]{1000}){1000}"), None);
        assert_eq!(DfaPattern::lower(r"\pL{20000}"), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));

        let small = DfaPattern::lower("(?:[a-z]{4}-){3}x").expect("small counted pattern");
        assert_eq!(small.match_len(b"abcd-efgh-ijkl-x!"), Some(16));
        assert_eq!(small.match_len(b"abcd-efgh-ijk-x"), None);
    }

    #[test]
    fn test_unicode_letter_run_fits_the_limits() {
        let letters = DfaPattern::lower(r"\p{L}+").expect("lowers");
        assert!(letters.matched.len() <= super::MAX_STATES);
        assert_eq!(letters.match_len("añb1".as_bytes()), Some(4));
    }

    #[test]
    fn test_identical_patterns_emit_identical_tables_and_names() {
        let first = DfaPattern::lower(r"[a-z]+(-[a-z]+)*").expect("lowers");
        let second = DfaPattern::lower(r"[a-z]+(-[a-z]+)*").expect("lowers");
        assert_eq!(first, second);
        assert_eq!(first.helper().to_string(), second.helper().to_string());
        let other = DfaPattern::lower(r"[a-z]+(_[a-z]+)*").expect("lowers");
        assert_ne!(first.name(), other.name());
    }

    #[test]
    fn a_state_treats_all_bytes_of_a_run_alike() {
        let patterns = [r"[a-z]+", r"[^\n\\]*x", r"\p{L}+", "\u{10ffff}|\0|[@-Z]"];
        let lower = |pattern: &&str| DfaPattern::lower(pattern).expect(pattern);
        let automata: Vec<_> = patterns.iter().map(lower).collect();
        for left in &automata {
            for right in &automata {
                let runs = left.runs_with(right);
                assert_eq!(runs.first(), Some(&0));
                assert!(runs.is_sorted_by(|a, b| a < b));
                assert!(runs.len() < 256);
                let mut run = 0;
                for byte in 0..=u8::MAX {
                    if runs.binary_search(&byte).is_ok() {
                        run = byte;
                    }
                    for dfa in [left, right] {
                        for state in (0u16..).take(dfa.matched.len()) {
                            assert_eq!(dfa.next(state, byte), dfa.next(state, run));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_kept_automaton_is_the_same_as_a_new_one() {
        for pattern in [r"[a-z]+(_[a-z]+)*", "", "a{2,3}?"] {
            let first = DfaPattern::lower(pattern);
            assert_eq!(first, DfaPattern::lower(pattern));
            assert_eq!(first, DfaPattern::lower_as(pattern, false));
        }
    }
}
