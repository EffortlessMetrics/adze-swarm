//! Parse as Tree-sitter does, for grammars that leave most decisions open.
//!
//! The driver follows every reading, and the best tree wins afterwards. In a
//! grammar such as the inline part of Markdown, Tree-sitter drops many readings
//! on the way, and its scanner gives each of the others different tokens. No
//! choice among finished trees repeats that. So here the stacks of
//! [`Replay`] read the text themselves.

use super::{After, Empties, Next, Replay, Source, States, Token, TreeSitterOrder};
use crate::glr_streaming_external_scanner::GeneratedExternalStreamingScanner;
use crate::glr_streaming_internal_lexer::{
    CandidateError, Extras, StreamingInternalLexError, Trivia, driver_candidate,
};
use crate::glr_streaming_runtime::ExtraReader;
use crate::glr_streaming_runtime::packed::primary_states;
use crate::lex::native_callback::Adjacency;
use crate::pure_parser::TSLanguage;
use adze_glr_core::driver::{
    BranchExternalScanner, ExternalScannerSnapshot, FinishedNode, GlrError, GlrUnexpectedToken,
};
use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{Action, Driver, Forest, LexMode, ParseTable, SymbolMetadata};
use adze_ir::{RuleId, StateId, SymbolId};
use smallvec::{SmallVec, smallvec};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// Position, scanner state and parser state of a read.
type Place = (u32, u32, u16);

/// Start, token, the scanner state behind it, and whether the scanner gave it.
type Read = (u32, Token, Option<u32>, bool);

/// Tokens as the stacks ask for them.
struct Live<'a> {
    language: &'static TSLanguage,
    input: &'a str,
    extras: &'a ExtraReader,
    adjacency: Adjacency,
    scanner: Option<RefCell<GeneratedExternalStreamingScanner<'a>>>,
    /// Scanner states by number. The first is the one before any token.
    states: RefCell<Vec<ExternalScannerSnapshot>>,
    numbers: RefCell<HashMap<ExternalScannerSnapshot, u32>>,
    known: RefCell<HashMap<Place, Option<Read>>>,
    /// The modes of the lexer, each one once.
    modes: Vec<LexMode>,
    /// Fixed texts that begin like a word.
    keywords: Vec<SymbolId>,
    /// What [`Live::lexes_elsewhere`] found.
    elsewhere: RefCell<HashMap<u32, (bool, bool)>>,
    /// What [`Live::later`] found, by primary state.
    later: RefCell<Vec<Option<Rc<[bool]>>>>,
    /// The last place where the lexer found nothing, behind white space.
    stalled: Cell<usize>,
    /// Where the lexer or the scanner did what they must not do. No tree can be
    /// trusted then.
    broken: RefCell<Option<(usize, String)>>,
}

fn is_text(symbol: &&SymbolMetadata) -> bool {
    symbol.is_visible && !symbol.is_named
}

impl Live<'_> {
    fn number(&self, state: ExternalScannerSnapshot) -> u32 {
        let mut states = self.states.borrow_mut();
        let mut numbers = self.numbers.borrow_mut();
        *numbers.entry(state).or_insert_with_key(|state| {
            states.push(state.clone());
            states.len() as u32 - 1
        })
    }

    /// A token of the external scanner, and its state behind it.
    fn scan(
        &self,
        states: &States<'_>,
        state: StateId,
        at: u32,
        (before, asked): (u32, &[bool]),
    ) -> Option<(NextToken, u32)> {
        let mut scanner = self.scanner.as_ref()?.borrow_mut();
        let scanner: &mut dyn BranchExternalScanner = &mut *scanner;
        let before = self.states.borrow().get(before as usize)?.clone();
        // The lexer reads extras with parts from the restored state.
        if !scanner.restore(&before) || !asked.contains(&true) {
            return None;
        }
        let mode = states.table.lex_mode(state);
        let token = scanner.scan(self.input, at as usize, asked, mode)?;
        let Some(after) = scanner.snapshot() else {
            let reason = "the external scanner cannot save its state";
            self.stop(at as usize, reason.to_owned());
            return None;
        };
        Some((token, self.number(after)))
    }

    fn stop(&self, at: usize, reason: String) {
        self.broken.borrow_mut().get_or_insert((at, reason));
    }

    /// The longest token for any of the states that Tree-sitter has as one.
    fn lex(&self, states: &States<'_>, state: StateId, at: u32) -> Option<NextToken> {
        let table = states.table;
        let mut modes: SmallVec<[_; 4]> = smallvec![table.lex_mode(state)];
        for twin in states.twins(state) {
            let mode = table.lex_mode(*twin);
            if modes.iter().all(|known| known.lex_state != mode.lex_state) {
                modes.push(mode);
            }
        }
        let mut best: Option<NextToken> = None;
        for token in modes.iter().filter_map(|mode| self.lex_in(*mode, at)) {
            if best.is_none_or(|best| token.end > best.end) {
                best = Some(token);
            }
        }
        best
    }

    /// Whether Tree-sitter's lexer finds a token at `at` that `state` has no use
    /// for. It reads a fixed text of any other state. Patterns of other states
    /// clash more often, so Tree-sitter keeps them apart, except for the word:
    /// where a keyword can come, its lexer reads every name.
    fn lexes_useless_token(&self, states: &States<'_>, state: StateId, at: u32) -> bool {
        let known = self.elsewhere.borrow().get(&at).copied();
        let (text, word) = known.unwrap_or_else(|| {
            let found = self.lexes_elsewhere(states.table, at);
            self.elsewhere.borrow_mut().insert(at, found);
            found
        });
        text || word
            && (self.keywords.iter()).any(|keyword| !states.actions(state, *keyword).is_empty())
    }

    /// Whether some mode of the lexer reads a fixed text at `at`, and whether
    /// one reads a word.
    fn lexes_elsewhere(&self, table: &ParseTable, at: u32) -> (bool, bool) {
        let word = u32::from(self.language.keyword_capture_token);
        let mut found = (false, false);
        for mode in &self.modes {
            // Unlike `lex_in`, this must leave no trace. Another state's extra
            // is not part of the text, and its failure is not one of this parse.
            let token = driver_candidate(
                self.language,
                self.input,
                at as usize,
                *mode,
                Trivia::new(self.adjacency, Extras::Return),
                |_, span| Some(span.end),
            );
            let Ok(token) = token else {
                continue;
            };
            if word != 0 && token.kind == word {
                found.1 = true;
                continue;
            }
            let mut texts = table.symbol_metadata.iter().filter(is_text);
            if texts.any(|symbol| u32::from(symbol.symbol_id.0) == token.kind) {
                found.0 = true;
                break;
            }
        }
        found
    }

    /// See [`States::asked_later`], for all of the states that Tree-sitter has
    /// as one.
    fn later(&self, states: &States<'_>, state: StateId) -> Rc<[bool]> {
        let find = || {
            let mut asked = states.asked_later(state);
            for twin in states.twins(state) {
                let more = states.asked_later(*twin);
                asked.resize(asked.len().max(more.len()), false);
                for (asked, more) in asked.iter_mut().zip(more) {
                    *asked |= more;
                }
            }
            asked.into()
        };
        let mut known = self.later.borrow_mut();
        let first = usize::from(states.primary(state));
        if known.len() <= first {
            known.resize(first + 1, None);
        }
        let known = known.get_mut(first);
        known.map_or_else(Rc::default, |known| {
            Rc::clone(known.get_or_insert_with(find))
        })
    }

    /// Whether the line goes on for more than 2,000 bytes behind `at`.
    fn in_long_line(&self, at: u32) -> bool {
        let rest = self.input.as_bytes().get(at as usize..);
        let next = rest.and_then(|rest| rest.get(..=2_000));
        next.is_some_and(|next| !next.contains(&b'\n'))
    }

    fn lex_in(&self, mode: LexMode, at: u32) -> Option<NextToken> {
        let trivia = Trivia::new(self.adjacency, Extras::Return);
        let skipped = |symbol, span| self.extras.lexed(self.input, symbol, span);
        let token = driver_candidate(
            self.language,
            self.input,
            at as usize,
            mode,
            trivia,
            skipped,
        );
        match token {
            Ok(token) => return Some(token),
            Err(CandidateError::Lex(StreamingInternalLexError::NoProgress { pos })) => {
                self.stalled.set(self.stalled.get().max(pos));
            }
            Err(error) => self.stop(error.checkpoint(at as usize), error.to_string()),
        }
        None
    }

    fn read(
        &self,
        states: &States<'_>,
        state: StateId,
        at: u32,
        before: Option<u32>,
    ) -> Option<Read> {
        let first = before.unwrap_or(0);
        let mut asked = states.asked(state);
        for twin in states.twins(state) {
            let more = states.asked(*twin);
            asked.resize(asked.len().max(more.len()), false);
            for (asked, more) in asked.iter_mut().zip(more) {
                *asked |= more;
            }
        }
        let mut scanned = self.scan(states, state, at, (first, &asked));
        let mut lexed = None;
        if scanned.is_none() {
            lexed = self.lex(states, state, at);
            // Tree-sitter takes the empty token before the end of the input, and
            // before a token behind white space.
            let end = u32::from(states.table.eof_symbol.0);
            if lexed.is_none_or(|token| token.kind == end || token.start > at) {
                let later = self.later(states, state);
                if !later.is_empty() {
                    scanned = self.scan(states, state, at, (first, &later));
                }
            }
            // `ts_parser__lex` in error mode: any token of the scanner, unless
            // the lexer finds one. It takes longer to ask, except where a
            // scanner can read on for a long time.
            let useless = || self.lexes_useless_token(states, state, at);
            if scanned.is_none() && lexed.is_none() && !(self.in_long_line(at) && useless()) {
                let any = vec![true; states.table.external_token_count];
                scanned = self.scan(states, state, at, (first, &any));
                // A token without a use ends the stack in any case.
                let used = |kind| {
                    let symbol = u16::try_from(kind).map(SymbolId);
                    symbol.is_ok_and(|symbol| {
                        states.table.extras.contains(&symbol)
                            || !states.actions(state, symbol).is_empty()
                    })
                };
                scanned = scanned.filter(|(token, _)| !used(token.kind) || !useless());
            }
        }
        let (token, after) = match scanned {
            Some((token, after)) => (token, Some(after)),
            None => (lexed?, before),
        };
        if self.broken.borrow().is_some() {
            return None;
        }
        let symbol = SymbolId(u16::try_from(token.kind).ok()?);
        let extra = states.table.extras.contains(&symbol)
            && match states.actions(state, symbol) {
                [] => true,
                [Action::Shift(to)] => states.primary(*to) == states.primary(state),
                _ => false,
            };
        let after = match (extra && scanned.is_none(), &self.scanner) {
            (true, Some(scanner)) => {
                let known = self
                    .states
                    .borrow()
                    .get(before.unwrap_or(0) as usize)?
                    .clone();
                let next = scanner.borrow_mut().after_extra(self.input, token, &known);
                next.map(|next| self.number(next)).or(after)
            }
            _ => after,
        };
        let read = Token {
            symbol: token.kind,
            end: token.end,
            extra,
        };
        Some((token.start, read, after, scanned.is_some()))
    }
}

impl Source for Live<'_> {
    fn next(
        &self,
        states: &States<'_>,
        state: StateId,
        end: u32,
        (_, scanner): (Empties, Option<u32>),
    ) -> Option<Next> {
        let place = (end, scanner.unwrap_or(0), state.0);
        let known = self.known.borrow().get(&place).copied();
        let (start, token, scanner, scanned) = known.unwrap_or_else(|| {
            let found = self.read(states, state, end, scanner);
            self.known.borrow_mut().insert(place, found);
            found
        })?;
        let after = After {
            read: Empties::default(),
            scanner,
            scanned,
        };
        Some((start, token, after))
    }

    fn word(
        &self,
        states: &States<'_>,
        state: StateId,
        start: u32,
        token: Token,
    ) -> Option<SymbolId> {
        let name = u32::from(self.language.keyword_capture_token);
        if name == 0 || token.symbol == name {
            return None;
        }
        let word = self.lex(states, state, start)?;
        let same = (word.start, word.end, word.kind) == (start, token.end, name);
        same.then(|| u16::try_from(word.kind).ok().map(SymbolId))?
    }

    fn same(&self, left: Option<u32>, right: Option<u32>) -> bool {
        let states = self.states.borrow();
        // One that has no token of the scanner is like one whose scanner
        // remembers nothing.
        let bytes = |state: Option<u32>| {
            let state = state.and_then(|state| states.get(state as usize));
            (state.map(ExternalScannerSnapshot::as_bytes)).unwrap_or_default()
        };
        left == right || bytes(left) == bytes(right)
    }

    fn count(&self) -> usize {
        self.input.len()
    }

    fn text_end(&self) -> u32 {
        self.input.len() as u32
    }
}

/// Parse `input` with Tree-sitter's own steps. An error comes with its place.
pub(in super::super) fn follow(
    driver: &Driver<'_>,
    input: &str,
    language: &'static TSLanguage,
    table: &ParseTable,
    extras: &ExtraReader,
    scanner: Option<GeneratedExternalStreamingScanner<'_>>,
) -> Result<Forest, (usize, GlrError)> {
    let stop = |reason: &str| (0, GlrError::Parse(reason.to_owned()));
    let first = scanner.as_ref().map(BranchExternalScanner::snapshot);
    let first = first
        .unwrap_or_else(|| Some(ExternalScannerSnapshot::empty()))
        .ok_or_else(|| stop("the external scanner cannot save its state"))?;
    let primary_states = primary_states(language, table)
        .ok_or_else(|| stop("the generated table has no primary states"))?;
    let modes: BTreeSet<_> = table.lex_modes.iter().map(|mode| mode.lex_state).collect();
    let mode = |lex_state| LexMode {
        lex_state,
        external_lex_state: 0,
    };
    let texts = table.symbol_metadata.iter().filter(is_text);
    let keywords = texts
        .filter(|symbol| symbol.name.starts_with(char::is_alphabetic))
        .map(|symbol| symbol.symbol_id);
    let live = Live {
        language,
        input,
        extras,
        adjacency: Adjacency::new(language),
        scanner: scanner.map(RefCell::new),
        states: RefCell::new(vec![first.clone()]),
        numbers: RefCell::new(HashMap::from([(first, 0)])),
        known: RefCell::default(),
        modes: modes.into_iter().map(mode).collect(),
        keywords: keywords.collect(),
        elsewhere: RefCell::default(),
        later: RefCell::default(),
        stalled: Cell::new(0),
        broken: RefCell::default(),
    };
    let mut replay = TreeSitterOrder::replay(language, table, primary_states, live);
    if let Some(first) = replay.nodes.first_mut() {
        first.end = language.text_start(input.as_bytes()) as u32;
    }
    let root = replay.run();
    if let Some((at, reason)) = replay.tokens.broken.take() {
        return Err((at, GlrError::Lex(reason)));
    }
    if let Some(root) = root {
        let forest = replay.forest(root);
        return forest
            .and_then(|nodes| driver.forest_of(nodes))
            .ok_or_else(|| stop("the parse forest is too large"));
    }
    // Stacks are left if it gave up.
    let refused = replay.refused.filter(|_| replay.stacks.is_empty());
    let Some((token, start, state)) = refused else {
        return Err(stop("the input leaves too many readings open"));
    };
    let (start, end) = match token {
        Some(token) => (start as usize, token.end as usize),
        None => {
            let start = replay.tokens.stalled.get().max(start as usize);
            (start, start)
        }
    };
    let row = table.action_table.get(usize::from(state.0));
    let expected = (row.into_iter().flatten())
        .zip(&table.index_to_symbol)
        .filter(|(cell, _)| !cell.is_empty());
    let found = token.and_then(|token| u16::try_from(token.symbol).ok());
    let error = GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
        byte_start: start,
        byte_end: end,
        found: found.map(SymbolId),
        found_is_eof: start >= input.len(),
        expected: expected.map(|(_, symbol)| *symbol).collect(),
    }));
    Err((start, error))
}

enum Work {
    Visit(usize),
    /// Make a node over the last nodes that have no parent yet.
    Node(super::NodeKey, Option<RuleId>, usize),
}

impl<S: Source> Replay<'_, S> {
    fn forest(&self, root: usize) -> Option<Vec<FinishedNode>> {
        let mut nodes: Vec<FinishedNode> = Vec::new();
        let mut open: Vec<u32> = Vec::new();
        let mut pending = vec![Work::Visit(root)];
        while let Some(work) = pending.pop() {
            let tree = match work {
                Work::Visit(tree) => self.trees.get(tree)?,
                Work::Node((symbol, start, end), rule, count) => {
                    let children = open.split_off(open.len().checked_sub(count)?);
                    open.push(u32::try_from(nodes.len()).ok()?);
                    let symbol = SymbolId(u16::try_from(symbol).ok()?);
                    nodes.push((symbol, (start as usize, end as usize), rule, children));
                    continue;
                }
            };
            let syntax = |children: &[usize]| {
                let syntax = children
                    .iter()
                    .copied()
                    .filter(|&child| !self.is_extra(child));
                syntax.collect::<Vec<_>>()
            };
            let Some(rule) = tree.rule.filter(|rule| self.continues(*rule)) else {
                let children = syntax(&tree.children);
                pending.push(Work::Node(tree.key, tree.rule, children.len()));
                pending.extend(children.into_iter().rev().map(Work::Visit));
                continue;
            };
            debug_assert!(self.continues(rule));
            // Adze adds the elements of the second part to the first one by one.
            let mut later = Vec::new();
            let mut parts: Vec<usize> = syntax(&tree.children).into_iter().rev().collect();
            let first = parts.pop()?;
            let mut key = self.trees.get(first)?.key;
            while let Some(part) = parts.pop() {
                let part = self.trees.get(part)?;
                let own = part.rule?;
                let children = syntax(&part.children);
                if self.continues(own) {
                    parts.extend(children.into_iter().rev());
                    continue;
                }
                key.2 = part.key.2;
                let count = 1 + children.len();
                later.extend(children.into_iter().map(Work::Visit));
                later.push(Work::Node(key, Some(RuleId(own.0.checked_add(1)?)), count));
            }
            pending.extend(later.into_iter().rev());
            pending.push(Work::Visit(first));
        }
        Some(nodes)
    }
}
