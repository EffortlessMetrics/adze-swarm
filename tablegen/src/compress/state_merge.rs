//! Merge compatible parser states when a table is too large to encode.
//!
//! The automaton builder produces canonical LR(1) states. The same syntax
//! inside `( )`, `[ ]` and `{ }` becomes separate states that differ only in
//! which closing token ends a reduction. A grammar for a whole language can
//! then exceed the 16-bit row offsets of the native tables.
//!
//! Merging keeps the accepted language. Two states are combined only if they
//! shift the same terminals, have the same gotos and can finish the same
//! rules, and if every action they share is the same after merging. The
//! combined state may run a reduction before it reports a syntax error that a
//! canonical state would report at once. It never shifts the offending token,
//! so the error position is unchanged. Precedence was already applied, so its
//! decisions carry over unchanged.
//!
//! The generated lexer only looks for tokens that a state can use. A merged
//! state can use more of them, so a token is added only if it can never win
//! over a token that the state already used. If the table has a conflict,
//! several stacks can be active and they share the chosen token. The added
//! token must then never win over any token of the grammar.
//!
//! Tables that fit are returned unchanged.

use std::collections::{BTreeMap, BTreeSet};

use adze_glr_core::{Action, GotoIndexing, ParseTable, build_lex_modes_from_usable_lookahead};
use adze_ir::{Grammar, StateId, SymbolId, TokenPattern};
use regex_syntax::hir::{Class, ClassUnicode, ClassUnicodeRange, Hir, HirKind};

/// Return `table` unchanged if its rows fit the native offsets. Otherwise
/// merge its compatible states and rebuild the lexer modes.
///
/// The result can still be too large. Compression reports that case.
#[must_use]
pub fn merge_states_to_fit(grammar: &Grammar, table: ParseTable) -> ParseTable {
    if fits(&table) {
        table
    } else {
        merge_compatible_states(grammar, table)
    }
}

/// Whether both row offset columns stay within `u16`.
fn fits(table: &ParseTable) -> bool {
    let limit = usize::from(u16::MAX);
    let actions: usize = table.action_table.iter().flatten().map(Vec::len).sum();
    // The goto codec writes a run of equal targets as one or two entries.
    let gotos: usize = table
        .goto_table
        .iter()
        .flat_map(|row| row.chunk_by(|a, b| a == b))
        .map(|run| if run.len() > 2 { 1 } else { run.len() })
        .sum();
    actions <= limit && gotos <= limit
}

/// The occupied cells of one state.
struct SparseState<'a> {
    actions: Vec<(usize, &'a [Action])>,
    gotos: Vec<(usize, StateId)>,
}

/// Facts that must be equal before two states are compared cell by cell.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Shape {
    shifts: Vec<usize>,
    gotos: Vec<usize>,
    reductions: BTreeSet<u16>,
    accepts: bool,
    externals: Vec<bool>,
}

fn merge_compatible_states(grammar: &Grammar, mut table: ParseTable) -> ParseTable {
    let count = table.action_table.len();
    let lexical = LexicalOverlap::new(grammar, &table);
    // Later stages report an extra that does not name tokens.
    let Ok(extras) = crate::lexical_abi::extra_tokens(grammar) else {
        return table;
    };
    let extras = extras
        .iter()
        .filter_map(|symbol| table.symbol_to_index.get(symbol).copied())
        .collect();
    let groups = {
        let states: Vec<_> = table
            .action_table
            .iter()
            .zip(&table.goto_table)
            .map(|(actions, gotos)| SparseState {
                actions: actions
                    .iter()
                    .enumerate()
                    .filter(|(_, cell)| !cell.is_empty())
                    .map(|(column, cell)| (column, cell.as_slice()))
                    .collect(),
                gotos: gotos
                    .iter()
                    .enumerate()
                    .filter(|(_, target)| target.0 != 0)
                    .map(|(column, target)| (column, *target))
                    .collect(),
            })
            .collect();
        partition(&states, &table, &lexical, &extras)
    };
    if groups.len() == count {
        return table;
    }

    let mut target = vec![StateId(0); count];
    for (id, members) in groups.iter().enumerate() {
        for &member in members {
            if let Some(slot) = target.get_mut(member) {
                // There are fewer groups than states, which already fit.
                *slot = StateId(id as u16);
            }
        }
    }
    let renumber = |state: StateId| target.get(usize::from(state.0)).copied().unwrap_or(state);

    let direct = matches!(table.goto_indexing, GotoIndexing::DirectSymbolId);
    let nonterminals: BTreeSet<_> = table
        .nonterminal_to_index
        .iter()
        .map(|(symbol, &column)| {
            if direct {
                usize::from(symbol.0)
            } else {
                column
            }
        })
        .collect();
    let mut action_table = Vec::with_capacity(groups.len());
    let mut goto_table = Vec::with_capacity(groups.len());
    let mut external_scanner_states = Vec::new();
    for members in &groups {
        let Some((&first, rest)) = members.split_first() else {
            continue;
        };
        let mut row = take_row(&mut table.action_table, first);
        for &member in rest {
            for (cell, other) in row
                .iter_mut()
                .zip(take_row(&mut table.action_table, member))
            {
                if cell.is_empty() {
                    *cell = other;
                }
            }
        }
        for action in row.iter_mut().flatten() {
            renumber_action(action, &renumber);
        }
        action_table.push(row);
        let mut gotos = take_row(&mut table.goto_table, first);
        for (column, state) in gotos.iter_mut().enumerate() {
            // The builder also records shifts here. The action table already
            // holds them, and gotos are only read for nonterminals.
            *state = if nonterminals.contains(&column) {
                renumber(*state)
            } else {
                StateId(0)
            };
        }
        goto_table.push(gotos);
        if let Some(externals) = table.external_scanner_states.get(first) {
            external_scanner_states.push(externals.clone());
        }
    }

    table.lex_modes =
        build_lex_modes_from_usable_lookahead(&action_table, &external_scanner_states);
    table.initial_state = renumber(table.initial_state);
    table.state_count = groups.len();
    table.action_table = action_table;
    table.goto_table = goto_table;
    table.external_scanner_states = external_scanner_states;
    table
}

fn take_row<T: Default>(rows: &mut [T], index: usize) -> T {
    rows.get_mut(index).map(std::mem::take).unwrap_or_default()
}

/// Split same-shaped states until every pair in a group is compatible.
/// Groups are ordered by their first state, so the initial state stays zero.
fn partition(
    states: &[SparseState<'_>],
    table: &ParseTable,
    lexical: &LexicalOverlap,
    extras: &BTreeSet<usize>,
) -> Vec<Vec<usize>> {
    let mut shapes: BTreeMap<Shape, Vec<usize>> = BTreeMap::new();
    let mut groups = Vec::new();
    for (id, state) in states.iter().enumerate() {
        // A goto of zero means "no transition", so nothing may join state 0.
        // The runtime skips an extra when its shift returns to the same state.
        // Merging must not give a real shift of such a token that form.
        let shifts_extra = state.actions.iter().any(|(column, cell)| {
            extras.contains(column)
                && cell
                    .iter()
                    .any(|action| *action != Action::Shift(StateId(id as u16)))
        });
        if id == 0 || StateId(id as u16) == table.initial_state || shifts_extra {
            groups.push(vec![id]);
            continue;
        }
        let externals = table
            .external_scanner_states
            .get(id)
            .cloned()
            .unwrap_or_default();
        shapes.entry(shape(state, externals)).or_default().push(id);
    }
    groups.extend(shapes.into_values());

    // Splitting one group can separate the targets of another, so repeat
    // until every group is stable. Each round only adds groups.
    let mut group_of = vec![0usize; states.len()];
    loop {
        for (group, members) in groups.iter().enumerate() {
            for &member in members {
                if let Some(slot) = group_of.get_mut(member) {
                    *slot = group;
                }
            }
        }
        let before = groups.len();
        groups = groups
            .into_iter()
            .flat_map(|members| split(members, states, &group_of, lexical))
            .collect();
        if groups.len() == before {
            break;
        }
    }
    groups.sort_unstable();
    groups
}

/// Move each state that disagrees with an earlier one to a new group.
fn split(
    members: Vec<usize>,
    states: &[SparseState<'_>],
    group_of: &[usize],
    lexical: &LexicalOverlap,
) -> Vec<Vec<usize>> {
    let mut groups = Vec::new();
    let mut remaining = members;
    while !remaining.is_empty() {
        let mut kept: Vec<(usize, &SparseState<'_>)> = Vec::new();
        let mut moved = Vec::new();
        for id in remaining {
            let Some(state) = states.get(id) else {
                continue;
            };
            if kept
                .iter()
                .all(|(_, other)| compatible(other, state, group_of, lexical))
            {
                kept.push((id, state));
            } else {
                moved.push(id);
            }
        }
        groups.push(kept.into_iter().map(|(id, _)| id).collect());
        remaining = moved;
    }
    groups
}

fn shape(state: &SparseState<'_>, externals: Vec<bool>) -> Shape {
    fn visit(action: &Action, shifts: &mut bool, shape: &mut Shape) {
        match action {
            Action::Shift(_) => *shifts = true,
            Action::Reduce(rule) => {
                shape.reductions.insert(rule.0);
            }
            Action::Accept => shape.accepts = true,
            Action::Fork(branches) => {
                for branch in branches {
                    visit(branch, shifts, shape);
                }
            }
            _ => {}
        }
    }
    let mut result = Shape {
        shifts: Vec::new(),
        gotos: state.gotos.iter().map(|(column, _)| *column).collect(),
        reductions: BTreeSet::new(),
        accepts: false,
        externals,
    };
    for (column, cell) in &state.actions {
        let mut shifts = false;
        for action in *cell {
            visit(action, &mut shifts, &mut result);
        }
        if shifts {
            result.shifts.push(*column);
        }
    }
    result
}

fn compatible(
    left: &SparseState<'_>,
    right: &SparseState<'_>,
    group_of: &[usize],
    lexical: &LexicalOverlap,
) -> bool {
    let same = |a: StateId, b: StateId| {
        a == b
            || group_of
                .get(usize::from(a.0))
                .is_some_and(|group| Some(group) == group_of.get(usize::from(b.0)))
    };
    // Equal shapes already guarantee equal goto columns.
    if left
        .gotos
        .iter()
        .zip(&right.gotos)
        .any(|((_, a), (_, b))| !same(*a, *b))
    {
        return false;
    }
    let mut only_left = Vec::new();
    let mut only_right = Vec::new();
    let mut a = left.actions.iter().peekable();
    let mut b = right.actions.iter().peekable();
    loop {
        match (a.peek(), b.peek()) {
            (None, None) => break,
            (Some((x, _)), Some((y, _))) if x == y => {
                let (Some((_, x)), Some((_, y))) = (a.next(), b.next()) else {
                    break;
                };
                if !same_actions(x, y, &same) {
                    return false;
                }
            }
            (Some((x, _)), other) if other.is_none_or(|(y, _)| x < y) => {
                only_left.push(*x);
                a.next();
            }
            _ => {
                if let Some((y, _)) = b.next() {
                    only_right.push(*y);
                }
            }
        }
    }
    let independent = |added: &[usize], state: &SparseState<'_>| {
        added.iter().all(|&column| {
            !lexical.can_displace_shared(column)
                && state
                    .actions
                    .iter()
                    .all(|(other, _)| !lexical.can_displace(column, *other))
        })
    };
    independent(&only_left, right) && independent(&only_right, left)
}

fn same_actions(
    left: &[Action],
    right: &[Action],
    same: &impl Fn(StateId, StateId) -> bool,
) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|pair| match pair {
            (Action::Shift(a), Action::Shift(b)) => same(*a, *b),
            (Action::Fork(a), Action::Fork(b)) => same_actions(a, b, same),
            (a, b) => a == b,
        })
}

fn renumber_action(action: &mut Action, renumber: &impl Fn(StateId) -> StateId) {
    match action {
        Action::Shift(state) => *state = renumber(*state),
        Action::Fork(branches) => {
            for branch in branches {
                renumber_action(branch, renumber);
            }
        }
        _ => {}
    }
}

/// What each terminal column can match.
struct LexicalOverlap {
    /// `None` for a column whose pattern is unknown.
    tokens: Vec<Option<TokenStart>>,
    /// Columns that only the external scanner produces.
    externals: BTreeSet<usize>,
    /// Columns that another active stack may need. Empty for a table without
    /// conflicts, where only one stack exists.
    shared: Vec<usize>,
}

struct TokenStart {
    /// Every character that can begin a match.
    first: ClassUnicode,
    /// Bytes that every match begins with.
    prefix: Vec<u8>,
    min_len: usize,
    /// A literal matches exactly its prefix.
    literal: bool,
}

impl LexicalOverlap {
    fn new(grammar: &Grammar, table: &ParseTable) -> Self {
        let mut tokens: Vec<_> = (0..table.symbol_count).map(|_| None).collect();
        let mut set = |symbol: &SymbolId, start: Option<TokenStart>| {
            if let Some(slot) = table
                .symbol_to_index
                .get(symbol)
                .and_then(|&column| tokens.get_mut(column))
            {
                *slot = start;
            }
        };
        for (symbol, token) in &grammar.tokens {
            set(symbol, TokenStart::new(&token.pattern));
        }
        // The end of input is not lexed and cannot hide another token.
        set(
            &table.eof_symbol,
            Some(TokenStart {
                first: ClassUnicode::empty(),
                prefix: Vec::new(),
                min_len: 0,
                literal: false,
            }),
        );
        let externals = grammar
            .externals
            .iter()
            .map(|external| external.symbol_id)
            .filter(|symbol| !grammar.tokens.contains_key(symbol))
            .filter_map(|symbol| table.symbol_to_index.get(&symbol).copied())
            .collect();
        let conflicted = table
            .action_table
            .iter()
            .flatten()
            .any(|cell| cell.len() > 1 || matches!(cell.first(), Some(Action::Fork(_))));
        let shared = if conflicted {
            (0..table.terminal_boundary()).collect()
        } else {
            Vec::new()
        };
        Self {
            tokens,
            externals,
            shared,
        }
    }

    /// Whether `added` could take input from a token of another active stack.
    fn can_displace_shared(&self, added: usize) -> bool {
        self.shared
            .iter()
            .any(|&present| present != added && self.can_displace(added, present))
    }

    /// Whether adding the token in column `added` to a state could change what
    /// the lexer returns where the token in column `present` matches now.
    /// The longest match wins, so a shorter token never displaces it.
    ///
    /// The external scanner runs before the lexer, and states only merge when
    /// it may return the same tokens in both, so no added token hides one.
    fn can_displace(&self, added: usize, present: usize) -> bool {
        if self.externals.contains(&present) && !self.externals.contains(&added) {
            return false;
        }
        let (Some(Some(added)), Some(Some(present))) =
            (self.tokens.get(added), self.tokens.get(present))
        else {
            return true;
        };
        if added.literal && added.prefix.len() < present.min_len {
            return false;
        }
        if !added.prefix.starts_with(&present.prefix) && !present.prefix.starts_with(&added.prefix)
        {
            return false;
        }
        let mut shared = added.first.clone();
        shared.intersect(&present.first);
        !shared.ranges().is_empty()
    }
}

impl TokenStart {
    /// `None` means that the pattern could match anything.
    fn new(pattern: &TokenPattern) -> Option<Self> {
        let hir = match pattern {
            TokenPattern::String(text) => Hir::literal(text.as_bytes()),
            TokenPattern::Regex(regex) => regex_syntax::Parser::new().parse(regex).ok()?,
        };
        let mut first = ClassUnicode::empty();
        if add_first_characters(&hir, &mut first)? {
            return None;
        }
        if crate::lexer_gen::is_unicode_identifier(pattern) {
            // The generated matcher admits `_` and approximates the Unicode
            // classes above ASCII.
            first.push(ClassUnicodeRange::new('_', '_'));
            first.push(ClassUnicodeRange::new('\u{80}', char::MAX));
        }
        Some(Self {
            first,
            prefix: literal_prefix(&hir),
            min_len: hir.properties().minimum_len()?,
            literal: matches!(hir.kind(), HirKind::Literal(_)),
        })
    }
}

fn literal_prefix(hir: &Hir) -> Vec<u8> {
    match hir.kind() {
        HirKind::Literal(literal) => literal.0.to_vec(),
        HirKind::Capture(capture) => literal_prefix(&capture.sub),
        HirKind::Concat(parts) => parts.first().map(literal_prefix).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Add the possible first characters of `hir`. Return whether it can match
/// nothing, or `None` if a match need not be valid UTF-8.
fn add_first_characters(hir: &Hir, first: &mut ClassUnicode) -> Option<bool> {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => Some(true),
        HirKind::Literal(literal) => {
            let start = std::str::from_utf8(&literal.0).ok()?.chars().next()?;
            first.push(ClassUnicodeRange::new(start, start));
            Some(false)
        }
        HirKind::Class(Class::Unicode(class)) => {
            first.union(class);
            Some(false)
        }
        HirKind::Class(Class::Bytes(_)) => None,
        HirKind::Repetition(repetition) => {
            let empty = add_first_characters(&repetition.sub, first)?;
            Some(empty || repetition.min == 0)
        }
        HirKind::Capture(capture) => add_first_characters(&capture.sub, first),
        HirKind::Concat(parts) => {
            for part in parts {
                if !add_first_characters(part, first)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        HirKind::Alternation(choices) => {
            let mut empty = false;
            for choice in choices {
                empty |= add_first_characters(choice, first)?;
            }
            Some(empty)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    fn table(grammar: &mut Grammar) -> ParseTable {
        grammar.normalize();
        let sets = FirstFollowSets::compute(grammar).expect("first and follow sets");
        build_lr1_automaton(grammar, &sets)
            .expect("automaton")
            .with_detected_goto_indexing()
    }

    /// The reductions of a deterministic parse, or the position of the token
    /// that was refused.
    fn run(table: &ParseTable, input: &[SymbolId]) -> Result<Vec<u16>, usize> {
        let mut stack = vec![table.initial_state];
        let mut position = 0;
        let mut reductions = Vec::new();
        loop {
            let symbol = input.get(position).copied().unwrap_or(table.eof_symbol);
            let state = *stack.last().expect("a parse keeps its first state");
            match table.actions(state, symbol) {
                [Action::Shift(next)] => {
                    stack.push(*next);
                    position += 1;
                }
                [Action::Reduce(rule)] => {
                    let production = &table.rules[usize::from(rule.0)];
                    stack.truncate(stack.len() - usize::from(production.rhs_len));
                    let base = *stack.last().expect("a parse keeps its first state");
                    stack.push(table.goto(base, production.lhs).expect("goto"));
                    reductions.push(rule.0);
                }
                [Action::Accept] => return Ok(reductions),
                [] => return Err(position),
                other => panic!("conflicting cell {other:?}"),
            }
        }
    }

    fn assert_same_parses(grammar: &Grammar, before: &ParseTable, after: &ParseTable, len: u32) {
        let tokens: Vec<_> = grammar.tokens.keys().copied().collect();
        let mut accepted = 0;
        for length in 0..=len {
            for mut code in 0..tokens.len().pow(length) {
                let input: Vec<_> = (0..length)
                    .map(|_| {
                        let token = tokens[code % tokens.len()];
                        code /= tokens.len();
                        token
                    })
                    .collect();
                let expected = run(before, &input);
                assert_eq!(run(after, &input), expected, "{input:?}");
                accepted += usize::from(expected.is_ok());
            }
        }
        assert!(accepted > 1, "the inputs must include complete programs");
    }

    /// `after_first` and `after_second` follow the same nested syntax.
    fn two_contexts(after_first: (&str, &str), after_second: (&str, &str)) -> Grammar {
        GrammarBuilder::new("contexts")
            .token("p", "<")
            .token("q", ">")
            .token("n", "[0-9]+")
            .token("+", "+")
            .token(after_first.0, after_first.1)
            .token(after_second.0, after_second.1)
            .rule("s", vec!["p", "sum", after_first.0])
            .rule("s", vec!["q", "sum", after_second.0])
            .rule("sum", vec!["sum", "+", "n"])
            .rule("sum", vec!["n"])
            .start("s")
            .build()
    }

    #[test]
    fn test_merge_repeated_context_keeps_every_parse_and_error_position() {
        let mut grammar = two_contexts((")", ")"), ("]", "]"));
        let before = table(&mut grammar);
        let after = merge_compatible_states(&grammar, before.clone());
        assert!(after.state_count < before.state_count);
        assert_eq!(after.action_table.len(), after.state_count);
        assert_eq!(after.goto_table.len(), after.state_count);
        assert_eq!(after.lex_modes.len(), after.state_count);
        assert_same_parses(&grammar, &before, &after, 6);
    }

    #[test]
    fn test_merge_token_that_could_win_in_the_lexer_keeps_states_apart() {
        // After the sum one context reads `in`, the other any word. A shared
        // state would offer both, and `in` could no longer be a plain word.
        let mut grammar = two_contexts(("in", "in"), ("word", "[a-z]+"));
        let before = table(&mut grammar);
        let after = merge_compatible_states(&grammar, before.clone());
        assert_eq!(after.state_count, before.state_count);
    }

    #[test]
    fn test_merge_table_within_native_limits_is_unchanged() {
        let mut grammar = two_contexts((")", ")"), ("]", "]"));
        let before = table(&mut grammar);
        let after = merge_states_to_fit(&grammar, before.clone());
        assert_eq!(after.action_table, before.action_table);
        assert_eq!(after.goto_table, before.goto_table);
    }

    #[test]
    fn test_displacement_follows_the_longest_match_rule() {
        let mut grammar = GrammarBuilder::new("overlap")
            .token("minus", "-")
            .token("decrement", "--")
            .token("word", "[a-z]+")
            .token("if", "if")
            .token("text", r"`[^`]*")
            .external("newline")
            .external("indent")
            .rule(
                "s",
                vec![
                    "minus",
                    "decrement",
                    "word",
                    "if",
                    "text",
                    "newline",
                    "indent",
                ],
            )
            .start("s")
            .build();
        let table = table(&mut grammar);
        let overlap = LexicalOverlap::new(&grammar, &table);
        let column = |name: &str| {
            let (symbol, _) = grammar
                .tokens
                .iter()
                .find(|(_, token)| token.name == name)
                .expect("declared token");
            table.symbol_to_index[symbol]
        };
        let displaces = |added, present| overlap.can_displace(column(added), column(present));
        assert!(displaces("decrement", "minus"));
        assert!(!displaces("minus", "decrement"));
        assert!(displaces("word", "if"));
        assert!(displaces("if", "word"));
        assert!(!displaces("text", "word"));
        assert!(!displaces("word", "minus"));
        // The scanner runs before the lexer. What it reads is unknown.
        let scanned = |name: &str| {
            let external = grammar.externals.iter().find(|token| token.name == name);
            table.symbol_to_index[&external.expect("declared external").symbol_id]
        };
        assert!(!overlap.can_displace(column("word"), scanned("newline")));
        assert!(overlap.can_displace(scanned("newline"), column("word")));
        assert!(overlap.can_displace(scanned("indent"), scanned("newline")));
        // An unknown column has no known pattern.
        assert!(overlap.can_displace(table.symbol_count, column("minus")));
    }

    /// Parse `input` with the streaming driver. In each mode the lexer offers
    /// the tokens that a state of the mode can use, like the generated one.
    fn stream(grammar: &Grammar, table: &ParseTable, input: &str) -> bool {
        let lexer = |input: &str, position: usize, mode: adze_glr_core::LexMode| {
            let state = table.lex_modes.iter().position(|known| *known == mode)?;
            let rest = &input[position..];
            let mut best: Option<(usize, usize, SymbolId)> = None;
            for (&symbol, token) in &grammar.tokens {
                let column = table.symbol_to_index[&symbol];
                if table.action_table[state][column].is_empty() {
                    continue;
                }
                let length = match &token.pattern {
                    TokenPattern::String(text) => rest.starts_with(text).then_some(text.len()),
                    TokenPattern::Regex(_) => {
                        crate::lexer_gen::unicode_ident_match_len(rest.as_bytes())
                    }
                };
                let Some(length) = length else { continue };
                if best.is_none_or(|(known, order, _)| {
                    length > known || (length == known && column < order)
                }) {
                    best = Some((length, column, symbol));
                }
            }
            best.map(|(length, _, symbol)| adze_glr_core::ts_lexer::NextToken {
                kind: u32::from(symbol.0),
                start: position as u32,
                end: (position + length) as u32,
            })
        };
        type NoScanner = fn(
            &str,
            usize,
            &[bool],
            adze_glr_core::LexMode,
        ) -> Option<adze_glr_core::ts_lexer::NextToken>;
        // The driver repairs small errors, so success alone proves little.
        fn clean(view: &dyn adze_glr_core::ForestView, node: u32) -> bool {
            let errors = view.error_meta(node);
            !errors.missing
                && !errors.is_error
                && errors.cost == 0
                && view.best_children(node).iter().all(|&id| clean(view, id))
        }
        adze_glr_core::Driver::new(table)
            .parse_streaming(input, lexer, None::<NoScanner>)
            .is_ok_and(|forest| {
                let view = forest.view();
                !view.roots().is_empty() && view.roots().iter().all(|&root| clean(view, root))
            })
    }

    #[test]
    fn test_merge_unicode_identifier_cannot_take_an_underscore_token() {
        // The generated matcher admits `_` first, although XID_Start does not.
        let mut grammar = GrammarBuilder::new("underscore")
            .token("p", "p")
            .token("q", "q")
            .token("n", "n")
            .token("_", "_")
            .token("x", "x")
            .token("!", "!")
            .token("?", "?")
            .token("id", r"\p{XID_Start}\p{XID_Continue}*")
            .rule("s", vec!["p", "first", "_", "x"])
            .rule("s", vec!["p", "second", "!"])
            .rule("s", vec!["q", "first", "?"])
            .rule("s", vec!["q", "second", "id"])
            .rule("first", vec!["n"])
            .rule("second", vec!["n"])
            .start("s")
            .build();
        let before = table(&mut grammar);
        let after = merge_compatible_states(&grammar, before.clone());
        for input in ["pn_x", "pn!", "qn?", "qnword"] {
            assert!(stream(&grammar, &before, input), "canonical {input}");
            assert!(stream(&grammar, &after, input), "merged {input}");
        }
    }

    #[test]
    fn test_merge_keeps_tokens_of_other_active_stacks() {
        // Both readings of `p` are active at `b`. Offering `bc` to one of them
        // would take the token that the other needs.
        let mut grammar = GrammarBuilder::new("stacks")
            .token("p", "p")
            .token("q", "q")
            .token("n", "n")
            .token("a", "a")
            .token("b", "b")
            .token("c", "c")
            .token("bc", "bc")
            .rule("s", vec!["u", "first", "a"])
            .rule("s", vec!["q", "first", "bc"])
            .rule("s", vec!["v", "second", "b", "c"])
            .rule("u", vec!["p"])
            .rule("v", vec!["p"])
            .rule("first", vec!["n"])
            .rule("second", vec!["n"])
            .start("s")
            .build();
        let before = table(&mut grammar);
        let after = merge_compatible_states(&grammar, before.clone());
        for input in ["pna", "qnbc", "pnbc"] {
            assert!(stream(&grammar, &before, input), "canonical {input}");
            assert!(stream(&grammar, &after, input), "merged {input}");
        }
    }

    #[test]
    fn test_merge_keeps_gotos_that_are_indexed_by_symbol() {
        // The start symbol is declared first, so its direct column is also
        // the number of a terminal column.
        let mut grammar = GrammarBuilder::new("contexts")
            .rule("s", vec!["p", "sum", ")"])
            .rule("s", vec!["q", "sum", "]"])
            .rule("sum", vec!["sum", "+", "n"])
            .rule("sum", vec!["n"])
            .token("p", "<")
            .token("q", ">")
            .token("n", "[0-9]+")
            .token("+", "+")
            .token(")", ")")
            .token("]", "]")
            .start("s")
            .build();
        let before = table(&mut grammar).remap_goto_to_direct_symbol_id();
        let start = grammar.start_symbol().expect("declared start");
        assert!(usize::from(start.0) < before.terminal_boundary());
        let after = merge_compatible_states(&grammar, before.clone());
        assert!(after.state_count < before.state_count);
        assert_same_parses(&grammar, &before, &after, 4);
    }
}
