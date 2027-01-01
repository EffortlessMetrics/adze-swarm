//! A lexer as tables.
//!
//! Tree-sitter writes each lexer as a C function with one `case` for a state and
//! one `if` for a transition. Here the same automaton becomes a table with a row
//! for each state. ASCII characters that no state tells apart share a column.
//! Other characters have sorted ranges, and states with the same ranges share
//! them.
//!
//! The conditions in Tree-sitter's C code differ in places from the character
//! sets they come from. For example, the code for `[^a]` misses a NUL, but takes
//! the value -1, which stands for a byte that is not UTF-8. So this module
//! rebuilds the conditions in the order of the C code and asks them.

use std::collections::BTreeSet;

use rustc_hash::FxHashMap;

use super::{
    build_tables::LARGE_CHARACTER_RANGE_COUNT,
    layout::{LayoutError, fit, small},
    nfa::CharacterSet,
    rules::Symbol,
    tables::{AdvanceAction, LexState as SourceState, LexTable},
};

/// What the lexer does with one character.
///
/// The low 15 bits are the next state. [`LexStep::SKIP`] is set if the character
/// belongs to the space before the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LexStep(pub u16);

impl LexStep {
    /// No transition: the lexer returns what it has accepted so far.
    pub const STOP: Self = Self(u16::MAX);
    /// The bit of a character before the token.
    pub const SKIP: u16 = 1 << 15;
}

/// The characters `start..=end` and what the lexer does with them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LexRange {
    /// The first character.
    pub start: i32,
    /// The last character.
    pub end: i32,
    /// What happens with them.
    pub step: LexStep,
}

/// One state of a lexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexState {
    /// The token that ends here, or [`LexState::NO_TOKEN`].
    pub accept: u16,
    /// The step at the end of the input.
    pub at_end: LexStep,
    /// The step for the value -1, a byte that is not part of a character.
    pub invalid: LexStep,
    /// How many ranges the state has.
    pub range_count: u16,
    /// The index of its first range.
    pub first_range: u32,
}

impl LexState {
    /// The state ends no token.
    pub const NO_TOKEN: u16 = u16::MAX;
}

/// A lexer. The name of each member is that in `adze_engine::generated::LexTable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexerTables {
    /// The states by number. A lex mode names the state to start from.
    pub states: Vec<LexState>,
    /// The column of each ASCII character.
    pub classes: [u8; 128],
    /// How many columns a row has.
    pub class_count: u8,
    /// The steps for ASCII characters, one row for each state.
    pub steps: Vec<LexStep>,
    /// The steps for other characters. Those of a state are sorted and disjoint.
    pub ranges: Vec<LexRange>,
}

/// Build the tables for one lexer. `number` gives the number of a token.
pub(crate) fn build(
    table: &LexTable,
    character_sets: &[(Option<Symbol>, CharacterSet)],
    number: impl Fn(Symbol) -> u16,
) -> Result<LexerTables, LayoutError> {
    let large_sets: Vec<_> = character_sets.iter().map(|(_, set)| set).collect();
    let mut lexer = LexerTables {
        states: Vec::with_capacity(table.states.len()),
        classes: [0; 128],
        class_count: 0,
        steps: Vec::new(),
        ranges: Vec::new(),
    };
    let mut rows = Vec::with_capacity(table.states.len());
    let mut known_ranges = FxHashMap::<Vec<LexRange>, u32>::default();
    for source in &table.states {
        let state = State::new(source, &large_sets);
        let (row, ranges) = state.ranges()?;
        let range_count = small(ranges.len(), "character ranges in one lexer state")?;
        let first_range = match known_ranges.get(&ranges) {
            Some(&first) => first,
            None => {
                let first = fit(lexer.ranges.len(), "character ranges", u32::MAX as usize)?;
                lexer.ranges.extend_from_slice(&ranges);
                known_ranges.insert(ranges, first);
                first
            }
        };
        lexer.states.push(LexState {
            accept: source.accept_action.map_or(LexState::NO_TOKEN, &number),
            at_end: state.step(0, true)?,
            invalid: state.step(-1, false)?,
            range_count,
            first_range,
        });
        rows.push(row);
    }

    // Characters with equal columns share one.
    let mut columns = Vec::<Vec<LexStep>>::new();
    for (c, class) in lexer.classes.iter_mut().enumerate() {
        let column: Vec<_> = rows.iter().filter_map(|row| row.get(c).copied()).collect();
        let known = columns.iter().position(|other| *other == column);
        let index = known.unwrap_or_else(|| {
            columns.push(column);
            columns.len() - 1
        });
        // There are at most 128.
        *class = index as u8;
    }
    lexer.class_count = columns.len() as u8;
    for i in 0..rows.len() {
        let row = columns.iter().filter_map(|column| column.get(i).copied());
        lexer.steps.extend(row);
    }
    Ok(lexer)
}

/// Some ranges of characters, as the C code sees them.
struct Ranges(Vec<(i32, i32)>);

impl Ranges {
    fn new(set: &CharacterSet) -> Self {
        let ranges = set.ranges();
        Self(
            ranges
                .map(|r| (*r.start() as i32, *r.end() as i32))
                .collect(),
        )
    }

    /// `set_contains`.
    fn contains(&self, c: i32) -> bool {
        let next = self.0.partition_point(|(start, _)| *start <= c);
        let last = next.checked_sub(1).and_then(|i| self.0.get(i));
        last.is_some_and(|(_, end)| c <= *end)
    }

    /// The condition for characters inside the ranges.
    fn includes(&self, c: i32, at_end: bool) -> bool {
        match self.0.first() {
            // C tests only the end of a longer range that starts at NUL.
            Some((0, end)) if c <= *end && (c == 0 || *end > 0) => !at_end,
            _ => self.contains(c),
        }
    }

    /// The condition for characters outside the ranges.
    fn excludes(&self, c: i32) -> bool {
        match self.0.first() {
            // A single NUL is compared for equality, and so is a pair.
            Some((0, end)) if *end > 1 && c <= *end => false,
            _ => !self.contains(c),
        }
    }

    fn add_borders(&self, borders: &mut BTreeSet<i32>) {
        for (start, end) in &self.0 {
            borders.extend([*start, end.saturating_add(1)]);
        }
    }
}

/// One `if` of the C code.
struct Transition {
    step: (u32, bool),
    /// The characters of a named set, and whether the end must not be reached.
    named: Option<(Ranges, bool)>,
    included: Option<Ranges>,
    excluded: Option<Ranges>,
    removed: Option<Ranges>,
}

impl Transition {
    fn matches(&self, c: i32, at_end: bool) -> bool {
        let named = (self.named.as_ref())
            .map(|(set, check_end)| !(*check_end && at_end) && set.contains(c));
        let included = self.included.as_ref().map(|set| set.includes(c, at_end));
        let excluded = self.excluded.as_ref().map(|set| set.excludes(c));
        let positive = [named, included, excluded];
        let holds = positive.iter().all(Option::is_none) || positive.contains(&Some(true));
        holds && self.removed.as_ref().is_none_or(|set| set.excludes(c))
    }
}

/// One `case` of the C code.
struct State<'a> {
    end: Option<&'a AdvanceAction>,
    /// The pairs of `ADVANCE_MAP`.
    map: Vec<(i32, u32)>,
    transitions: Vec<Transition>,
}

impl<'a> State<'a> {
    /// `add_lex_state` of `render.rs`.
    fn new(source: &'a SourceState, large_sets: &[&CharacterSet]) -> Self {
        let mut ruled_out = CharacterSet::empty();
        let is_simple = |(set, action): &(CharacterSet, AdvanceAction)| {
            action.in_main_token
                && set.ranges().all(|r| {
                    let (start, end) = (*r.start() as u32, *r.end() as u32);
                    end <= start + 1 && end <= u32::from(u16::MAX)
                })
        };
        let actions = &source.advance_actions;
        let simple = actions.iter().take_while(|entry| is_simple(entry));
        let simple_ranges: usize = simple.clone().map(|(set, _)| set.range_count()).sum();
        let simple_count = if simple_ranges >= 8 {
            simple.count()
        } else {
            0
        };
        let (simple, rest) = actions.split_at(simple_count);

        let mut map = Vec::new();
        for (set, action) in simple {
            for range in set.ranges() {
                map.extend(
                    (*range.start() as i32..=*range.end() as i32).map(|c| (c, action.state)),
                );
            }
            ruled_out = ruled_out.add(set);
        }

        let mut transitions = Vec::with_capacity(rest.len());
        for (set, action) in rest {
            let simplified = set.simplify_ignoring(&ruled_out);
            let best = best_named_set(&simplified, large_sets, &ruled_out);
            ruled_out = ruled_out.add(set);
            let (named, asserted, removed) = match best {
                Some((named, added, removed)) => (Some(named), added, removed),
                None => (None, simplified, CharacterSet::empty()),
            };
            let some = |set: &CharacterSet| (!set.is_empty()).then(|| Ranges::new(set));
            // A set with the last character is written as what is not in it.
            let negated = !asserted.is_empty() && asserted.contains(char::MAX);
            let included = if negated { None } else { some(&asserted) };
            let excluded = negated.then(|| Ranges::new(&asserted.negate().add_char('\0')));
            transitions.push(Transition {
                step: (action.state, !action.in_main_token),
                named: named.map(|set| (Ranges::new(set), set.contains('\0'))),
                included,
                excluded,
                removed: some(&removed),
            });
        }
        Self {
            end: source.eof_action.as_ref(),
            map,
            transitions,
        }
    }

    fn step(&self, c: i32, at_end: bool) -> Result<LexStep, LayoutError> {
        let end = self
            .end
            .filter(|_| at_end)
            .map(|a| (a.state, !a.in_main_token));
        let mapped = || {
            self.map
                .iter()
                .find(|(d, _)| *d == c)
                .map(|(_, s)| (*s, false))
        };
        let tested = || {
            let mut transitions = self.transitions.iter();
            transitions.find(|t| t.matches(c, at_end)).map(|t| t.step)
        };
        let Some((state, skip)) = end.or_else(mapped).or_else(tested) else {
            return Ok(LexStep::STOP);
        };
        let state = state as usize;
        // The last number would be `STOP`.
        let limit = usize::from(LexStep::SKIP) - 2;
        if state > limit {
            return Err(LayoutError::new("lexer states", state, limit));
        }
        Ok(LexStep(state as u16 | if skip { LexStep::SKIP } else { 0 }))
    }

    /// The steps for ASCII characters, and the ranges of all others.
    fn ranges(&self) -> Result<(Vec<LexStep>, Vec<LexRange>), LayoutError> {
        let row = (0..128).map(|c| self.step(c, false));
        let row = row.collect::<Result<Vec<_>, _>>()?;

        let mut borders = BTreeSet::from([128]);
        for (c, _) in &self.map {
            borders.extend([*c, *c + 1]);
        }
        for transition in &self.transitions {
            let named = transition.named.as_ref().map(|(set, _)| set);
            let sets = [
                &transition.included,
                &transition.excluded,
                &transition.removed,
            ];
            for set in named.into_iter().chain(sets.into_iter().flatten()) {
                set.add_borders(&mut borders);
            }
        }
        // Between two borders no condition changes.
        let starts: Vec<_> = borders.range(128..).copied().collect();
        let ends = starts.iter().skip(1).map(|next| next - 1).chain([i32::MAX]);
        let mut ranges = Vec::<LexRange>::new();
        for (&start, end) in starts.iter().zip(ends) {
            let step = self.step(start, false)?;
            if step == LexStep::STOP {
                continue;
            }
            match ranges.last_mut() {
                Some(last) if last.step == step && last.end + 1 == start => last.end = end,
                _ => ranges.push(LexRange { start, end, step }),
            }
        }
        Ok((row, ranges))
    }
}

/// The named set that leaves the fewest ranges to test by themselves, with the
/// characters to add to it and to remove from it.
fn best_named_set<'a>(
    characters: &CharacterSet,
    large_sets: &[&'a CharacterSet],
    ruled_out: &CharacterSet,
) -> Option<(&'a CharacterSet, CharacterSet, CharacterSet)> {
    if characters.range_count() < LARGE_CHARACTER_RANGE_COUNT {
        return None;
    }
    let mut best: Option<(&CharacterSet, CharacterSet, CharacterSet)> = None;
    for &set in large_sets {
        let mut added = characters.clone();
        let mut removed = set.clone();
        if added.remove_intersection(&mut removed).is_empty() {
            continue;
        }
        let added = added.simplify_ignoring(ruled_out);
        let removed = removed.simplify_ignoring(ruled_out);
        let count = added.range_count() + removed.range_count();
        if count >= characters.range_count() {
            continue;
        }
        let best_count = best
            .as_ref()
            .map(|(_, a, r)| a.range_count() + r.range_count());
        if best_count.is_some_and(|best| best < count) {
            continue;
        }
        best = Some((set, added, removed));
    }
    best
}
