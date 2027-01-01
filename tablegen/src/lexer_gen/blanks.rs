//! Where a token that matches white space ends the lexer's search.
//!
//! Tree-sitter reads the separators in front of a token with the automaton of
//! that token. A pattern such as `[^"]` can match the same characters. Once
//! such a token is complete, another one of the same precedence only goes on
//! if the complete one could go on too. In `"%d %d"`, a token that is one
//! blank ends the search before the second `%d`, while `[^"]` does not.
//!
//! This follows the tokens of each mode over the separators at the cursor, as
//! Tree-sitter's lexer builder does. The other matchers do the rest.

use super::dfa::{ByteSet, DfaPattern, add_byte};
use super::interference::{band, token_automaton};
use super::{LexCandidate, ModeCandidates, matched_pattern};
use adze_ir::{Grammar, SEPARATOR_PRIORITY, SymbolId};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Most states to follow in one mode. A mode with more keeps its plain search.
const MAX_STATES: usize = 64;

/// Entries of a row. Any other entry is twice the next state plus [`FIRST`],
/// and one more if the byte belongs to the token and not only to a separator.
const LEAVE: u8 = 0;
const STOP: u8 = 1;
const FIRST: usize = 2;

fn has(set: &ByteSet, byte: u8) -> bool {
    set.get(usize::from(byte / 64))
        .is_some_and(|word| word & (1 << (byte % 64)) != 0)
}

struct Automaton {
    dfa: DfaPattern,
    live: Vec<bool>,
    first: ByteSet,
}

impl Automaton {
    fn next(&self, state: u16, byte: u8) -> Option<u16> {
        let next = self.dfa.next(state, byte);
        let live = self.live.get(usize::from(next)).copied().unwrap_or(false);
        (live && !DfaPattern::is_dead(next)).then_some(next)
    }
}

/// The search over the separators in front of a token.
#[derive(PartialEq, Eq, PartialOrd, Ord, Default)]
struct Search {
    /// The token that is complete in each state, if one is.
    complete: Vec<Option<u16>>,
    /// Whether a separator is complete in each state, so that a token can begin.
    begins: Vec<bool>,
    /// What each state does on each byte.
    rows: Vec<Vec<u8>>,
}

/// The searches of all modes, each emitted once.
pub(super) struct Blanks {
    searches: Vec<Search>,
    /// The search of each mode, without and with a separator before the cursor.
    modes: BTreeMap<u16, [Option<usize>; 2]>,
}

impl Blanks {
    pub(super) fn new(
        grammar: &Grammar,
        symbol_to_index: &BTreeMap<SymbolId, usize>,
        modes: &BTreeMap<u16, ModeCandidates>,
    ) -> Self {
        let mut blanks = Self {
            searches: Vec::new(),
            modes: BTreeMap::new(),
        };
        let metadata = &grammar.lexical_metadata;
        if !metadata
            .values()
            .any(|m| m.lexical_priority == SEPARATOR_PRIORITY)
        {
            return blanks;
        }
        let automata: HashMap<u16, Automaton> = grammar
            .tokens
            .iter()
            .filter_map(|(id, token)| {
                let index = u16::try_from(*symbol_to_index.get(id)?).ok()?;
                let dfa = token_automaton(&matched_pattern(grammar, *id, token))?;
                let mut first = [0; 4];
                for byte in 0..=u8::MAX {
                    if !DfaPattern::is_dead(dfa.next(dfa.start(), byte)) {
                        add_byte(&mut first, byte);
                    }
                }
                let live = dfa.live_states();
                Some((index, Automaton { dfa, live, first }))
            })
            .collect();
        let mut known = BTreeMap::new();
        for (mode, candidates) in modes {
            let mut searches = [None; 2];
            for (separated, slot) in [false, true].into_iter().zip(&mut searches) {
                let Some(search) = follow(&candidates.eligible, &automata, separated) else {
                    continue;
                };
                // Only the plain search tells a keyword from a longer word.
                let keyword = |candidate: &LexCandidate| {
                    candidate.text_len.is_some()
                        && search.complete.contains(&Some(candidate.symbol_index))
                };
                if candidates.word_boundary.is_some() && candidates.eligible.iter().any(keyword) {
                    continue;
                }
                let next = known.len();
                *slot = Some(*known.entry(search).or_insert(next));
            }
            blanks.modes.insert(*mode, searches);
        }
        let mut searches: Vec<_> = known.into_iter().collect();
        searches.sort_by_key(|(_, index)| *index);
        blanks.searches = searches.into_iter().map(|(search, _)| search).collect();
        blanks
    }

    pub(super) fn is_empty(&self) -> bool {
        self.searches.is_empty()
    }

    /// Emit `read_blanks`, which runs the search of a mode.
    pub(super) fn generate(&self) -> TokenStream {
        let tables = self.searches.iter().enumerate().map(|(index, search)| {
            let name = format_ident!("BLANKS_{}", index);
            let mut columns: BTreeMap<Vec<u8>, u8> = BTreeMap::new();
            let mut classes = Vec::with_capacity(256);
            let mut kept = Vec::new();
            for byte in 0..256 {
                let column: Vec<u8> = search
                    .rows
                    .iter()
                    .filter_map(|row| row.get(byte).copied())
                    .collect();
                // Few states leave few different columns.
                let fresh = columns.len() as u8;
                classes.push(*columns.entry(column.clone()).or_insert_with(|| {
                    kept.push(column);
                    fresh
                }));
            }
            let width = kept.len();
            let rows = (0..search.rows.len())
                .flat_map(|row| kept.iter().filter_map(move |column| column.get(row)));
            let complete = search.complete.iter().map(|symbol| match symbol {
                Some(symbol) => quote! { Some(#symbol) },
                None => quote! { None },
            });
            let begins = &search.begins;
            quote! {
                static #name: Blanks = Blanks {
                    classes: &[#(#classes),*],
                    width: #width,
                    rows: &[#(#rows),*],
                    complete: &[#(#complete),*],
                    begins: &[#(#begins),*],
                };
            }
        });
        let arms = |separated: usize| {
            let mut modes: BTreeMap<usize, Vec<u16>> = BTreeMap::new();
            for (mode, searches) in &self.modes {
                if let Some(Some(search)) = searches.get(separated) {
                    modes.entry(*search).or_default().push(*mode);
                }
            }
            let arms = modes.into_iter().map(|(search, modes)| {
                let name = format_ident!("BLANKS_{}", search);
                quote! { #(#modes)|* => &#name, }
            });
            quote! { #(#arms)* }
        };
        let (plain, separated) = (arms(0), arms(1));
        let first = FIRST;
        quote! {
            struct Blanks {
                classes: &'static [u8; 256],
                width: usize,
                rows: &'static [u8],
                complete: &'static [Option<u16>],
                begins: &'static [bool],
            }

            #(#tables)*

            #[derive(Default)]
            struct BlanksRead {
                symbol: Option<u16>,
                start: usize,
                behind: usize,
                end: usize,
            }

            /// Follow the separators at the cursor up to the token that ends the
            /// search there, or up to the first byte that is none, or the end of
            /// the input. `start` is where a token that includes separators can
            /// begin. `behind` is the end of the last complete separator.
            ///
            /// SAFETY: as for `lexer_byte_at_rel`.
            unsafe fn read_blanks(
                lexer: *mut adze::lex::TsLexer,
                lex_state: u16,
                separated: bool,
            ) -> BlanksRead {
                let blanks: &Blanks = if separated {
                    match lex_state { #separated _ => return BlanksRead::default(), }
                } else {
                    match lex_state { #plain _ => return BlanksRead::default(), }
                };
                let mut state = 0;
                let mut read = BlanksRead::default();
                // SAFETY: as for this function.
                let remaining = unsafe {
                    (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer))
                };
                loop {
                    let complete = blanks.complete[state];
                    if blanks.begins[state] {
                        read.behind = read.end;
                    }
                    if read.end >= remaining {
                        read.symbol = complete;
                        return read;
                    }
                    let byte = unsafe { lexer_byte_at_rel(lexer, read.end) } as u8;
                    let class = usize::from(blanks.classes[usize::from(byte)]);
                    match (blanks.rows[state * blanks.width + class], complete) {
                        (0, _) => return read,
                        (1, symbol) => {
                            read.symbol = symbol;
                            return read;
                        }
                        (next, _) => {
                            state = (usize::from(next) - #first) / 2;
                            if usize::from(next) % 2 == #first % 2 {
                                read.start = read.end + 1;
                            }
                        }
                    }
                    read.end += 1;
                }
            }
        }
    }
}

/// `None` if no token of the mode can include separators, or if some
/// token has no automaton.
fn follow(
    candidates: &[LexCandidate],
    automata: &HashMap<u16, Automaton>,
    separated: bool,
) -> Option<Search> {
    struct Member<'a> {
        automaton: &'a Automaton,
        candidate: &'a LexCandidate,
        band: i32,
    }
    let members: Vec<_> = candidates
        .iter()
        .filter(|candidate| !(separated && candidate.metadata.immediate))
        .map(|candidate| {
            Some(Member {
                automaton: automata.get(&candidate.symbol_index)?,
                candidate,
                band: band(candidate.metadata.lexical_priority),
            })
        })
        .collect::<Option<_>>()?;
    let separates =
        |member: &Member<'_>| member.candidate.metadata.lexical_priority == SEPARATOR_PRIORITY;
    // Threads that begin after a separator are the same each time.
    let starts: Vec<(usize, u16)> = members
        .iter()
        .enumerate()
        .filter(|(_, member)| !member.candidate.metadata.immediate)
        .map(|(index, member)| (index, member.automaton.dfa.start()))
        .collect();
    let mut content: BTreeMap<i32, ByteSet> = BTreeMap::new();
    for member in &members {
        if !member.candidate.metadata.immediate && !separates(member) {
            let set = content.entry(member.band).or_default();
            for (into, from) in set.iter_mut().zip(&member.automaton.first) {
                *into |= from;
            }
        }
    }

    // Every token treats a byte like the one before it, unless a run begins.
    let mut runs: ByteSet = [0; 4];
    for member in &members {
        for (into, from) in runs.iter_mut().zip(member.automaton.dfa.runs()) {
            *into |= from;
        }
    }

    // A state holds the threads that did not just begin, and whether all
    // tokens begin here.
    type State = (BTreeSet<(usize, u16)>, bool);
    let mut first: State = (BTreeSet::new(), true);
    for (index, member) in members.iter().enumerate() {
        if member.candidate.metadata.immediate {
            first.0.insert((index, member.automaton.dfa.start()));
        }
    }
    let mut numbers = BTreeMap::from([(first.clone(), 0usize)]);
    let mut pending = vec![first];
    let mut search = Search::default();
    let mut shared = false;
    let mut at = 0;
    while let Some((threads, begins)) = pending.get(at).cloned() {
        at += 1;
        let complete = threads
            .iter()
            .filter_map(|(index, state)| Some((members.get(*index)?, *state)))
            .filter(|(member, state)| !separates(member) && member.automaton.dfa.matches(*state))
            .map(|(member, _)| member)
            .max_by_key(|member| {
                let candidate = member.candidate;
                (
                    member.band,
                    candidate.metadata.lexical_priority,
                    Reverse(candidate.symbol_index),
                )
            });
        shared |= complete.is_some();

        // For each byte: the band of the best token that reads it, whether a
        // separator does, and whether the complete token does.
        let mut reads = Vec::with_capacity(256);
        for byte in 0..=u8::MAX {
            if !has(&runs, byte)
                && let Some(&last) = reads.last()
            {
                reads.push(last);
                continue;
            }
            let (mut best, mut separator, mut goes_on) = (None, false, false);
            let mut note = |member: &Member<'_>| {
                if separates(member) {
                    separator = true;
                    // The complete token could begin again behind it.
                    goes_on |= complete.is_some_and(|c| !c.candidate.metadata.immediate);
                } else {
                    best = best.max(Some(member.band));
                    goes_on |= complete
                        .is_some_and(|c| c.candidate.symbol_index == member.candidate.symbol_index);
                }
            };
            for (index, state) in &threads {
                if let Some(member) = members.get(*index)
                    && member.automaton.next(*state, byte).is_some()
                {
                    note(member);
                }
            }
            if begins {
                for member in &members {
                    if (separates(member)
                        || complete.is_some_and(|c| {
                            c.candidate.symbol_index == member.candidate.symbol_index
                        }))
                        && !member.candidate.metadata.immediate
                        && has(&member.automaton.first, byte)
                    {
                        note(member);
                    }
                }
                let top = content.iter().rev().find(|(_, set)| has(set, byte));
                best = best.max(top.map(|(band, _)| *band));
            }
            reads.push((best, separator, goes_on));
        }
        let separators = reads.iter().any(|(_, separator, _)| *separator);

        let mut row = Vec::with_capacity(256);
        for (byte, (best, separator, goes_on)) in (0..=u8::MAX).zip(reads) {
            if !has(&runs, byte)
                && let Some(&last) = row.last()
            {
                row.push(last);
                continue;
            }
            let stops = complete.is_some_and(|complete| {
                let precedence = best.max(separator.then_some(0));
                match precedence.cmp(&Some(complete.band)) {
                    Ordering::Less => true,
                    Ordering::Greater => false,
                    Ordering::Equal => best.is_none() || (separators && !goes_on),
                }
            });
            if stops {
                row.push(STOP);
                continue;
            }
            if !separator {
                row.push(LEAVE);
                continue;
            }
            shared |= best.is_some();
            let mut next: State = (BTreeSet::new(), false);
            let begun = begins.then_some(&starts).into_iter().flatten();
            for (index, state) in threads.iter().chain(begun) {
                if let Some(member) = members.get(*index)
                    && let Some(state) = member.automaton.next(*state, byte)
                {
                    next.1 |= separates(member) && member.automaton.dfa.matches(state);
                    next.0.insert((*index, state));
                }
            }
            let fresh = numbers.len();
            let number = *numbers.entry(next.clone()).or_insert(fresh);
            if number == fresh {
                if fresh >= MAX_STATES {
                    return None;
                }
                pending.push(next);
            }
            row.push((2 * number + FIRST) as u8 + u8::from(best.is_some()));
        }
        search.rows.push(row);
        search.begins.push(begins);
        search
            .complete
            .push(complete.map(|member| member.candidate.symbol_index));
    }
    shared.then_some(search)
}
