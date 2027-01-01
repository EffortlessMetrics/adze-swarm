//! Parse as Tree-sitter does, for grammars that leave most decisions open.
//!
//! The driver follows every reading, and the best tree wins afterwards. In a
//! grammar such as the inline part of Markdown, Tree-sitter drops many readings
//! on the way, and its scanner gives each of the others different tokens. No
//! choice among finished trees repeats that. So here the stacks of
//! [`Replay`] read the text themselves.

use super::{After, Empties, Next, Refused, Replay, Source, States, Token, TreeSitterOrder};
use crate::glr_streaming_external_scanner::{
    GeneratedExternalStreamingScanner, make_generated_external_streaming_scanner,
};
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
use adze_glr_core::{Action, LexMode, ParseTable, SymbolMetadata};
use adze_ir::{RuleId, StateId, SymbolId};
use smallvec::{SmallVec, smallvec};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};

/// How many reads to remember.
const KNOWN_READS: usize = 64;

/// Position, scanner state and parser state of a read.
type Place = (u32, u32, u16);

/// Start, token, the scanner state behind it, and whether the scanner gave it.
type Read = (u32, Token, Option<u32>, bool);

/// A read, and what it gave.
type KnownRead = (Place, Option<Read>);

/// The tree that the stacks found.
pub(in super::super) struct Followed<'r, 'a> {
    pub(super) replay: &'r Replay<'a, Live<'a>>,
    pub(super) root: u32,
}

/// Tokens as the stacks ask for them.
pub(super) struct Live<'a> {
    language: &'static TSLanguage,
    input: &'a str,
    extras: &'a ExtraReader,
    adjacency: Adjacency,
    scanner: Option<RefCell<GeneratedExternalStreamingScanner<'a>>>,
    /// Scanner states by number. The first is the one before any token.
    states: RefCell<Vec<ExternalScannerSnapshot>>,
    numbers: RefCell<HashMap<ExternalScannerSnapshot, u32>>,
    /// The last reads. Stacks at one place mostly want the same token.
    known: RefCell<Vec<Option<KnownRead>>>,
    /// What [`Live::asked`] found.
    asked: Vec<OnceCell<Box<[bool]>>>,
    /// All tokens of the scanner.
    any: Vec<bool>,
    /// The modes of the lexer, each one once.
    modes: Vec<LexMode>,
    /// Fixed texts that begin like a word.
    keywords: Vec<SymbolId>,
    /// What [`Live::lexes_elsewhere`] found.
    elsewhere: RefCell<HashMap<(u32, bool), bool>>,
    /// The mode that last read a fixed text, by the text's first byte.
    last_text: Vec<Cell<Option<LexMode>>>,
    /// The mode that last read a word.
    last_word: Cell<Option<LexMode>>,
    /// Which symbols are fixed texts.
    texts: Vec<bool>,
    /// The tokens of the scanner.
    scanned_symbols: Vec<u16>,
    /// What [`Live::later`] found, by primary state.
    later: Vec<OnceCell<Box<[bool]>>>,
    /// The last place where the lexer found nothing, behind white space.
    stalled: Cell<usize>,
    /// Where the lexer or the scanner did what they must not do. No tree can be
    /// trusted then.
    broken: RefCell<Option<(usize, String)>>,
}

/// A mode of the lexer alone.
fn plain_mode(lex_state: u16) -> LexMode {
    LexMode {
        lex_state,
        external_lex_state: 0,
    }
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
        let place = (at, self.takes_keyword(states, state));
        let known = self.elsewhere.borrow().get(&place).copied();
        known.unwrap_or_else(|| {
            let mut modes = self.modes.iter();
            let found = modes.any(|mode| self.lexes_text(*mode, at, place.1));
            self.elsewhere.borrow_mut().insert(place, found);
            found
        })
    }

    /// As [`Self::lexes_useless_token`], but only try the modes that last read
    /// something like the text at `at`.
    fn soon_lexes_useless_token(&self, states: &States<'_>, state: StateId, at: u32) -> bool {
        let rest = self.input.as_bytes().get(at as usize..).unwrap_or_default();
        let first = rest.iter().find(|byte| !byte.is_ascii_whitespace());
        let text = first.and_then(|byte| self.last_text.get(usize::from(*byte)));
        if (text.and_then(Cell::get)).is_some_and(|mode| self.lexes_text(mode, at, false)) {
            return true;
        }
        let word = self.last_word.get();
        word.is_some_and(|mode| {
            self.takes_keyword(states, state) && self.lexes_text(mode, at, true)
        })
    }

    fn takes_keyword(&self, states: &States<'_>, state: StateId) -> bool {
        (self.keywords.iter()).any(|keyword| !states.actions(state, *keyword).is_empty())
    }

    /// Whether the lexer reads a fixed text at `at` in this mode, or a word if
    /// that counts.
    fn lexes_text(&self, mode: LexMode, at: u32, or_word: bool) -> bool {
        // Unlike `lex_in`, this must leave no trace. Another state's extra
        // is not part of the text, and its failure is not one of this parse.
        let token = driver_candidate(
            self.language,
            self.input,
            at as usize,
            mode,
            Trivia::new(self.adjacency, Extras::Return),
            |_, span| Some(span.end),
        );
        token.is_ok_and(|token| {
            if self.is_word(token.kind) {
                or_word
            } else {
                self.is_text(token.kind)
            }
        })
    }

    fn is_word(&self, symbol: u32) -> bool {
        let word = u32::from(self.language.keyword_capture_token);
        word != 0 && symbol == word
    }

    fn is_text(&self, symbol: u32) -> bool {
        self.texts.get(symbol as usize) == Some(&true)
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
            Ok(token) => {
                let first = self.input.as_bytes().get(token.start as usize);
                if self.is_word(token.kind) {
                    self.last_word.set(Some(plain_mode(mode.lex_state)));
                } else if self.is_text(token.kind)
                    && let Some(last) =
                        first.and_then(|first| self.last_text.get(usize::from(*first)))
                {
                    last.set(Some(plain_mode(mode.lex_state)));
                }
                return Some(token);
            }
            Err(CandidateError::Lex(StreamingInternalLexError::NoProgress { pos })) => {
                self.stalled.set(self.stalled.get().max(pos));
            }
            Err(error) => self.stop(error.checkpoint(at as usize), error.to_string()),
        }
        None
    }

    /// The token that the scanner gives in error mode, if `state` has no use for
    /// it. That token ends the stack in any case.
    fn useless(
        &self,
        states: &States<'_>,
        state: StateId,
        at: u32,
        before: Option<u32>,
    ) -> Option<Next> {
        let asked = (before.unwrap_or(0), &*self.any);
        let (token, after) = self.scan(states, state, at, asked)?;
        let symbol = SymbolId(u16::try_from(token.kind).ok()?);
        let used =
            states.table.extras.contains(&symbol) || !states.actions(state, symbol).is_empty();
        if used || self.broken.borrow().is_some() {
            return None;
        }
        let read = Token {
            symbol: token.kind,
            end: token.end,
            extra: false,
        };
        let after = After {
            read: Empties::default(),
            scanner: Some(after),
            scanned: true,
        };
        Some((token.start, read, after))
    }

    /// The tokens that the scanner is asked for in the states that Tree-sitter
    /// has as one with `state`.
    fn asked(&self, states: &States<'_>, state: StateId) -> &[bool] {
        let known = self.asked.get(usize::from(states.primary(state)));
        let find = || {
            let mut asked = states.asked(state);
            for twin in states.twins(state) {
                let more = states.asked(*twin);
                asked.resize(asked.len().max(more.len()), false);
                for (asked, more) in asked.iter_mut().zip(more) {
                    *asked |= more;
                }
            }
            asked.into_boxed_slice()
        };
        known.map_or(&[], |known| known.get_or_init(find))
    }

    /// See [`States::asked_later`], for all of the states that Tree-sitter has
    /// as one.
    fn later(&self, states: &States<'_>, state: StateId) -> &[bool] {
        let known = self.later.get(usize::from(states.primary(state)));
        let find = || {
            let asked = match states.twins(state) {
                [] => states.asked_later(state),
                twins => states.asked_later_in(state, twins),
            };
            asked.into_boxed_slice()
        };
        known.map_or(&[], |known| known.get_or_init(find))
    }

    fn read(
        &self,
        states: &States<'_>,
        state: StateId,
        at: u32,
        before: Option<u32>,
    ) -> Option<Read> {
        let first = before.unwrap_or(0);
        let mut scanned = self.scan(states, state, at, (first, self.asked(states, state)));
        let mut lexed = None;
        if scanned.is_none() {
            lexed = self.lex(states, state, at);
            // Tree-sitter takes the empty token before the end of the input, and
            // before a token behind white space.
            let end = u32::from(states.table.eof_symbol.0);
            if self.scanner.is_some()
                && lexed.is_none_or(|token| token.kind == end || token.start > at)
            {
                let later = self.later(states, state);
                if !later.is_empty() {
                    scanned = self.scan(states, state, at, (first, later));
                }
            }
            if scanned.is_none() && lexed.is_none() && self.scanner.is_some() {
                // `ts_parser__lex` in error mode: any token of the scanner. A
                // token without a use ends the stack in any case.
                let used = |symbol: &u16| {
                    let symbol = SymbolId(*symbol);
                    states.table.extras.contains(&symbol)
                        || !states.actions(state, symbol).is_empty()
                };
                // Some scanners read up to the end of the text here, so ask
                // only if that can matter.
                if !self.scanned_symbols.iter().any(used)
                    || self.soon_lexes_useless_token(states, state, at)
                {
                    let token = Token {
                        symbol: Self::UNREAD,
                        end: at,
                        extra: false,
                    };
                    return Some((at, token, before, false));
                }
                scanned = self.scan(states, state, at, (first, &self.any));
                scanned = scanned.filter(|(token, _)| {
                    let used = u16::try_from(token.kind).is_ok_and(|symbol| used(&symbol));
                    !used || !self.lexes_useless_token(states, state, at)
                });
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
        (state, plain): (StateId, bool),
        end: u32,
        (_, scanner): (Empties, Option<u32>),
    ) -> Option<Next> {
        let place = (end, scanner.unwrap_or(0), state.0);
        let slot = (end ^ place.1.wrapping_mul(7) ^ u32::from(state.0).wrapping_mul(13)) as usize;
        let slot = slot % KNOWN_READS;
        let known = self.known.borrow().get(slot).copied().flatten();
        let known = known.filter(|known| known.0 == place);
        let (start, token, scanner, scanned) = match known {
            Some((_, found)) => found,
            None => {
                let found = self.read(states, state, end, scanner);
                if let Some(slot) = self.known.borrow_mut().get_mut(slot) {
                    *slot = Some((place, found));
                }
                found
            }
        }?;
        if token.symbol == Self::UNREAD && !plain {
            return self.useless(states, state, end, scanner);
        }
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

/// Parse `input` with Tree-sitter's own steps, and turn the tree into the
/// result. `None` there means that the tree is too large.
/// An error comes with its place.
pub(in super::super) fn follow<'a, T>(
    input: &'a str,
    language: &'static TSLanguage,
    table: &'a ParseTable,
    extras: &'a ExtraReader,
    finish: impl FnOnce(&Followed<'_, 'a>) -> Option<T>,
) -> Result<T, (usize, GlrError)> {
    let scanner = (language.external_scanner.scan)
        .map(|_| make_generated_external_streaming_scanner(language).with_extras(extras));
    let stop = |reason: &str| (0, GlrError::Parse(reason.to_owned()));
    let first = scanner.as_ref().map(BranchExternalScanner::snapshot);
    let first = first
        .unwrap_or_else(|| Some(ExternalScannerSnapshot::empty()))
        .ok_or_else(|| stop("the external scanner cannot save its state"))?;
    let primary_states = primary_states(language, table)
        .ok_or_else(|| stop("the generated table has no primary states"))?;
    let modes: BTreeSet<_> = table.lex_modes.iter().map(|mode| mode.lex_state).collect();
    let fixed = table.symbol_metadata.iter().filter(is_text);
    let mut texts = vec![false; language.symbol_count as usize];
    for symbol in fixed.clone() {
        if let Some(text) = texts.get_mut(usize::from(symbol.symbol_id.0)) {
            *text = true;
        }
    }
    let scanned_symbols = (scanner.as_ref())
        .map(GeneratedExternalStreamingScanner::symbols)
        .unwrap_or_default();
    let keywords = fixed
        .filter(|symbol| symbol.name.starts_with(char::is_alphabetic))
        .map(|symbol| symbol.symbol_id);
    let live = Live {
        language,
        input,
        extras,
        adjacency: Adjacency::new(language),
        later: vec![OnceCell::new(); scanner.as_ref().map_or(0, |_| primary_states.first.len())],
        scanner: scanner.map(RefCell::new),
        states: RefCell::new(vec![first.clone()]),
        numbers: RefCell::new(HashMap::from([(first, 0)])),
        known: RefCell::new(vec![None; KNOWN_READS]),
        asked: vec![OnceCell::new(); primary_states.first.len()],
        any: vec![true; table.external_token_count],
        modes: modes.into_iter().map(plain_mode).collect(),
        keywords: keywords.collect(),
        elsewhere: RefCell::default(),
        last_text: vec![Cell::new(None); 256],
        last_word: Cell::new(None),
        texts,
        scanned_symbols,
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
        // The tree does not need the stacks.
        replay.nodes = Vec::new();
        let tree = Followed {
            replay: &replay,
            root,
        };
        return finish(&tree).ok_or_else(|| stop("the parse forest is too large"));
    }
    // Stacks are left if it gave up.
    if !replay.stacks.is_empty() {
        return Err(stop("the input leaves too many readings open"));
    }
    let (tokens, states) = (&replay.tokens, &replay.states);
    let mut furthest: Option<Refused> = None;
    for mut refused in std::mem::take(&mut replay.refused) {
        let Refused { start, state, .. } = refused;
        if (refused.token).is_some_and(|token| token.symbol == Live::UNREAD) {
            let next = tokens.useless(states, state, start, refused.scanner);
            refused.token = next.as_ref().map(|next| next.1);
            refused.start = next.map_or(start, |next| next.0);
        }
        if furthest.is_none_or(|known| refused.start > known.start) {
            furthest = Some(refused);
        }
    }
    if let Some((at, reason)) = tokens.broken.take() {
        return Err((at, GlrError::Lex(reason)));
    }
    let Some(Refused {
        token,
        start,
        state,
        ..
    }) = furthest
    else {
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

/// Key and rule of a node, and how many of the nodes before it that have no
/// parent yet are its children.
pub(super) type Walked = (super::NodeKey, Option<RuleId>, usize);

enum Work {
    Visit(u32),
    Node(Walked),
}

impl Followed<'_, '_> {
    /// Its nodes for [`adze_glr_core::Driver::forest_of`].
    pub(in super::super) fn forest(&self) -> Option<Vec<FinishedNode>> {
        let mut nodes: Vec<FinishedNode> = Vec::new();
        let mut open: Vec<u32> = Vec::new();
        self.replay
            .walk(self.root, |((symbol, start, end), rule, count)| {
                let children = open.split_off(open.len().checked_sub(count)?);
                open.push(u32::try_from(nodes.len()).ok()?);
                let symbol = SymbolId(u16::try_from(symbol).ok()?);
                nodes.push((symbol, (start as usize, end as usize), rule, children));
                Some(())
            })?;
        Some(nodes)
    }
}

impl<S: Source> Replay<'_, S> {
    /// Pass each node below `root` to `add`, children first and without extras.
    pub(super) fn walk(&self, root: u32, mut add: impl FnMut(Walked) -> Option<()>) -> Option<()> {
        let mut pending = vec![Work::Visit(root)];
        while let Some(work) = pending.pop() {
            if crate::parse_stop::requested() {
                return None;
            }
            let tree = match work {
                Work::Visit(tree) => self.tree(tree)?,
                Work::Node(node) => {
                    add(node)?;
                    continue;
                }
            };
            let syntax = |children: &[u32]| {
                let syntax = children
                    .iter()
                    .copied()
                    .filter(|&child| !self.is_extra(child));
                syntax.collect::<SmallVec<[u32; 8]>>()
            };
            let Some(rule) = tree.rule.filter(|rule| self.continues(*rule)) else {
                if tree.count == 0 {
                    add((tree.key, tree.rule, 0))?;
                    continue;
                }
                let children = syntax(self.children(tree));
                pending.push(Work::Node((tree.key, tree.rule, children.len())));
                pending.extend(children.into_iter().rev().map(Work::Visit));
                continue;
            };
            debug_assert!(self.continues(rule));
            // Adze adds the elements of the second part to the first one by one.
            let mut later = Vec::new();
            let mut parts: SmallVec<[u32; 8]> =
                syntax(self.children(tree)).into_iter().rev().collect();
            let first = parts.pop()?;
            let mut key = self.tree(first)?.key;
            while let Some(part) = parts.pop() {
                let part = self.tree(part)?;
                let own = part.rule?;
                let children = syntax(self.children(part));
                if self.continues(own) {
                    parts.extend(children.into_iter().rev());
                    continue;
                }
                key.2 = part.key.2;
                let count = 1 + children.len();
                later.extend(children.into_iter().map(Work::Visit));
                later.push(Work::Node((
                    key,
                    Some(RuleId(own.0.checked_add(1)?)),
                    count,
                )));
            }
            pending.extend(later.into_iter().rev());
            pending.push(Work::Visit(first));
        }
        Some(())
    }
}
