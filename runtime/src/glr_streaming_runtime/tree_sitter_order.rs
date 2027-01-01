//! Choose between unranked readings as Tree-sitter does.
//!
//! When two readings have the same dynamic precedence, Tree-sitter keeps the
//! one whose stack was in front when the two joined. If they differ in the
//! number of children, it keeps the smaller node. The first case depends on
//! how its loop orders the stacks, and no rule over two finished trees
//! reproduces it. Authors of published grammars test against that choice, so
//! this module replays the loop over the tokens of a finished parse.
//!
//! The replay needs no lexer and no recovery. Its tree is only a preference
//! among readings that already tie, so a replay that fails costs nothing but
//! the preference. The comments name the functions of Tree-sitter's
//! `parser.c` and `stack.c` that each step follows.

use super::{ERROR_SYMBOL, ExtraReader, SkippedExtras, fields_for_production};
use crate::pure_parser::TSLanguage;
use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{Action, Forest, LexMode, ParseTable};
use adze_ir::{ExternalToken, RuleId, StateId, SymbolId};
use smallvec::{SmallVec, smallvec};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub(super) mod live;
mod rows;

/// `MAX_VERSION_COUNT`: stacks that survive a token.
const MAX_STACKS: usize = 6;
/// `MAX_VERSION_COUNT_OVERFLOW`: more stacks allowed within one token.
const MAX_EXTRA_STACKS: usize = 4;
/// `MAX_LINK_COUNT`: ways down from one stack node.
const MAX_LINKS: usize = 8;
/// `MAX_ITERATOR_COUNT`: paths followed by one reduction.
const MAX_PATHS: usize = 64;
/// Subtrees per token before the replay gives up.
const MAX_TREES_PER_TOKEN: usize = 1 << 10;
/// Subtrees in a long input before the replay gives up, plus
/// [`MAX_AVERAGE_TREES`] for each token. One place that needs many cannot use
/// up what the rest of the input leaves over.
const MAX_TREES: usize = 1 << 20;
/// Subtrees that an ordinary token may need.
const MAX_AVERAGE_TREES: usize = 1 << 5;
/// Steps per token before the replay gives up. Stacks and trees share parts,
/// so a walk over them can meet the same part again and again. Tokens without
/// text can even make stacks that lead back to themselves.
const MAX_STEPS_PER_TOKEN: usize = 1 << 12;

/// Symbol and byte span of a forest node.
pub(super) type NodeKey = (u32, u32, u32);

/// What a derivation has in common with Tree-sitter's choice for its node. A
/// joined state reduces by the rule of one twin, so the names alone can differ.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fit {
    None,
    Children,
    /// The same children with the same fields and aliases.
    Names,
}

/// What Tree-sitter's states have in common with those of the table.
#[derive(Clone, Copy)]
pub(super) struct PrimaryStates {
    /// For each state, the first one that Tree-sitter would not tell apart.
    pub(super) first: &'static [u16],
    /// For each state, the number of trees on top of a stack that Tree-sitter
    /// would have different states for if their symbols differ. May be empty.
    pub(super) counted: &'static [u16],
}

/// The parse that Tree-sitter would keep.
pub(super) struct TreeSitterOrder<'a> {
    language: &'static TSLanguage,
    table: &'a ParseTable,
    /// The rule and children of each node. The children leave out extras,
    /// which have the same place in any node over the same children.
    nodes: HashMap<NodeKey, (RuleId, Vec<NodeKey>)>,
}

impl<'a> TreeSitterOrder<'a> {
    /// Replay the parse that produced `root`.
    pub(super) fn new(
        forest: &Forest,
        root: u32,
        language: &'static TSLanguage,
        table: &'a ParseTable,
        primary_states: PrimaryStates,
        extras: &'a SkippedExtras,
    ) -> Option<Self> {
        let tokens = Tokens::new(forest, root, table, extras)?;
        let mut replay = Self::replay(language, table, primary_states, tokens);
        let tree = replay.run()?;
        let nodes = replay.nodes_below(tree)?;
        Some(Self {
            language,
            table,
            nodes,
        })
    }

    fn replay<S: Source>(
        language: &'static TSLanguage,
        table: &'a ParseTable,
        primary_states: PrimaryStates,
        tokens: S,
    ) -> Replay<'a, S> {
        let rules = 0..table.rules.len();
        let continues = rules.clone().map(|rule| language.continues(rule));
        // Tree-sitter has the rule for the first element of a repetition in
        // place of the one that adds an element.
        let units = rules.map(|rule| {
            let own = rule - usize::from(language.continues(rule));
            let own = own.try_into().map(RuleId).ok()?;
            language.is_unit(own.0.into()).then_some(own)
        });
        // Where an extra has parts, each state can also shift the token that
        // opens one, so Tree-sitter leaves out no state.
        let reader = ExtraReader::new(language);
        let parts = (table.extras.iter()).any(|extra| reader.opens(extra.0));
        let units = if parts { Vec::new() } else { units.collect() };
        let states = States::new(table, primary_states, units);
        Replay::new(table, states, continues.collect(), tokens)
    }

    /// Compare Tree-sitter's version of `node` with a derivation.
    pub(super) fn fit(
        &self,
        node: NodeKey,
        children: impl Iterator<Item = NodeKey>,
        rule: Option<RuleId>,
    ) -> Fit {
        match self.nodes.get(&node) {
            Some((known, below)) if below.iter().copied().eq(children) => {
                if rule.is_none_or(|rule| rule == *known || self.same_names(rule, *known)) {
                    Fit::Names
                } else {
                    Fit::Children
                }
            }
            _ => Fit::None,
        }
    }

    fn same_names(&self, left: RuleId, right: RuleId) -> bool {
        let names = |rule: RuleId| {
            let rule = usize::from(rule.0);
            let aliases = self.table.alias_sequences.get(rule);
            let aliases = aliases.into_iter().flatten().enumerate();
            let aliases = aliases.filter_map(|(child, alias)| Some((child, (*alias)?)));
            (
                fields_for_production(self.language, self.table, rule),
                aliases.collect::<Vec<_>>(),
            )
        };
        names(left) == names(right)
    }
}

pub(super) fn node_key(forest: &Forest, id: u32) -> NodeKey {
    let view = forest.view();
    let span = view.span(id);
    (view.kind(id), span.start, span.end)
}

/// A token, and whether it is an extra such as a comment.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Token {
    symbol: u32,
    end: u32,
    extra: bool,
}

/// Tokens that lexer modes read in one place where they differ. Two stacks can
/// read one text as different tokens. A state that has actions for both still
/// reads only one of them, and only the lexer knows which.
#[derive(Default)]
pub(crate) struct Readings {
    at: HashMap<u32, SmallVec<[(LexMode, NextToken); 2]>>,
    /// The tokens read last, all from one start.
    last: SmallVec<[(LexMode, NextToken); 2]>,
}

impl Readings {
    pub(super) fn note(&mut self, token: NextToken, mode: LexMode) {
        if (self.last.first()).is_some_and(|(_, first)| first.start != token.start) {
            self.last.clear();
        }
        if self.last.iter().any(|(known, _)| *known == mode) {
            return;
        }
        self.last.push((mode, token));
        if self.last.iter().any(|(_, other)| *other != token) {
            self.at.insert(token.start, self.last.clone());
        }
    }

    /// Whether `mode` is known to read `token` at `start`.
    fn has(&self, start: u32, mode: LexMode, token: Token) -> bool {
        let known = self.at.get(&start).into_iter().flatten();
        let mut known = known.filter(|(known, _)| *known == mode);
        known.any(|(_, read)| read.kind == token.symbol && read.end == token.end)
    }
}

/// What the external scanner gave from each of its states. Two stacks can ask it
/// for different tokens in one place, or remember other brackets.
#[derive(Default)]
pub(crate) struct Scans {
    states: HashMap<Vec<u8>, u32>,
    asked: HashMap<Vec<bool>, u32>,
    /// By place, state before and tokens asked for: the token, if there is one,
    /// and the state after it.
    found: HashMap<(u32, u32, u32), Option<(NextToken, u32)>>,
    /// The tokens that the scanner gave to any stack, with the state after.
    given: HashMap<NodeKey, u32>,
}

impl Scans {
    fn state(&mut self, bytes: &[u8]) -> u32 {
        if let Some(known) = self.states.get(bytes) {
            return *known;
        }
        let next = self.states.len() as u32;
        self.states.insert(bytes.to_vec(), next);
        next
    }

    pub(super) fn note(
        &mut self,
        at: usize,
        before: &[u8],
        asked: &[bool],
        found: Option<(NextToken, &[u8])>,
    ) {
        let Ok(at) = u32::try_from(at) else {
            return;
        };
        let before = self.state(before);
        let asked = match self.asked.get(asked) {
            Some(known) => *known,
            None => {
                let next = self.asked.len() as u32;
                self.asked.insert(asked.to_vec(), next);
                next
            }
        };
        let found = found.map(|(token, after)| (token, self.state(after)));
        if let Some((token, after)) = found {
            let key = (token.kind, token.start, token.end);
            self.given.entry(key).or_insert(after);
        }
        self.found.insert((at, before, asked), found);
    }

    /// The first scan begins in state 0, before any token of the scanner.
    fn at(&self, at: u32, before: Option<u32>, asked: &[bool]) -> Option<Option<(NextToken, u32)>> {
        if !asked.contains(&true) {
            return Some(None);
        }
        let asked = *self.asked.get(asked)?;
        self.found.get(&(at, before.unwrap_or(0), asked)).copied()
    }

    /// Whether two stacks have equal states of the scanner. One that has no
    /// token of the scanner is like one whose scanner remembers nothing.
    fn same(&self, left: Option<u32>, right: Option<u32>) -> bool {
        let none = self.states.get(&[] as &[u8]).copied();
        left.or(none) == right.or(none)
    }

    fn given(&self, start: u32, token: Token) -> Option<u32> {
        let key = (token.symbol, start, token.end);
        self.given.get(&key).copied()
    }
}

/// Every token of the surviving readings, with the visible extras between
/// them. A hidden extra is taken as white space, which Tree-sitter keeps
/// inside the next token.
struct Tokens<'a> {
    readings: &'a Readings,
    scans: &'a Scans,
    /// Tokens with text, by start.
    at: HashMap<u32, SmallVec<[Token; 1]>>,
    /// Tokens without text, by place, in the order in which they were read.
    /// Only a scanner gives them. The replay does not have its state, which
    /// tells the scanner that it has given a token already.
    empty: HashMap<u32, SmallVec<[Token; 1]>>,
    /// Where the text after a token goes on, past any white space.
    after: HashMap<u32, SmallVec<[u32; 1]>>,
    count: usize,
    end: u32,
    /// End of the text, behind white space after the last token.
    text_end: u32,
}

/// Start and token that a stack reads next, and what it has read then.
type Next = (u32, Token, After);

/// What a stack goes on with behind a token.
struct After {
    read: Empties,
    /// State of the scanner.
    scanner: Option<u32>,
    /// Whether the scanner gave the token.
    scanned: bool,
}

/// Where the stacks get their tokens from.
trait Source {
    /// A token that is only known to be of no use to the stack.
    const UNREAD: u32 = u32::MAX;

    /// Start and token that a stack reads after byte `end`, in this state. The
    /// token can be [`Self::UNREAD`] if the state comes with `true`.
    fn next(
        &self,
        states: &States<'_>,
        state: (StateId, bool),
        end: u32,
        read: (Empties, Option<u32>),
    ) -> Option<Next>;

    /// What `token` is in a state that has no use for it as a keyword.
    fn word(
        &self,
        states: &States<'_>,
        state: StateId,
        start: u32,
        token: Token,
    ) -> Option<SymbolId>;

    /// Whether two stacks have equal states of the scanner.
    fn same(&self, left: Option<u32>, right: Option<u32>) -> bool;

    /// Most tokens that there can be.
    fn count(&self) -> usize;

    /// End of the text, behind white space after the last token.
    fn text_end(&self) -> u32;
}

impl<'a> Tokens<'a> {
    /// `None` after error recovery, which Tree-sitter does in its own way. The
    /// tokens that recovery inserts have no text and could be read for ever.
    fn new(
        forest: &Forest,
        root: u32,
        table: &ParseTable,
        extras: &'a SkippedExtras,
    ) -> Option<Self> {
        let view = forest.view();
        let whole = view.span(root);
        let mut tokens = Self {
            readings: &extras.readings,
            scans: &extras.scans,
            at: HashMap::new(),
            empty: HashMap::new(),
            after: HashMap::new(),
            count: 0,
            end: whole.end,
            text_end: u32::try_from(extras.text_end).ok()?,
        };
        let mut gaps = HashSet::from([(0, whole.start), (whole.end, u32::MAX)]);
        let mut seen = HashSet::from([root]);
        let mut pending = vec![root];
        let mut empty = Vec::new();
        while let Some(id) = pending.pop() {
            let recovery = view.error_meta(id);
            if recovery.is_error || recovery.missing || view.kind(id) == u32::from(ERROR_SYMBOL.0) {
                return None;
            }
            if forest.reduction_rule(id).is_none() {
                let (symbol, start, end) = node_key(forest, id);
                let extra = false;
                let token = Token { symbol, end, extra };
                if start == end {
                    empty.push((id, start, token));
                } else {
                    tokens.add(start, token);
                }
                continue;
            }
            let later = forest.later_derivations(id).into_iter();
            let later = later.map(|(children, _)| children);
            for children in std::iter::once(view.best_children(id)).chain(later) {
                for pair in children.windows(2) {
                    if let &[left, right] = pair {
                        gaps.insert((view.span(left).end, view.span(right).start));
                    }
                }
                pending.extend(children.iter().copied().filter(|&child| seen.insert(child)));
            }
        }
        // The driver adds a node for each token that it reads.
        empty.sort_unstable_by_key(|(id, ..)| *id);
        for (_, start, token) in empty {
            tokens.empty.entry(start).or_default().push(token);
            tokens.count += 1;
        }
        for (mut end, start) in gaps {
            // An extra with parts counts as one token. Its place is the same in
            // every reading, whatever it holds.
            for extra in extras.nodes(end as usize..start as usize) {
                let Range {
                    start: from,
                    end: to,
                } = extra.node.byte_range;
                let symbol = table
                    .index_to_symbol
                    .get(usize::from(extra.node.symbol_id.0));
                let (Some(symbol), Ok(from), Ok(to)) =
                    (symbol, u32::try_from(from), u32::try_from(to))
                else {
                    continue;
                };
                // An extra without text would not move a stack on.
                if from == to {
                    continue;
                }
                let extra = Token {
                    symbol: symbol.0.into(),
                    end: to,
                    extra: true,
                };
                tokens.add(from, extra);
                tokens.continues(end, from);
                end = to;
            }
            if start == u32::MAX {
                tokens.end = end;
            } else {
                tokens.continues(end, start);
            }
        }
        for starts in tokens.after.values_mut() {
            starts.sort_unstable();
        }
        Some(tokens)
    }

    fn add(&mut self, start: u32, token: Token) {
        let known = self.at.entry(start).or_default();
        if !known.contains(&token) {
            known.push(token);
            self.count += 1;
        }
    }

    fn continues(&mut self, end: u32, start: u32) {
        let starts = self.after.entry(end).or_default();
        if !starts.contains(&start) {
            starts.push(start);
        }
    }
}

impl Source for Tokens<'_> {
    /// Start and token that a stack in `state` reads after byte `end`. A
    /// scanner goes before the lexer, so a token without text comes first. The
    /// stack goes on after those that it has `read`.
    fn next(
        &self,
        states: &States<'_>,
        (state, _): (StateId, bool),
        end: u32,
        (read, scanner): (Empties, Option<u32>),
    ) -> Option<Next> {
        let scan = |asked: &[bool]| {
            let (token, after) = self.scans.at(end, scanner, asked)??;
            let start = token.start;
            let known = self.at.get(&start).into_iter().flatten();
            let own = |known: &&Token| (known.symbol, known.end) == (token.kind, token.end);
            // The token can be the first of an extra with parts, or all of it.
            let opens = || {
                let symbol = SymbolId(u16::try_from(token.kind).ok()?);
                let stays = states.table.actions(state, symbol) == [Action::Shift(state)];
                known.clone().find(|known| known.extra && stays)
            };
            let extra = known.clone().filter(own).any(|known| known.extra);
            let whole = known.clone().find(own).is_none().then(opens).flatten();
            let token = whole.copied().unwrap_or(Token {
                symbol: token.kind,
                end: token.end,
                extra,
            });
            let after = After {
                read: Empties::default(),
                scanner: Some(after),
                scanned: self.scans.given(start, token) == Some(after),
            };
            Some((start, token, after))
        };
        let asked = states.asked(state);
        if let Some(found) = scan(&asked) {
            return Some(found);
        }
        let usable = |token: &Token| {
            token.extra
                || u16::try_from(token.symbol)
                    .is_ok_and(|symbol| !states.actions(state, SymbolId(symbol)).is_empty())
        };
        // The scanner gives these only where the lexer finds no text. Another
        // stack can have asked for them here.
        let mode = states.table.lex_mode(state);
        let eof = u32::from(states.table.eof_symbol.0);
        let mut here = self.at.get(&end).into_iter().flatten();
        let lexed = here.any(|token| {
            // Readings only know places where lexer modes differ. Anywhere else
            // a token that the scanner did not give is one of the lexer.
            let own = || usable(token) && self.scans.given(end, *token).is_none();
            token.symbol != eof && (self.readings.has(end, mode, *token) || own())
        });
        if !lexed && let Some(found) = scan(&states.asked_later(state)) {
            return Some(found);
        }
        // The scanner is known to give nothing to a stack like this one.
        let declined = self.scans.at(end, scanner, &asked) == Some(None);
        // So a token that it gave to another stack does not change its state.
        let given = |start, token| self.scans.given(start, token).filter(|_| !declined);
        let after = |start, token, read| {
            let scanner = given(start, token).or(scanner);
            After {
                read,
                scanner,
                scanned: scanner.is_some() && self.scans.given(start, token) == scanner,
            }
        };
        let mut starts = self.after.get(&end).into_iter().flatten();
        let found = starts.find_map(|&start| {
            let known = if read.at == start { read.count } else { 0 };
            let empty = self.empty.get(&start).into_iter().flatten().enumerate();
            let mut empty = (empty.skip(known)).filter(|(_, token)| !declined && usable(token));
            if let Some((index, token)) = empty.next() {
                let count = index + 1;
                let read = Empties { at: start, count };
                return Some((start, *token, after(start, *token, read)));
            }
            let tokens = self.at.get(&start)?.iter().filter(|token| usable(token));
            let mode = states.table.lex_mode(state);
            let read = |token| self.readings.has(start, mode, token);
            let own = |token| !declined || read(token) || self.scans.given(start, token).is_none();
            let token = tokens
                .max_by_key(|token| (own(**token), token.end, !token.extra, read(**token)))?;
            Some((start, *token, after(start, *token, Empties::default())))
        });
        let at_end = || {
            let eof = Token {
                symbol: states.table.eof_symbol.0.into(),
                end: self.end,
                extra: false,
            };
            let after = After {
                read,
                scanner,
                scanned: scanner.is_some() && self.scans.given(self.end, eof) == scanner,
            };
            (self.end, eof, after)
        };
        found.or_else(|| (end >= self.end).then(at_end))
    }

    fn word(&self, _: &States<'_>, _: StateId, _: u32, _: Token) -> Option<SymbolId> {
        None
    }

    fn same(&self, left: Option<u32>, right: Option<u32>) -> bool {
        self.scans.same(left, right)
    }

    fn count(&self) -> usize {
        self.count
    }

    fn text_end(&self) -> u32 {
        self.text_end
    }
}

/// How many of the tokens without text at one place a stack is past.
#[derive(Clone, Copy, Default)]
struct Empties {
    at: u32,
    count: usize,
}

/// The parse table with the states that Tree-sitter has.
struct States<'a> {
    table: &'a ParseTable,
    /// `ParseTable::symbol_to_index` as a list. `usize::MAX` stands for none.
    columns: Vec<usize>,
    primary: PrimaryStates,
    /// The states behind each primary state, itself included, where there are
    /// several. `twin_ends` says where each one's part of the list ends.
    twins: Vec<StateId>,
    twin_ends: Vec<usize>,
    /// For each rule that only gives its one part another hidden name in
    /// Tree-sitter, the rule that does so.
    units: Vec<Option<RuleId>>,
    /// The rule of each state that Tree-sitter's tables leave out, once a stack
    /// has asked for it.
    skipped: Vec<Cell<Option<Option<RuleId>>>>,
}

impl<'a> States<'a> {
    fn new(table: &'a ParseTable, primary: PrimaryStates, units: Vec<Option<RuleId>>) -> Self {
        let mut later: Vec<(u16, u16)> = (0u16..)
            .zip(primary.first)
            .filter(|&(state, &first)| state != first)
            .map(|(state, &first)| (first, state))
            .collect();
        later.sort_unstable();
        let mut later = later.into_iter().peekable();
        let mut twins = Vec::with_capacity(2 * later.len());
        let mut twin_ends = Vec::with_capacity(primary.first.len());
        for state in 0..primary.first.len() {
            let is_first = |pair: &(u16, u16)| usize::from(pair.0) == state;
            if let Some(&(first, _)) = later.peek().filter(|pair| is_first(pair)) {
                twins.push(StateId(first));
            }
            while let Some((_, twin)) = later.next_if(is_first) {
                twins.push(StateId(twin));
            }
            twin_ends.push(twins.len());
        }
        let last = table.symbol_to_index.keys().map(|symbol| symbol.0).max();
        let mut columns = vec![usize::MAX; last.map_or(0, |last| usize::from(last) + 1)];
        for (symbol, column) in &table.symbol_to_index {
            if let Some(known) = columns.get_mut(usize::from(symbol.0)) {
                *known = *column;
            }
        }
        Self {
            table,
            columns,
            skipped: vec![Cell::new(None); primary.first.len()],
            primary,
            twins,
            twin_ends,
            units,
        }
    }

    /// `remove_unit_reductions`: if a state can only give one hidden name to
    /// what is before it, Tree-sitter goes straight to the state behind that.
    fn skipped(&self, state: StateId) -> Option<RuleId> {
        let first = self.primary(state);
        let known = self.skipped.get(usize::from(first));
        if let Some(rule) = known.and_then(Cell::get) {
            return rule;
        }
        let own = [StateId(first)];
        let states = match self.twins(state) {
            [] => &own,
            twins => twins,
        };
        let rule = self.only_unit(states);
        if let Some(known) = known {
            known.set(Some(rule));
        }
        rule
    }

    fn only_unit(&self, states: &[StateId]) -> Option<RuleId> {
        let mut only: Option<RuleId> = None;
        let mut pending: SmallVec<[&Action; 4]> = SmallVec::new();
        for state in states {
            let cells = self.table.action_table.get(usize::from(state.0))?;
            for (column, cell) in cells.iter().enumerate() {
                pending.extend(cell);
                while let Some(action) = pending.pop() {
                    match action {
                        Action::Reduce(rule) => {
                            let unit = (*self.units.get(usize::from(rule.0))?)?;
                            if only.is_some_and(|known| self.lhs(known) != self.lhs(unit)) {
                                return None;
                            }
                            only = only.or(Some(unit));
                        }
                        Action::Fork(branches) => pending.extend(branches),
                        Action::Shift(_)
                            if (self.table.index_to_symbol.get(column))
                                .is_some_and(|symbol| self.table.extras.contains(symbol)) => {}
                        Action::Error => {}
                        _ => return None,
                    }
                }
            }
        }
        only
    }

    fn lhs(&self, rule: RuleId) -> Option<SymbolId> {
        let rule = self.table.rules.get(usize::from(rule.0));
        rule.map(|rule| rule.lhs)
    }

    fn primary(&self, state: StateId) -> u16 {
        let known = self.primary.first.get(usize::from(state.0));
        known.copied().unwrap_or(state.0)
    }

    /// All the states that Tree-sitter has as one with `state`, if any.
    fn twins(&self, state: StateId) -> &[StateId] {
        let first = usize::from(self.primary(state));
        let start = first.checked_sub(1);
        let start = start.map_or(Some(0), |before| self.twin_ends.get(before).copied());
        let end = self.twin_ends.get(first).copied();
        let part = start.zip(end).map(|(start, end)| start..end);
        part.and_then(|part| self.twins.get(part))
            .unwrap_or_default()
    }

    /// The tokens that the scanner is asked for in `state` once the lexer has
    /// found nothing. They follow a token that can match nothing. Empty if there
    /// are none but those of [`States::asked`].
    fn asked_later(&self, state: StateId) -> Vec<bool> {
        self.asked_later_in(state, &[state])
    }

    /// [`States::asked_later`] for several of the twins of `state`.
    fn asked_later_in(&self, state: StateId, twins: &[StateId]) -> Vec<bool> {
        let externals = &self.table.grammar.externals;
        if externals.len() != self.table.external_token_count {
            return Vec::new();
        }
        // This looks at the actions of all twins.
        let used = |token: &ExternalToken| !self.actions(state, token.symbol_id).is_empty();
        let all: Vec<bool> = externals.iter().map(used).collect();
        let asks_less = |twin: &StateId| {
            let first = self.asked(*twin);
            let mut slots = all.iter().enumerate();
            slots.any(|(slot, used)| *used && first.get(slot) != Some(&true))
        };
        if twins.iter().any(asks_less) {
            all
        } else {
            Vec::new()
        }
    }

    /// The tokens that the scanner is asked for in `state`.
    fn asked(&self, state: StateId) -> Vec<bool> {
        let count = self.table.external_token_count;
        let row = (self.table.external_scanner_states).get(usize::from(state.0));
        if self.table.lex_mode(state).external_lex_state == 0 {
            return Vec::new();
        }
        if let Some(row) = row.filter(|row| row.len() == count) {
            return row.clone();
        }
        let slots = self.table.token_count..self.table.token_count + count;
        let used = |slot| !self.table.actions(state, SymbolId(slot as u16)).is_empty();
        slots.map(used).collect()
    }

    /// `ParseTable::actions`.
    fn cell(&self, state: StateId, symbol: SymbolId) -> &'a [Action] {
        let column = self.columns.get(usize::from(symbol.0));
        let row = self.table.action_table.get(usize::from(state.0));
        let cell = row.zip(column).and_then(|(row, column)| row.get(*column));
        cell.map(Vec::as_slice).unwrap_or_default()
    }

    /// The actions of a state, or those of a twin that has some. Twins never
    /// disagree, and Tree-sitter has one state with the actions of all.
    fn actions(&self, state: StateId, symbol: SymbolId) -> &'a [Action] {
        let own = self.cell(state, symbol);
        if !own.is_empty() {
            return own;
        }
        let twins = self.twins(state).iter();
        let mut cells = twins.map(|twin| self.cell(*twin, symbol));
        cells.find(|cell| !cell.is_empty()).unwrap_or_default()
    }
}

struct Tree {
    key: NodeKey,
    /// `None` for a token.
    rule: Option<RuleId>,
    extra: bool,
    /// Tree-sitter has the one child in place of this node.
    left_out: bool,
    /// Part of [`Replay::children`], with the extras between the others.
    first: u32,
    count: u32,
    /// Dynamic precedence of the whole subtree.
    score: i32,
    /// The scanner state after a token that the scanner gave.
    scanner: Option<u32>,
}

/// `StackNode`. Stacks share nodes, and a join adds links in place.
struct Node {
    state: StateId,
    end: u32,
    score: i32,
    links: SmallVec<[Link; 1]>,
}

#[derive(Clone, Copy)]
struct Link {
    below: u32,
    tree: u32,
}

/// `StackHead`. A stack that ended keeps its place until the token is done.
#[derive(Clone, Copy)]
struct Stack {
    node: u32,
    ended: bool,
    /// It ended because it had no use for a token. Such a stack still counts.
    paused: bool,
    read: Empties,
    /// State of the scanner after its last token, if there was one.
    scanner: Option<u32>,
}

/// The trees of one path down a stack, from the bottom up.
type Path = SmallVec<[u32; 5]>;

/// One reduction's result: a base node and each path to it.
type Slice = (u32, SmallVec<[Path; 1]>);

/// Tree-sitter's state behind two parts of a repetition, where the second part
/// can also begin a repetition inside the next element. Adze only knows that
/// part as the beginning, so it has a state for that alone.
#[derive(Clone, Copy)]
struct Nested {
    repetition: SymbolId,
    /// The state behind the first part.
    outer: StateId,
    /// The state behind the second part as a beginning.
    inner: StateId,
    /// The state behind the last element, whose reductions tell what the second
    /// part can be. Unknown if that part has several elements.
    element: Option<StateId>,
}

/// See [`Replay::rivals`].
fn rivals(table: &ParseTable) -> Vec<bool> {
    let names = |rule: usize| {
        let aliases = table.alias_sequences.get(rule);
        let aliases = aliases.map(Vec::as_slice).unwrap_or_default();
        let last = aliases.iter().rposition(Option::is_some);
        aliases.iter().take(last.map_or(0, |last| last + 1))
    };
    let mut first: HashMap<_, (usize, bool)> = HashMap::new();
    for (rule, syntax) in table.rules.iter().enumerate() {
        let known = first.entry((syntax.lhs, syntax.rhs_len));
        let known = known.or_insert((rule, false));
        known.1 |= !names(known.0).eq(names(rule));
    }
    let rules = table.rules.iter();
    rules
        .map(|syntax| (first.get(&(syntax.lhs, syntax.rhs_len))).is_some_and(|known| known.1))
        .collect()
}

/// Where a stack ended for lack of a use for `token`.
#[derive(Clone, Copy)]
struct Refused {
    token: Option<Token>,
    /// Start of the token, or where the stack was if that is not known.
    start: u32,
    state: StateId,
    /// State of the scanner in front of it.
    scanner: Option<u32>,
}

struct Replay<'a, S> {
    table: &'a ParseTable,
    states: States<'a>,
    /// Place of each rule's left side in the grammar, by symbol.
    places: Vec<Option<usize>>,
    /// The left sides in that order.
    names: Vec<SymbolId>,
    /// Whether each rule adds an element to a repetition. Adze reads `r: r x`
    /// there, after `r: x` for the first element. Tree-sitter reduces every
    /// element by `r: x`, and then joins two parts by `r: r r`. The replay does
    /// the same, because stacks can meet in between.
    continues: Vec<bool>,
    /// Whether another rule for the same name has as many parts but gives them
    /// other names. Where a part has one alias everywhere, Tree-sitter keeps
    /// the alias out of its rules, so one of its states can stand for both.
    rivals: Vec<bool>,
    /// What [`Replay::reduction_like`] found.
    own_rules: RefCell<HashMap<(StateId, RuleId), Option<RuleId>>>,
    /// A rule of each repetition that adds an element.
    repetitions: HashMap<SymbolId, RuleId>,
    /// Their state numbers follow those from [`Self::joined`].
    nested: Vec<Nested>,
    tokens: S,
    /// Trees and nodes go by their place here. Nothing takes one out.
    trees: Vec<Tree>,
    /// The children of all trees.
    children: Vec<u32>,
    nodes: Vec<Node>,
    stacks: Vec<Stack>,
    finished: Option<u32>,
    /// Where stacks ended. Each one came further than those before it, as far as
    /// their tokens are known.
    refused: Vec<Refused>,
    /// Steps left before the replay gives up.
    steps: Cell<usize>,
}

impl<'a, S: Source> Replay<'a, S> {
    fn new(table: &'a ParseTable, states: States<'a>, continues: Vec<bool>, tokens: S) -> Self {
        let mut places = Vec::new();
        let mut names = Vec::new();
        for rule in &table.rules {
            let symbol = usize::from(rule.lhs.0);
            if places.len() <= symbol {
                places.resize(symbol + 1, None);
            }
            if let Some(place @ None) = places.get_mut(symbol) {
                *place = Some(names.len());
                names.push(rule.lhs);
            }
        }
        let rules = (0u16..).zip(&table.rules).zip(&continues);
        let repetitions = rules
            .filter(|(_, continues)| **continues)
            .map(|((rule, syntax), _)| (syntax.lhs, RuleId(rule)))
            .collect();
        let steps = MAX_STEPS_PER_TOKEN.saturating_mul(tokens.count().saturating_add(1));
        Self {
            table,
            states,
            places,
            names,
            continues,
            rivals: rivals(table),
            own_rules: RefCell::default(),
            repetitions,
            nested: Vec::new(),
            tokens,
            trees: Vec::new(),
            children: Vec::new(),
            nodes: vec![Node {
                state: table.initial_state,
                end: 0,
                score: 0,
                links: SmallVec::new(),
            }],
            stacks: vec![Stack {
                node: 0,
                ended: false,
                paused: false,
                read: Empties::default(),
                scanner: None,
            }],
            finished: None,
            refused: Vec::new(),
            steps: Cell::new(steps),
        }
    }

    /// The place of a rule's left side. `None` for a token.
    fn place_of(&self, symbol: SymbolId) -> Option<usize> {
        self.places.get(usize::from(symbol.0)).copied().flatten()
    }

    /// Count work whose amount the input does not limit. `None` also if the
    /// caller wants the parse to stop.
    fn spend(&self, steps: usize) -> Option<()> {
        if crate::parse_stop::requested() {
            return None;
        }
        self.steps.set(self.steps.get().checked_sub(steps)?);
        Some(())
    }

    /// `ts_parser_parse`.
    fn run(&mut self) -> Option<u32> {
        let count = self.tokens.count().saturating_add(1);
        let limit = (MAX_TREES_PER_TOKEN.saturating_mul(count)).min(
            MAX_AVERAGE_TREES
                .saturating_mul(count)
                .saturating_add(MAX_TREES),
        );
        let mut last = 0;
        while !self.stacks.is_empty() {
            let mut index = 0;
            while let Some(&stack) = self.stacks.get(index) {
                self.spend(1)?;
                if !stack.ended {
                    self.advance(index)?;
                    if self.trees.len() > limit {
                        return None;
                    }
                    let end = self.stack_node(self.stacks.get(index)?.node)?.end;
                    // The front stack goes on until it passes the others.
                    if end < last || (index == 0 && end == last) {
                        continue;
                    }
                    last = end;
                }
                index += 1;
            }
            self.condense()?;
        }
        self.finished
    }

    /// `ts_parser__advance`: read one token, after every reduction on it.
    fn advance(&mut self, index: usize) -> Option<()> {
        let stack = *self.stacks.get(index)?;
        let node = self.stack_node(stack.node)?;
        // Behind two parts of a repetition the same tokens follow as behind
        // the first, whose state is in the table.
        let reads = match self.nested(node.state) {
            Some(nested) => nested.element.unwrap_or(nested.outer),
            None if self.joining(node.state).is_some() => {
                self.table_state(self.stack_node(node.links.first()?.below)?.state)
            }
            None => node.state,
        };
        // Only a state of the table tells whether a token is of no use.
        let plain = usize::from(node.state.0) < self.table.state_count;
        let before = (stack.read, stack.scanner);
        let next = (self.tokens).next(&self.states, (reads, plain), node.end, before);
        let Some((start, token, after)) = next else {
            self.refuse(index, None, node.end)?;
            return Some(());
        };
        if token.symbol == S::UNREAD {
            self.refuse(index, Some(token), start)?;
            return Some(());
        }
        let After {
            read,
            scanner,
            scanned,
        } = after;
        let mut leaf = Tree {
            key: (token.symbol, start, token.end),
            rule: None,
            extra: token.extra,
            left_out: false,
            first: 0,
            count: 0,
            score: 0,
            scanner: scanner.filter(|_| scanned),
        };
        if token.extra {
            // Every state takes an extra before any reduction, and stays.
            let state = node.state;
            let tree = self.add(leaf)?;
            self.stacks.get_mut(index)?.scanner = scanner;
            return self.push(index, tree, state);
        }
        let mut symbol = SymbolId(u16::try_from(token.symbol).ok()?);
        loop {
            let state = self.stack_node(self.stacks.get(index)?.node)?.state;
            if let Some(repetition) = self.joining(state) {
                let Some(joined) = self.reduce(index, (repetition, 2), None, start)? else {
                    self.stacks.get_mut(index)?.ended = true;
                    return Some(());
                };
                let stack = self.stacks.remove(joined);
                *self.stacks.get_mut(index)? = stack;
                continue;
            }
            let (mut reductions, mut shift, accepts) = self.actions(state, symbol);
            if reductions.is_empty()
                && shift.is_none()
                && !accepts
                && !scanned
                && let Some(word) =
                    self.tokens
                        .word(&self.states, self.table_state(state), start, token)
            {
                // A keyword that means nothing here is a word.
                symbol = word;
                leaf.key.0 = word.0.into();
                (reductions, shift, _) = self.actions(state, symbol);
            }
            if accepts {
                return self.accept(index);
            }
            let mut last = None;
            for &rule in &reductions {
                let syntax = self.table.rules.get(usize::from(rule.0))?;
                let reduced = if self.continues(rule) {
                    self.reduce(index, (syntax.lhs, 2), None, start)
                } else {
                    let shape = (syntax.lhs, usize::from(syntax.rhs_len));
                    self.reduce(index, shape, Some(rule), start)
                };
                last = reduced?.or(last);
            }
            if let Some(target) = shift {
                let tree = self.add(leaf)?;
                let stack = self.stacks.get_mut(index)?;
                (stack.read, stack.scanner) = (read, scanner);
                let node = self.stacks.get(index)?.node;
                let (tree, target) = self.settle(node, tree, target)?;
                return self.push(index, tree, target);
            }
            // The stack of the last reduction takes this one's place.
            let Some(last) = last else {
                if reductions.is_empty() {
                    self.refuse(index, Some(token), start)?;
                }
                // Otherwise other stacks have taken in all that came of it.
                self.stacks.get_mut(index)?.ended = true;
                return Some(());
            };
            let stack = self.stacks.remove(last);
            *self.stacks.get_mut(index)? = stack;
        }
    }

    /// End a stack that cannot use what comes next.
    fn refuse(&mut self, index: usize, token: Option<Token>, start: u32) -> Option<()> {
        let Stack { node, scanner, .. } = *self.stacks.get(index)?;
        let state = self.table_state(self.stack_node(node)?.state);
        let refused = Refused {
            token,
            start,
            state,
            scanner,
        };
        let unread = |token: Option<Token>| token.is_some_and(|token| token.symbol == S::UNREAD);
        let known = self.refused.iter().rfind(|known| !unread(known.token));
        if unread(token) {
            // Another stack often ends the same way.
            let same = |last: &Refused| {
                unread(last.token)
                    && (last.start, last.state, last.scanner) == (start, state, scanner)
            };
            if !self.refused.last().is_some_and(same) {
                self.refused.push(refused);
            }
        } else if known.is_none_or(|known| start > known.start) {
            self.refused.push(refused);
        }
        let stack = self.stacks.get_mut(index)?;
        (stack.ended, stack.paused) = (true, true);
        Some(())
    }

    /// The actions of one cell in the order of Tree-sitter's tables: shorter
    /// reductions first, then the order of the rules, then the shift. The
    /// importer has put rules over the same children in that order. A rule that
    /// adds an element stands for joining two parts of a repetition.
    fn actions(
        &self,
        state: StateId,
        symbol: SymbolId,
    ) -> (SmallVec<[RuleId; 2]>, Option<StateId>, bool) {
        let mut reductions: SmallVec<[RuleId; 2]> = SmallVec::new();
        let (mut shift, mut accepts) = (None, false);
        let mut pending: SmallVec<[&Action; 4]> = SmallVec::new();
        if let Some(nested) = self.nested(state) {
            let (joins, begins) = self.second_part(nested, symbol);
            if begins {
                pending.extend(self.states.actions(nested.inner, symbol));
            }
            if joins {
                reductions.extend(self.repetitions.get(&nested.repetition).copied());
            }
        } else {
            pending.extend(self.states.actions(state, symbol));
        }
        while let Some(action) = pending.pop() {
            match action {
                Action::Shift(target) => shift = Some(*target),
                Action::Reduce(rule) => {
                    let element = usize::from(self.continues(*rule)) as u16;
                    reductions.push(RuleId(rule.0 - element));
                }
                Action::Accept => accepts = true,
                Action::Fork(branches) => pending.extend(branches),
                _ => {}
            }
        }
        reductions.sort_unstable_by_key(|rule| {
            let syntax = self.table.rules.get(usize::from(rule.0));
            let place = syntax.map(|rule| (rule.rhs_len, self.place_of(rule.lhs)));
            (place, rule.0)
        });
        reductions.dedup();
        (reductions, shift, accepts)
    }

    /// Whether the second part of a repetition can end in front of `symbol`,
    /// and whether it can be the beginning of a repetition inside.
    fn second_part(&self, nested: Nested, symbol: SymbolId) -> (bool, bool) {
        let mut found = (false, false);
        let mut pending: SmallVec<[&Action; 4]> = SmallVec::new();
        if let Some(element) = nested.element {
            pending.extend(self.states.actions(element, symbol));
        }
        while let Some(action) = pending.pop() {
            match action {
                Action::Reduce(rule) if self.states.lhs(*rule) == Some(nested.repetition) => {
                    let continues = self.continues(*rule);
                    found.0 |= continues;
                    found.1 |= !continues;
                }
                Action::Fork(branches) => pending.extend(branches),
                _ => {}
            }
        }
        if found == (false, false) {
            let follows = !self.states.actions(nested.outer, symbol).is_empty();
            found = (follows, true);
        }
        found
    }

    /// `ts_subtree_new_node`, plus the score of the rule.
    fn node(&mut self, key: NodeKey, rule: RuleId, children: &[u32], score: i32) -> Option<u32> {
        let score = children.iter().fold(score, |total, &child| {
            total.saturating_add(self.tree(child).map_or(0, |tree| tree.score))
        });
        let first = u32::try_from(self.children.len()).ok()?;
        self.children.extend_from_slice(children);
        self.add(Tree {
            key,
            rule: Some(rule),
            extra: false,
            left_out: false,
            first,
            count: children.len() as u32,
            score,
            scanner: None,
        })
    }

    /// Add the names that Tree-sitter's tables leave out, up to a state that
    /// they have. `base` is the node under the tree.
    fn settle(&mut self, base: u32, mut tree: u32, mut state: StateId) -> Option<(u32, StateId)> {
        while usize::from(state.0) < self.table.state_count
            && let Some(rule) = self.states.skipped(state)
        {
            self.spend(1)?;
            let lhs = self.states.lhs(rule)?;
            let Some(next) = self.behind(base, lhs, Some(state))? else {
                break;
            };
            let part = self.tree(tree)?;
            let (key, score) = ((u32::from(lhs.0), part.key.1, part.key.2), part.score);
            let first = u32::try_from(self.children.len()).ok()?;
            self.children.push(tree);
            tree = self.add(Tree {
                key,
                rule: Some(rule),
                extra: false,
                left_out: true,
                first,
                count: 1,
                score,
                scanner: None,
            })?;
            state = next;
        }
        Some((tree, state))
    }

    /// The tree that Tree-sitter has here.
    fn inner(&self, tree: u32) -> Option<&Tree> {
        let mut known = self.tree(tree)?;
        while known.left_out {
            known = self.tree(*self.children(known).first()?)?;
        }
        Some(known)
    }

    /// `None` if the numbers for trees run out.
    fn add(&mut self, tree: Tree) -> Option<u32> {
        let place = u32::try_from(self.trees.len()).ok()?;
        self.trees.push(tree);
        Some(place)
    }

    fn tree(&self, tree: u32) -> Option<&Tree> {
        self.trees.get(tree as usize)
    }

    fn children(&self, tree: &Tree) -> &[u32] {
        let first = tree.first as usize;
        let children = self.children.get(first..first + tree.count as usize);
        children.unwrap_or_default()
    }

    fn stack_node(&self, node: u32) -> Option<&Node> {
        self.nodes.get(node as usize)
    }

    fn is_extra(&self, tree: u32) -> bool {
        self.tree(tree).is_some_and(|tree| tree.extra)
    }

    fn push(&mut self, index: usize, tree: u32, state: StateId) -> Option<()> {
        let below = self.stacks.get(index)?.node;
        let (under, added) = (self.stack_node(below)?, self.tree(tree)?);
        let node = Node {
            state,
            end: under.end.max(added.key.2),
            score: under.score.saturating_add(added.score),
            links: smallvec![Link { below, tree }],
        };
        self.stacks.get_mut(index)?.node = u32::try_from(self.nodes.len()).ok()?;
        self.nodes.push(node);
        Some(())
    }

    fn continues(&self, rule: RuleId) -> bool {
        let known = self.continues.get(usize::from(rule.0));
        known.copied().unwrap_or(false)
    }

    /// The rule that has `children` as its parts, if a state of Tree-sitter
    /// that stands for several reduces by `rule` on top of `base`.
    fn own_rule(&self, base: u32, rule: RuleId, children: &[u32]) -> Option<RuleId> {
        if self.rivals.get(usize::from(rule.0)) != Some(&true) {
            return Some(rule);
        }
        let below = self.table_state(self.stack_node(base)?.state);
        let twins = self.states.twins(below).iter().copied();
        let states = std::iter::once(below).chain(twins.filter(|twin| *twin != below));
        for state in states {
            let mut state = Some(state);
            for &child in children {
                let child = self.tree(child)?;
                if child.extra {
                    continue;
                }
                let symbol = SymbolId(u16::try_from(child.key.0).ok()?);
                state = state.and_then(|state| self.step(state, symbol));
            }
            let Some(state) = state else { continue };
            let known = self.own_rules.borrow().get(&(state, rule)).copied();
            let own = known.unwrap_or_else(|| {
                let own = self.reduction_like(state, rule);
                self.own_rules.borrow_mut().insert((state, rule), own);
                own
            });
            if own.is_some() {
                return own;
            }
        }
        Some(rule)
    }

    /// The state of the table behind one more part.
    fn step(&self, state: StateId, symbol: SymbolId) -> Option<StateId> {
        if self.place_of(symbol).is_some() {
            return self.table.goto(state, symbol).filter(|next| next.0 != 0);
        }
        let mut pending: SmallVec<[&Action; 4]> = SmallVec::new();
        pending.extend(self.table.actions(state, symbol));
        while let Some(action) = pending.pop() {
            match action {
                Action::Shift(target) => return Some(*target),
                Action::Fork(branches) => pending.extend(branches),
                _ => {}
            }
        }
        None
    }

    /// The reduction of a state by `rule`, or else the first one to the same
    /// name over as many parts.
    fn reduction_like(&self, state: StateId, rule: RuleId) -> Option<RuleId> {
        let shape = |rule: RuleId| {
            let syntax = self.table.rules.get(usize::from(rule.0))?;
            Some((syntax.lhs, syntax.rhs_len))
        };
        let wanted = shape(rule)?;
        let mut found = None;
        let mut pending: SmallVec<[&Action; 4]> = SmallVec::new();
        for cell in self.table.action_table.get(usize::from(state.0))? {
            pending.extend(cell);
            while let Some(action) = pending.pop() {
                match action {
                    Action::Reduce(own) => {
                        let element = u16::from(self.continues(*own));
                        let own = RuleId(own.0.checked_sub(element)?);
                        if own == rule {
                            return Some(rule);
                        }
                        if found.is_none() && shape(own) == Some(wanted) {
                            found = Some(own);
                        }
                    }
                    Action::Fork(branches) => pending.extend(branches),
                    _ => {}
                }
            }
        }
        found
    }

    /// The state after two parts of a repetition, which the table does not
    /// have. These follow its own states.
    fn joined(&self, repetition: SymbolId) -> Option<StateId> {
        let place = self.place_of(repetition)?;
        let state = self.table.state_count.checked_add(place)?;
        u16::try_from(state).ok().map(StateId)
    }

    fn nested(&self, state: StateId) -> Option<Nested> {
        let own = self.table.state_count + self.names.len();
        let index = usize::from(state.0).checked_sub(own)?;
        self.nested.get(index).copied()
    }

    /// The state of the table that has the same successors.
    fn table_state(&self, state: StateId) -> StateId {
        self.nested(state).map_or(state, |nested| nested.inner)
    }

    /// The state behind a tree of kind `lhs` on top of `base`, if the table has
    /// one. `element` is the state from which it was reduced.
    fn behind(
        &mut self,
        base: u32,
        lhs: SymbolId,
        element: Option<StateId>,
    ) -> Option<Option<StateId>> {
        let node = self.stack_node(base)?;
        let outer = self.table_state(node.state);
        let Some(inner) = self.table.goto(outer, lhs).filter(|next| next.0 != 0) else {
            return Some(None);
        };
        // Below the first tree there are at most extras.
        let below = || self.counted(base).map(|(symbol, _)| symbol);
        if !self.repetitions.contains_key(&lhs) || below() != Some(u32::from(lhs.0)) {
            return Some(Some(inner));
        }
        // A third repetition beside two others has another state behind it.
        if self.nested(node.state).is_some() && inner == outer {
            return Some(Some(node.state));
        }
        let same = |known: &Nested| {
            known.repetition == lhs
                && self.states.primary(known.outer) == self.states.primary(outer)
        };
        let index = match self.nested.iter().position(same) {
            Some(index) => index,
            None => {
                self.nested.push(Nested {
                    repetition: lhs,
                    outer,
                    inner,
                    element,
                });
                self.nested.len() - 1
            }
        };
        let known = self.nested.get_mut(index)?;
        known.element = known.element.or(element);
        let state = self.table.state_count + self.names.len() + index;
        Some(Some(StateId(u16::try_from(state).ok()?)))
    }

    /// The repetition whose parts a state from [`Self::joined`] is behind.
    fn joining(&self, state: StateId) -> Option<SymbolId> {
        let place = usize::from(state.0).checked_sub(self.table.state_count)?;
        self.names.get(place).copied()
    }

    /// `ts_parser__reduce`. Returns the first stack it added, if any is left.
    /// Without a rule, it joins two parts of a repetition.
    fn reduce(
        &mut self,
        index: usize,
        (lhs, length): (SymbolId, usize),
        rule: Option<RuleId>,
        at: u32,
    ) -> Option<Option<usize>> {
        let scores = &self.table.dynamic_prec_by_rule;
        let joins = rule.is_none();
        let from = self.stack_node(self.stacks.get(index)?.node)?.state;
        // Tree-sitter has no reduction here, and so does not count its score.
        // Only the second part of a repetition gets here, see `settle`.
        let is_skipped =
            usize::from(from.0) < self.table.state_count && self.states.skipped(from).is_some();
        let score = rule.filter(|_| !is_skipped);
        let score = score.and_then(|rule| scores.get(usize::from(rule.0)));
        let score = score.copied().unwrap_or(0);
        let Stack { read, scanner, .. } = *self.stacks.get(index)?;
        let first = self.stacks.len();
        let ended = (self.stacks.iter()).filter(|stack| stack.ended && !stack.paused);
        let ended = ended.count();
        for (base, paths) in self.pop(self.stacks.get(index)?.node, Some(length))? {
            let added = self.stacks.len();
            if added > MAX_STACKS + MAX_EXTRA_STACKS + ended {
                break;
            }
            let mut best: Option<(u32, Path)> = None;
            for mut children in paths {
                // Extras on top of the stack go back there after the node.
                let syntax = children.iter().rposition(|tree| !self.is_extra(*tree));
                let trailing = children.drain(syntax.map_or(0, |last| last + 1)..);
                let trailing = trailing.collect();
                let span = match (children.first(), children.last()) {
                    (Some(&first), Some(&last)) => {
                        (self.tree(first)?.key.1, self.tree(last)?.key.2)
                    }
                    _ => (at, at),
                };
                let key = (u32::from(lhs.0), span.0, span.1);
                let rule = match rule {
                    Some(rule) => self.own_rule(base, rule, &children)?,
                    // Adze has the elements of the second part in the first.
                    None => {
                        let element = self.tree(*children.last()?)?.rule?;
                        let later = u16::from(!self.continues(element));
                        let longer = RuleId(element.0.checked_add(later)?);
                        Some(longer).filter(|longer| self.continues(*longer))?
                    }
                };
                let tree = self.node(key, rule, &children, i32::from(score))?;
                best = match best {
                    Some(known) if !self.replaces(known.0, tree)? => Some(known),
                    _ => Some((tree, trailing)),
                };
            }
            let element = Some(from).filter(|_| !joins);
            let state = match self.behind(base, lhs, element)? {
                Some(state) => state,
                None => self.joined(lhs)?,
            };
            self.stacks.push(Stack {
                node: base,
                ended: false,
                paused: false,
                read,
                scanner,
            });
            let (tree, trailing) = best?;
            let (tree, state) = self.settle(base, tree, state)?;
            for tree in std::iter::once(tree).chain(trailing) {
                self.push(added, tree, state)?;
            }
            for known in (0..added).filter(|known| *known != index) {
                if self.join(known, added)? {
                    break;
                }
            }
        }
        Some((self.stacks.len() > first).then_some(first))
    }

    /// `stack__iter`: every path of `length` trees, or all the way down, in the
    /// order in which Tree-sitter finds them, grouped by the node below. Extras
    /// on the way do not count.
    fn pop(&self, node: u32, length: Option<usize>) -> Option<SmallVec<[Slice; 1]>> {
        // Mostly there is one way down.
        let steps = self.steps.get();
        let mut only = (node, 0, Path::new());
        loop {
            self.spend(only.2.len() + 1)?;
            let links = &self.stack_node(only.0)?.links;
            if length.map_or(links.is_empty(), |length| only.1 == length) {
                only.2.reverse();
                return Some(smallvec![(only.0, smallvec![only.2])]);
            }
            match **links {
                [] => return Some(SmallVec::new()),
                [link] => self.follow(&mut only, link),
                _ => break,
            }
        }
        self.steps.set(steps);
        let mut slices: SmallVec<[Slice; 1]> = SmallVec::new();
        let mut paths: Vec<(u32, usize, Path)> = vec![(node, 0, SmallVec::new())];
        while !paths.is_empty() {
            let mut index = 0;
            let mut before = paths.len();
            while index < before {
                let (base, count, ref path) = *paths.get(index)?;
                // Another way down copies the path.
                let size = path.len() + 1;
                self.spend(size)?;
                let links = &self.stack_node(base)?.links;
                let done = length.map_or(links.is_empty(), |length| count == length);
                let Some((first, others)) = links.split_first().filter(|_| !done) else {
                    let (_, _, mut path) = paths.remove(index);
                    before -= 1;
                    if done {
                        path.reverse();
                        match slices.iter_mut().find(|slice| slice.0 == base) {
                            Some(slice) => slice.1.push(path),
                            None => slices.push((base, smallvec![path])),
                        }
                    }
                    continue;
                };
                for link in others {
                    if paths.len() >= MAX_PATHS {
                        break;
                    }
                    self.spend(size)?;
                    let mut path = paths.get(index)?.clone();
                    self.follow(&mut path, *link);
                    paths.push(path);
                }
                self.follow(paths.get_mut(index)?, *first);
                index += 1;
            }
        }
        Some(slices)
    }

    fn follow(&self, path: &mut (u32, usize, Path), link: Link) {
        path.0 = link.below;
        path.1 += usize::from(!self.is_extra(link.tree));
        path.2.push(link.tree);
    }

    /// `ts_parser__select_tree` for trees without errors.
    fn replaces(&self, known: u32, other: u32) -> Option<bool> {
        let (left, right) = (self.tree(known)?, self.tree(other)?);
        if left.score != right.score {
            return Some(right.score > left.score);
        }
        // `ts_subtree_compare`.
        let mut pending = vec![(known, other)];
        while let Some((left, right)) = pending.pop() {
            self.spend(1)?;
            if left == right {
                continue;
            }
            let (left, right) = (self.inner(left)?, self.inner(right)?);
            let order =
                (self.place(left).cmp(&self.place(right))).then(left.count.cmp(&right.count));
            if order.is_ne() {
                return Some(order == Ordering::Greater);
            }
            let children = self.children(left).iter().zip(self.children(right)).rev();
            pending.extend(children.map(|(&left, &right)| (left, right)));
        }
        Some(false)
    }

    /// Symbol numbers in Tree-sitter's order: tokens, then rules.
    fn place(&self, tree: &Tree) -> (Option<usize>, u32) {
        let symbol = u16::try_from(tree.key.0).ok().map(SymbolId);
        let place = symbol.and_then(|symbol| self.place_of(symbol));
        (place, tree.key.0)
    }

    /// `ts_parser__accept`: the root takes in the extras around it.
    fn accept(&mut self, index: usize) -> Option<()> {
        let node = self.stacks.get(index)?.node;
        // The end token takes in the white space before it. Stacks that have
        // not come as far go on until they do.
        let top = self.stack_node(node)?;
        let past = Node {
            state: top.state,
            end: top.end.max(self.tokens.text_end()),
            score: top.score,
            links: SmallVec::new(),
        };
        let stack = self.stacks.get_mut(index)?;
        stack.ended = true;
        stack.node = u32::try_from(self.nodes.len()).ok()?;
        self.nodes.push(past);
        let slices = self.pop(node, None)?;
        for mut path in slices.into_iter().flat_map(|(_, paths)| paths) {
            let at = path.iter().rposition(|tree| !self.is_extra(*tree))?;
            let tree = self.tree(*path.get(at)?)?;
            let (key, rule) = (tree.key, tree.rule?);
            let children = Path::from_slice(self.children(tree));
            path.remove(at);
            path.insert_many(at, children);
            let root = self.node(key, rule, &path, 0)?;
            if match self.finished {
                Some(known) => self.replaces(known, root)?,
                None => true,
            } {
                self.finished = Some(root);
            }
        }
        Some(())
    }

    fn same_place(&self, left: u32, right: u32) -> Option<bool> {
        let nodes = (self.stack_node(left)?, self.stack_node(right)?);
        let same = self.states.primary(nodes.0.state) == self.states.primary(nodes.1.state);
        if !same || nodes.0.end != nodes.1.end {
            return Some(false);
        }
        let mut nodes = (left, right);
        let state = usize::from(self.stack_node(left)?.state.0);
        let counted = self.states.primary.counted.get(state).copied();
        for _ in 0..counted.unwrap_or(0) {
            if nodes.0 == nodes.1 {
                break;
            }
            let (left, right) = (self.counted(nodes.0)?, self.counted(nodes.1)?);
            if left.0 != right.0 {
                return Some(false);
            }
            nodes = (left.1, right.1);
        }
        Some(true)
    }

    /// The symbol of the tree on top of a stack, and the node below it. Every
    /// way down has the same symbols as far as they count.
    fn counted(&self, mut node: u32) -> Option<(u32, u32)> {
        loop {
            self.spend(1)?;
            let link = self.stack_node(node)?.links.first()?;
            if !self.is_extra(link.tree) {
                return Some((self.tree(link.tree)?.key.0, link.below));
            }
            node = link.below;
        }
    }

    /// `ts_stack_merge`: join the later stack into the earlier one.
    fn join(&mut self, into: usize, from: usize) -> Option<bool> {
        let (left, right) = (*self.stacks.get(into)?, *self.stacks.get(from)?);
        if left.ended
            || right.ended
            || !self.tokens.same(left.scanner, right.scanner)
            || !self.same_place(left.node, right.node)?
        {
            return Some(false);
        }
        self.add_links(left.node, right.node)?;
        self.stacks.remove(from);
        Some(true)
    }

    /// `stack_node_add_link` for every link of `from`.
    fn add_links(&mut self, into: u32, from: u32) -> Option<()> {
        let mut pending: SmallVec<[(u32, Link); 4]> = SmallVec::new();
        let links = |nodes: &[Node], into, from: u32| {
            let links = nodes.get(from as usize)?.links.iter().rev();
            Some((links.map(|link| (into, *link))).collect::<SmallVec<[_; 2]>>())
        };
        pending.extend(links(&self.nodes, into, from)?);
        'links: while let Some((into, link)) = pending.pop() {
            self.spend(1)?;
            if link.below == into {
                continue;
            }
            let under = self.stack_node(link.below)?.score;
            let score = under.saturating_add(self.tree(link.tree)?.score);
            for index in 0..self.stack_node(into)?.links.len() {
                self.spend(1)?;
                let known = *self.stack_node(into)?.links.get(index)?;
                if !self.alike(known.tree, link.tree)? {
                    continue;
                }
                if known.below == link.below {
                    // The reading that came first stays, unless the other
                    // one has a higher score.
                    if self.tree(link.tree)?.score > self.tree(known.tree)?.score {
                        let node = self.nodes.get_mut(into as usize)?;
                        node.links.get_mut(index)?.tree = link.tree;
                        node.score = score;
                    }
                    continue 'links;
                }
                if self.same_place(known.below, link.below)? {
                    pending.extend(links(&self.nodes, known.below, link.below)?);
                    let node = self.nodes.get_mut(into as usize)?;
                    node.score = node.score.max(score);
                    continue 'links;
                }
            }
            let node = self.nodes.get_mut(into as usize)?;
            if node.links.len() < MAX_LINKS {
                node.links.push(link);
                node.score = node.score.max(score);
            }
        }
        Some(())
    }

    /// `stack__subtree_is_equivalent`.
    fn alike(&self, left: u32, right: u32) -> Option<bool> {
        let (a, b) = (self.inner(left)?, self.inner(right)?);
        let same = a.key == b.key && a.extra == b.extra && self.tokens.same(a.scanner, b.scanner);
        Some(left == right || (same && a.count == b.count))
    }

    /// `ts_parser__condense_stack`: drop ended stacks and join equal ones.
    fn condense(&mut self) -> Option<()> {
        self.stacks.retain(|stack| !stack.ended);
        let mut index = 0;
        'stacks: while let Some(stack) = self.stacks.get(index) {
            let score = self.stack_node(stack.node)?.score;
            for earlier in 0..index {
                let known = self.stack_node(self.stacks.get(earlier)?.node)?.score;
                if self.join(earlier, index)? {
                    continue 'stacks;
                }
                if score > known {
                    self.stacks.swap(earlier, index);
                }
            }
            index += 1;
        }
        self.stacks.truncate(MAX_STACKS);
        Some(())
    }

    /// The rule and children of every node below `root`.
    fn nodes_below(&self, root: u32) -> Option<HashMap<NodeKey, (RuleId, Vec<NodeKey>)>> {
        let mut nodes = HashMap::new();
        let mut pending = vec![root];
        while let Some(tree) = pending.pop() {
            self.spend(1)?;
            let tree = self.tree(tree)?;
            let Some(rule) = tree.rule.filter(|_| tree.count > 0) else {
                continue;
            };
            if !self.continues(rule) {
                let children = self.keys(self.children(tree), &mut pending)?;
                nodes.insert(tree.key, (rule, children));
                continue;
            }
            // Adze adds the elements of the second part to the first one by one.
            let mut parts = Path::from_slice(self.children(tree));
            let first = parts.remove(0);
            pending.push(first);
            let mut before = self.tree(first)?.key;
            parts.reverse();
            while let Some(part) = parts.pop() {
                self.spend(1)?;
                let part = self.tree(part)?;
                let Some(own) = part.rule else {
                    continue;
                };
                if self.continues(own) {
                    parts.extend(self.children(part).iter().copied().rev());
                    continue;
                }
                let mut children = vec![before];
                children.extend(self.keys(self.children(part), &mut pending)?);
                before.2 = part.key.2;
                nodes.insert(before, (RuleId(own.0.checked_add(1)?), children));
            }
        }
        Some(nodes)
    }

    /// The keys of the children that are no extras, which are `pending` then.
    fn keys(&self, children: &[u32], pending: &mut Vec<u32>) -> Option<Vec<NodeKey>> {
        let mut keys = Vec::with_capacity(children.len());
        for &child in children {
            if !self.is_extra(child) {
                keys.push(self.tree(child)?.key);
                pending.push(child);
            }
        }
        Some(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static SCANS: std::sync::OnceLock<Scans> = std::sync::OnceLock::new();

    /// Two stack nodes at one place, each on top of the other.
    fn circular<'a>(table: &'a ParseTable, readings: &'a Readings) -> Replay<'a, Tokens<'a>> {
        let tokens = Tokens {
            readings,
            scans: SCANS.get_or_init(Scans::default),
            at: HashMap::new(),
            empty: HashMap::new(),
            after: HashMap::new(),
            count: 1,
            end: 0,
            text_end: 0,
        };
        let primary = PrimaryStates {
            first: &[],
            counted: &[],
        };
        let states = States::new(table, primary, Vec::new());
        let mut replay = Replay::new(table, states, Vec::new(), tokens);
        let leaf = || Tree {
            key: (1, 0, 0),
            rule: None,
            extra: false,
            left_out: false,
            first: 0,
            count: 0,
            score: 0,
            scanner: None,
        };
        let trees = [replay.add(leaf()).unwrap(), replay.add(leaf()).unwrap()];
        let node = |below, tree| Node {
            state: StateId(0),
            end: 0,
            score: 0,
            links: smallvec![Link { below, tree }],
        };
        replay.nodes = vec![
            node(1, trees[0]),
            node(0, trees[0]),
            node(3, trees[1]),
            node(2, trees[1]),
        ];
        replay
    }

    #[test]
    fn a_walk_without_an_end_gives_up() {
        let (table, readings) = (ParseTable::default(), Readings::default());
        let circular = |table| circular(table, &readings);
        // Every step finds two more nodes to join.
        assert!(circular(&table).add_links(0, 2).is_none());
        // There is no way to the bottom.
        assert!(circular(&table).pop(0, None).is_none());
        // A path of a set length ends.
        assert!(circular(&table).pop(0, Some(5)).is_some());
    }
}
