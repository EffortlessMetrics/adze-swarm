//! Parse with recovery: one mistake gives one error, and the text around it
//! stays in the tree.
//!
//! Every repair is tried on the real stacks, which are rewound afterwards. A
//! repair is accepted when the parser can then read the next few tokens or
//! finish. The deterministic runtime parser follows the same order and costs,
//! so both engines report the same mistake in the same place.

use super::graph::{Arrival, Head, HeadShapes, Mark, Shapes};
use super::nodes::NodeId;
use super::{
    BranchExternalScanner, Driver, ExternalScannerSnapshot, GlrError, GlrState, GlrUnexpectedToken,
    Parked, Scan, Skipped, leaf_actions, some_mode_reads_text,
};
use crate::forest_view::Forest;
use crate::lexical_commitment::{CandidateOrigin, TokenCandidate, select_candidate};
use crate::parse_forest::ERROR_SYMBOL;
use crate::ts_lexer::NextToken;
use crate::{Action, LexMode, StateId, SymbolId};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

/// Tokens a repair must read before the text after it counts as understood.
const PROOF: usize = 3;
/// Lexer and table steps one parse may spend looking for repairs. Input that
/// uses it up still parses, but skips each bad token as it meets it.
const SEARCH_STEPS: usize = 1 << 17;
/// Bytes that a failing lexer reads for the price of one step.
const BYTES_PER_STEP: usize = 64;
/// Stack links that a trial follows for the price of one step. An ambiguous
/// grammar can follow a great many of them for each token.
const LINKS_PER_STEP: usize = 16;
/// Bytes that naming whole tokens may read. Afterwards an unusable token is
/// all the text up to the next whitespace.
const SCANNED_BYTES: usize = 1 << 25;
/// Steps one error may take from that allowance.
const STEPS_PER_ERROR: usize = 1 << 12;
/// Steps one parse may spend on runs of missing symbols that explain nothing.
/// In very ambiguous grammars almost any symbol fits, so such a search visits
/// a great many runs and rarely finds one.
const FRUITLESS_RUN_STEPS: usize = 1 << 14;
/// Steps for closing the open parts of an unfinished input, spent at most
/// once because only the end of the input asks for it.
const CLOSING_STEPS: usize = 1 << 15;
/// How far one error may discard input or finished stack entries.
const MAX_SKIPPED_TOKENS: usize = 16;
const MAX_DISCARDED_ENTRIES: usize = 64;
/// How far a guessed symbol is followed to see whether it takes the place of
/// one that is really there, as in an unknown setting before a known one.
const GUESS_TOKENS: usize = 8;
/// How far a missing symbol must let the parser read to be preferred to leaving
/// out the token, if leaving it out only leads to another mistake before that.
/// Without its `)`, a call takes the whole next line as more arguments.
const FAR_TOKENS: usize = 24;
/// How many stack entries below a mistake a missing symbol may lie, if it
/// explains the mistake. Without `match`, its `{` is the first surprise.
const MAX_EARLIER_ENTRIES: usize = 12;
/// Steps one error may spend on that, and one parse if nothing comes of it.
const EARLIER_STEPS: usize = 1 << 12;
const FRUITLESS_EARLIER_STEPS: usize = 1 << 13;
/// What guessing a missing symbol costs next to discarding one token, when
/// the guess explains only part of what follows.
const INSERTION_COST: usize = 2;
/// The most symbols that one repair adds before the unusable token, such as a
/// whole missing `name = value ;`.
const MAX_INSERTED: usize = 6;
/// The same for leaving out only the unusable token.
const PARTIAL_SKIP_COST: usize = 2;
/// Extra cost of losing everything before the error.
const RESTART_COST: usize = 8;

/// Why a lexer mode produced no token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LexRefusal {
    /// No token of this mode starts at this byte, which follows any skipped
    /// extras.
    NoToken {
        /// Byte where matching stopped.
        at: usize,
        /// One past the last byte that the lexer looked at. A pattern such
        /// as `a+b` can read the whole input before it fails.
        read_to: usize,
    },
    /// The lexer broke its contract. Recovery never reads past this place.
    Broken {
        /// Byte where the lexer failed.
        at: usize,
        /// What went wrong.
        message: String,
    },
}

/// A parse that reached the end of its input.
pub struct RecoveredParse {
    /// Every parse of the repaired input.
    pub forest: Forest,
    /// One entry for each mistake, in the order it was met. A mistake lists
    /// the terminals that were valid before any repair.
    pub errors: Vec<GlrUnexpectedToken>,
}

/// Why no tree could be built.
#[derive(Debug)]
pub struct RecoveryFailure {
    /// The error that ended the parse.
    pub error: GlrError,
    /// The mistakes met before it, in order.
    pub mistakes: Vec<GlrUnexpectedToken>,
}

/// The input at one position, as the live stacks read it.
enum Read {
    Token(SymbolId, (usize, usize)),
    Refused(usize),
}

/// Stacks that stopped at a token none of them can use.
struct Rejected {
    /// The token and its end, unless no live stack reads this text.
    found: Option<(SymbolId, usize)>,
    start: usize,
    heads: Vec<Head>,
    skipped: Skipped,
}

/// Stacks beside those in [`GlrState::heads`]. A stack can read a shorter
/// operator or its own scanner token, so stacks can be at different positions.
#[derive(Default)]
struct Frontier {
    ahead: BTreeMap<usize, Parked>,
    /// The stacks that got furthest among those that stopped.
    rejected: Option<Rejected>,
    /// How much input was read before the last step failed.
    checkpoint: usize,
}

impl Frontier {
    fn reject(&mut self, stopped: Rejected) {
        match &mut self.rejected {
            Some(known) if known.start > stopped.start => {}
            Some(known) if known.start == stopped.start => known.heads.extend(stopped.heads),
            known => *known = Some(stopped),
        }
    }
}

/// What the stacks shifted, from the least to the most telling.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shifted {
    Extra,
    /// A token without text, such as an automatic semicolon. It fits anywhere
    /// and proves nothing about the input.
    Empty,
    Text,
}

/// What one step did.
enum Step {
    /// The live stacks are now at `pos`. `read` is the end of the text that
    /// some stack shifted.
    Moved {
        pos: usize,
        read: Option<(usize, Shifted)>,
    },
    /// The end of the input was read.
    Finished,
    /// No stack can go on. The live stacks are those before the token.
    Refused {
        found: Option<(SymbolId, usize)>,
        start: usize,
    },
}

/// What a trial could read.
struct Advance {
    tokens: usize,
    /// Start of the first token that it did not read.
    position: usize,
    /// The parse was complete at the end of the input.
    finished: bool,
}

/// The way past one unusable token.
#[derive(Debug)]
enum Repair {
    /// Leave out the token.
    Skip,
    /// Something was left out before the token, at this byte.
    Insert(SymbolId, usize),
    /// The token stands where this symbol belongs.
    Replace(SymbolId),
    /// Several symbols were left out before the token or the end of the input.
    Complete(Vec<SymbolId>),
    /// Continue from this lower stack vertex and from the byte `resume`. The
    /// forest nodes in between are given up, topmost first.
    Discard {
        keep: usize,
        lost: Vec<NodeId>,
        resume: usize,
    },
    /// Something was left out further back, at the byte `at`. Read the text
    /// from there again, on this lower stack vertex.
    Earlier {
        keep: usize,
        symbol: SymbolId,
        at: usize,
    },
    /// Nothing helps.
    Stop,
}

/// One stack entry with any skipped input that lies on it.
struct Entry {
    vertex: usize,
    /// Forest nodes that are lost by going down to this entry from the one
    /// above, topmost first.
    above: Vec<NodeId>,
}

/// The state to return to after a trial.
struct Undo {
    heads: Vec<Head>,
    mark: Mark,
    shared_links: usize,
    repeats: usize,
    roots: usize,
    rejected_accept: Option<String>,
    skipped: Skipped,
}

impl Undo {
    fn new(state: &GlrState) -> Self {
        Self {
            heads: state.heads.clone(),
            mark: state.graph.mark(&state.nodes),
            shared_links: state.shared_links,
            repeats: state.repeats,
            roots: state.roots.len(),
            rejected_accept: state.rejected_accept.clone(),
            skipped: state.skipped.clone(),
        }
    }

    fn restore(self, state: &mut GlrState) {
        state.graph.rewind(self.mark, &mut state.nodes);
        self.reset(state);
    }

    /// Return to the state, but keep what the trial built for later ones.
    fn reset(&self, state: &mut GlrState) {
        state.heads.clone_from(&self.heads);
        state.shared_links = self.shared_links;
        state.repeats = self.repeats;
        state.roots.truncate(self.roots);
        state.rejected_accept.clone_from(&self.rejected_accept);
        state.skipped.clone_from(&self.skipped);
    }
}

impl GlrState {
    /// What the scanner has read so far, for a stack that gives up entries.
    /// The text stays read, so the state does too.
    fn scanner_state(&self) -> Option<ExternalScannerSnapshot> {
        self.heads.first().and_then(|head| head.snapshot.clone())
    }
}

/// The input, its lexer and the search allowance.
struct Search<'i, 's, L> {
    input: &'i str,
    lexer: L,
    /// Every distinct way this grammar reads text, found at the first error.
    modes: Option<Vec<LexMode>>,
    quoting: FxHashMap<LexMode, Quoting>,
    spent: usize,
    /// Steps spent on runs of missing symbols that explained nothing.
    fruitless: usize,
    /// Steps spent on symbols missing further back that explained nothing.
    fruitless_earlier: usize,
    /// The first byte that can be read again. The text before it has another
    /// mistake, or a scanner has changed its state there.
    settled: usize,
    /// Names for the stacks that trials build, as long as nothing is read.
    shapes: Option<Shapes>,
    /// What trials showed about stacks of the parse itself. Those never
    /// change, so it holds until the end.
    lasting_facts: Facts,
    /// The same for stacks that trials built. It holds for equal stacks until
    /// something is read.
    trial_facts: Facts,
    /// The token that all stacks took in the last step.
    read_alike: Option<SymbolId>,
    /// Vertices before this one outlast every trial of the current error.
    lasting: usize,
    /// The last place where a whole token was named, and the answer.
    named: Option<(usize, Named)>,
    /// Bytes read while naming whole tokens.
    scanned: usize,
    /// Stack links followed when trials last paid for them.
    walked: usize,
    /// Extra steps for the bytes that the last read or token search covered.
    long_reads: usize,
    /// Where the last read met a broken lexer.
    broken: Option<usize>,
    scanner: Option<&'s mut (dyn BranchExternalScanner + 's)>,
    /// The scanner state after the last token read, for each head that
    /// scanned it.
    scanned_states: Vec<(usize, ExternalScannerSnapshot)>,
    /// The heads that read each token, if the last read found several.
    split: Vec<Group>,
    /// Where the last read found no token for some head.
    stopped: usize,
}

/// What a lexer mode says about quoted text.
#[derive(Clone)]
struct Quoting {
    /// The tokens for quotation marks.
    quotes: SmallVec<[u32; 3]>,
    /// It reads any text as one token.
    takes_anything: bool,
}

/// What some lexer mode reads at a place. `Err` means that the lexer is broken
/// there.
type Named = Result<Readable, ()>;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Readable {
    /// The longest token that starts here, and where it ends.
    token: Option<(SymbolId, usize)>,
    /// An extra starts here, such as a comment.
    extra: bool,
}

/// Tokens that a trial read, in order.
type Tokens = SmallVec<[SymbolId; 4]>;

/// What trials found out about stacks.
#[derive(Default)]
struct Facts {
    /// The states on top of stacks after some tokens, or `None` if they can't
    /// use the last one. A search reads the same tokens at many places.
    after: FxHashMap<(HeadShapes, Tokens), Option<Vec<StateId>>>,
    /// How far stacks read from a position, up to [`PROOF`]. After a token
    /// is left out, the next search tries most of the same places.
    tried: FxHashMap<(HeadShapes, usize), usize>,
}

/// Heads that read the same text. `None` means that they read nothing.
type Group = (Option<NextToken>, Vec<usize>);

impl<L> Search<'_, '_, L> {
    /// Take the stack links followed since the last call off `steps`.
    fn pay_for_links(&mut self, state: &GlrState, steps: &mut usize) {
        let walked = state.graph.walked() - self.walked;
        *steps = steps.saturating_sub(walked / LINKS_PER_STEP);
        self.walked += walked - walked % LINKS_PER_STEP;
    }

    /// Names of the live stacks, if all of them outlast this trial.
    fn lasting_stacks(&mut self, state: &GlrState) -> Option<HeadShapes> {
        let mut heads = state.heads.iter();
        if heads.any(|head| head.vertex() >= self.lasting) {
            return None;
        }
        self.name_stacks(state)
    }

    fn name_stacks(&mut self, state: &GlrState) -> Option<HeadShapes> {
        let shapes = self.shapes.as_mut()?;
        shapes.heads(&state.graph, &state.nodes, &state.heads)
    }

    /// Where facts about these stacks belong.
    fn facts(&mut self, stacks: &HeadShapes) -> &mut Facts {
        let first_new = self.shapes.as_ref().map_or(0, Shapes::first_new);
        if stacks.iter().all(|(name, ..)| *name < first_new) {
            &mut self.lasting_facts
        } else {
            &mut self.trial_facts
        }
    }

    /// Start a search. What trials showed still holds for equal stacks if
    /// nothing was read since the last one.
    fn begin_trials(&mut self, state: &GlrState) {
        self.walked = state.graph.walked();
        self.keep_stacks(state);
        let known = self.shapes.as_ref().map(Shapes::first_new);
        if known != Some(self.lasting) {
            self.shapes = Some(Shapes::new(&state.graph));
            self.trial_facts = Facts::default();
        }
    }

    /// End a search, after its trials were rewound.
    fn end_trials(&mut self) {
        self.lasting = 0;
        if let Some(shapes) = &mut self.shapes {
            shapes.forget_vertices();
        }
    }

    /// Let stacks built so far outlast the trials that follow.
    fn keep_stacks(&mut self, state: &GlrState) {
        self.lasting = state.graph.mark(&state.nodes).vertices();
    }

    /// Give each head the scanner state that the last token left behind.
    fn keep_scanned_states(&mut self, state: &mut GlrState) {
        for (index, after) in self.scanned_states.drain(..) {
            if let Some(head) = state.heads.get_mut(index) {
                head.snapshot = Some(after);
            }
        }
    }
}

/// Record where the last token of `next` ended, as the plain parse does. An
/// empty token leaves the white space before it in place.
fn mark_token_end(next: &mut [Head], before: Option<usize>, span: (usize, usize), separates: bool) {
    let ended = if span.0 == span.1 {
        before
    } else {
        (!separates).then_some(span.1)
    };
    for head in next {
        head.token_end = ended;
    }
}

fn pick(heads: &[Head], members: &[usize]) -> Vec<Head> {
    let member = |&at: &usize| heads.get(at).cloned();
    members.iter().filter_map(member).collect()
}

fn last_token_end(heads: &[Head]) -> Option<usize> {
    heads.iter().filter_map(|head| head.token_end).max()
}

impl<L> Search<'_, '_, L>
where
    L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
{
    fn exhausted(&self) -> bool {
        self.spent >= SEARCH_STEPS
    }

    fn may_scan(&self) -> bool {
        self.scanned < SCANNED_BYTES
    }

    /// Whether this token can take lines after a mistake with it: free text,
    /// which no delimiter ends, and text in delimiters that spans lines, since
    /// a quote left out or written twice pairs up with one on a later line.
    fn hides_lines(
        &mut self,
        driver: &Driver<'_>,
        symbol: SymbolId,
        text: &str,
        mode: LexMode,
    ) -> bool {
        if !driver.declared_extra(symbol) && text.trim_ascii().contains(['\n', '\r']) {
            return true;
        }
        // A token that also reads bare words takes what follows a stray `,`
        // or `;` up to the end of the line, such as the text of a macro.
        let samples = [free_text_sample(text.as_bytes()), FREE_WORDS.to_vec()];
        samples.into_iter().any(|sample| {
            String::from_utf8(sample).is_ok_and(|sample| self.reads_whole(symbol, &sample, mode))
        })
    }

    fn reads_whole(&mut self, symbol: SymbolId, sample: &str, mode: LexMode) -> bool {
        // A broken result here says nothing about the real input.
        (self.lexer)(sample, 0, mode, false).is_ok_and(|read| {
            read.kind == u32::from(symbol.0) && read.start == 0 && read.end as usize == sample.len()
        })
    }

    /// Whether these stacks take the rest of the line at `at` as free text, as
    /// after a guessed opening quote. Such a guess fits anything and swaps
    /// what is quoted and what is not up to the end of the input.
    fn opens_free_text(
        &mut self,
        driver: &Driver<'_>,
        state: &GlrState,
        at: usize,
        steps: &mut usize,
    ) -> bool {
        let Ok(tops) = state.head_states() else {
            return false;
        };
        tops.into_iter().any(|top| {
            let mode = driver.tables.lex_mode(top);
            let read = (self.lexer)(self.input, at, mode, false);
            let read_to = match &read {
                Ok(token) => token.end as usize,
                Err(LexRefusal::NoToken { read_to, .. }) => *read_to,
                Err(LexRefusal::Broken { .. }) => at,
            };
            *steps = steps.saturating_sub(read_to.saturating_sub(at) / BYTES_PER_STEP);
            let Ok(token) = read else {
                return false;
            };
            let (start, end) = (token.start as usize, token.end as usize);
            let text = self.input.get(start..end).unwrap_or_default();
            let rest = self.input.get(end..).unwrap_or_default();
            (text.contains('\n')
                || rest.trim_start_matches([' ', '\t']).is_empty()
                || rest
                    .trim_start_matches([' ', '\t'])
                    .starts_with(['\r', '\n']))
                && std::str::from_utf8(FREE_WORDS).is_ok_and(|words| {
                    u16::try_from(token.kind).is_ok_and(|kind| {
                        let symbol = SymbolId(kind);
                        !driver.declared_extra(symbol) && self.reads_whole(symbol, words, mode)
                    })
                })
        })
    }

    /// The tokens that start or end a quotation. One more of them swaps what is
    /// quoted and what is not.
    fn quotes(&mut self, driver: &Driver<'_>, tops: &[StateId]) -> Vec<u32> {
        let quoting = |&top: &StateId| self.quoting(driver, top).quotes;
        tops.iter().flat_map(quoting).collect()
    }

    /// Whether these stacks read anything at all, as the text of a quotation.
    fn takes_anything(&mut self, driver: &Driver<'_>, state: &GlrState) -> bool {
        let tops = state.head_states().unwrap_or_default();
        tops.into_iter()
            .any(|top| self.quoting(driver, top).takes_anything)
    }

    fn quoting(&mut self, driver: &Driver<'_>, top: StateId) -> Quoting {
        let mode = driver.tables.lex_mode(top);
        if let Some(known) = self.quoting.get(&mode) {
            return known.clone();
        }
        let mut whole = |sample: &str| {
            let read = (self.lexer)(sample, 0, mode, false).ok()?;
            (read.start == 0 && read.end as usize == sample.len()).then_some(read.kind)
        };
        let quotes = ["\"", "'", "`"].into_iter().filter_map(&mut whole);
        let quotes = quotes.collect();
        let takes_anything = ["\u{1}", "x x"].into_iter().any(|sample| {
            whole(sample)
                .and_then(|kind| u16::try_from(kind).ok())
                .is_some_and(|kind| !driver.declared_extra(SymbolId(kind)))
        });
        let found = Quoting {
            quotes,
            takes_anything,
        };
        self.quoting.insert(mode, found.clone());
        found
    }

    /// The longest token that starts exactly at `at` in any mode, apart from
    /// those that would hide what follows. `Err` means
    /// that the lexer is broken there. This runs even after the step
    /// allowance is spent, because an error must name whole tokens. Only
    /// [`SCANNED_BYTES`] stops it.
    fn longest_token(&mut self, driver: &Driver<'_>, at: usize) -> Named {
        // The end of one mistake is often the start of the next.
        if let Some((place, known)) = self.named
            && place == at
        {
            return known;
        }
        let modes = self.modes.take().unwrap_or_else(|| {
            let mut modes: Vec<LexMode> = Vec::new();
            for mode in &driver.tables.lex_modes {
                if !modes.contains(mode) {
                    modes.push(*mode);
                }
            }
            modes
        });
        let mut best = Readable::default();
        let mut broken = false;
        for &mode in &modes {
            if !self.may_scan() || driver.stopped() {
                break;
            }
            self.spent += 1;
            self.scanned += BYTES_PER_STEP;
            match (self.lexer)(self.input, at, mode, false) {
                Ok(token) => {
                    let (start, end) = (token.start as usize, token.end as usize);
                    let read = end.saturating_sub(at);
                    self.spent += read / BYTES_PER_STEP;
                    self.scanned += read;
                    best.extra |= start > at;
                    let longest = best.token.map_or(at, |(_, end)| end);
                    if start == at
                        && end > longest
                        && let Some(text) = self.input.get(start..end)
                        && let Ok(kind) = u16::try_from(token.kind)
                        && !self.hides_lines(driver, SymbolId(kind), text, mode)
                    {
                        best.token = Some((SymbolId(kind), end));
                    }
                }
                Err(LexRefusal::NoToken { at: start, read_to }) => {
                    best.extra |= start > at;
                    let read = read_to.saturating_sub(at);
                    self.spent += read / BYTES_PER_STEP;
                    self.scanned += read;
                }
                Err(LexRefusal::Broken { .. }) => {
                    broken = true;
                    break;
                }
            }
        }
        self.modes = Some(modes);
        let best = if broken { Err(()) } else { Ok(best) };
        self.named = Some((at, best));
        best
    }

    /// The token at `at` as the reader sees it. Text that no mode reads is
    /// taken as one run up to the next whitespace, token or extra.
    fn whole_token(&mut self, driver: &Driver<'_>, at: usize) -> (Option<SymbolId>, usize) {
        if let Ok(Readable {
            token: Some((symbol, end)),
            ..
        }) = self.longest_token(driver, at)
        {
            return (Some(symbol), end);
        }
        let mut end = at;
        let mut spaces = None;
        while let Some(next) = self.input.get(end..).and_then(|rest| rest.chars().next()) {
            let space = next.is_ascii_whitespace();
            if driver.stopped()
                || *spaces.get_or_insert(space) != space
                // Without any allowance left, the whole word is one mistake.
                || (end > at && !self.exhausted()
                    && self.may_scan()
                    && !matches!(
                        self.longest_token(driver, end),
                        // White space is taken as one run.
                        Ok(Readable { token: None, extra }) if space || !extra
                    ))
            {
                break;
            }
            end += next.len_utf8();
        }
        (None, end)
    }
}

impl Driver<'_> {
    /// Parse `input`, repairing each mistake on the way.
    ///
    /// The lexer reports where it stopped, so an error can name text that no
    /// live stack reads. Its last argument tells whether a token ends right
    /// at the position. With a scanner, it must return each extra as a token.
    ///
    /// # Errors
    ///
    /// Fails at a mistake that has no repair, where the lexer breaks its
    /// contract, and at the usual capacity limits.
    pub fn parse_with_recovery<L>(
        &mut self,
        input: &str,
        lexer: L,
        scanner: Option<&mut dyn BranchExternalScanner>,
    ) -> Result<RecoveredParse, RecoveryFailure>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let mut mistakes = Vec::new();
        match self.parse_repairing(input, lexer, scanner, &mut mistakes) {
            Ok(forest) => Ok(RecoveredParse {
                forest,
                errors: mistakes,
            }),
            Err(error) => Err(RecoveryFailure { error, mistakes }),
        }
    }

    fn parse_repairing<L>(
        &mut self,
        input: &str,
        lexer: L,
        scanner: Option<&mut dyn BranchExternalScanner>,
        errors: &mut Vec<GlrUnexpectedToken>,
    ) -> Result<Forest, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        self.stack_limit = None;
        self.last_token_end = 0;
        let start_state = scanner.as_ref().and_then(|scanner| scanner.snapshot());
        let mut search = Search {
            input,
            lexer,
            modes: None,
            quoting: FxHashMap::default(),
            spent: 0,
            fruitless: 0,
            fruitless_earlier: 0,
            settled: 0,
            read_alike: None,
            shapes: None,
            lasting_facts: Facts::default(),
            trial_facts: Facts::default(),
            lasting: 0,
            named: None,
            scanned: 0,
            walked: 0,
            long_reads: 0,
            broken: None,
            scanner,
            scanned_states: Vec::new(),
            split: Vec::new(),
            stopped: 0,
        };
        let nodes = (input.len() / 10).max(64);
        let mut state = GlrState::new(&self.tables, input.len(), nodes, start_state);
        state.graph.stop = self.stop;
        let mut pos = self.first_byte;
        let mut zero_width = 0;
        let mut frontier = Frontier::default();
        // The last repair left out a token, and nothing was read since.
        let mut in_skipped_run = false;
        // What fits the live stacks, until something changes them.
        let mut fitting = None;
        let mut scanned = state.scanner_state();
        loop {
            let step = self.step(&mut state, &mut search, &mut frontier, pos);
            self.last_token_end = search.broken.take().unwrap_or(frontier.checkpoint);
            let (found, start) = match step? {
                Step::Finished => break,
                Step::Moved { pos: next, read } => {
                    state.shifted_tokens += usize::from(read.is_some());
                    if read.is_some_and(|(_, shifted)| shifted != Shifted::Extra) {
                        in_skipped_run = false;
                    }
                    zero_width = if next > pos { 0 } else { zero_width + 1 };
                    if zero_width > Self::MAX_ZERO_WIDTH_SHIFTS_PER_POS {
                        return Err(GlrError::Lex(format!(
                            "too many zero-width tokens at byte {pos}"
                        )));
                    }
                    pos = next;
                    fitting = None;
                    if let Some(head) = state.heads.first()
                        && head.snapshot != scanned
                    {
                        scanned.clone_from(&head.snapshot);
                        search.settled = search.settled.max(pos);
                    }
                    continue;
                }
                Step::Refused { found, start } => (found, start),
            };
            // Describe the mistake before any repair changes the stacks.
            let eof = self.tables.eof_symbol;
            // A scanner token without length covers no text of its own. The
            // mistake is what follows it.
            let empty = found.is_some_and(|(symbol, end)| symbol != eof && end <= start);
            let (found, end) = match found {
                Some((symbol, end)) if !empty => (Some(symbol), end),
                Some(_) if start >= input.len() => (Some(eof), start),
                Some(_) | None => search.whole_token(self, start),
            };
            let expected = if search.exhausted() {
                self.expected_terminals_for_tops(&state.head_states()?)
            } else {
                match fitting.take() {
                    Some(expected) => expected,
                    None => self.expected_terminals(&mut state, start)?,
                }
            };
            let mut error = GlrUnexpectedToken {
                byte_start: start,
                byte_end: end,
                found,
                found_is_eof: found == Some(eof),
                expected,
            };
            // This then belongs to the same mistake. Input without any usable
            // text still reports its end.
            let repeated = in_skipped_run && (end > start || self.descent(&state, 2)?.len() > 1);
            let found_is_eof = error.found_is_eof;
            state.nodes.trial = true;
            let repair = if found_is_eof {
                self.repair_end(&mut state, &mut search, &mut error)
            } else if end > start {
                self.repair_token(&mut state, &mut search, &error, pos)
            } else {
                Ok(Repair::Stop)
            };
            state.nodes.trial = false;
            let repair = repair?;
            self.check_stop()?;
            if matches!(repair, Repair::Stop) {
                return Err(GlrError::UnexpectedToken(Box::new(error)));
            }
            if matches!(repair, Repair::Skip) && !search.exhausted() {
                fitting = Some(error.expected.clone());
            }
            if !repeated {
                errors.push(error);
            }
            in_skipped_run = matches!(repair, Repair::Skip);
            state.tried_insertions = true;
            let before = pos;
            pos = match repair {
                Repair::Skip | Repair::Stop => {
                    let chunk = state.nodes.push_skipped((start, end));
                    state.skipped.push(chunk);
                    end
                }
                Repair::Insert(symbol, at) => {
                    self.insert(&mut state, symbol, at)?;
                    at
                }
                Repair::Replace(symbol) => {
                    let chunk = state.nodes.push_skipped((start, end));
                    state.skipped.push(chunk);
                    self.insert(&mut state, symbol, end)?;
                    end
                }
                Repair::Complete(symbols) => {
                    for symbol in symbols {
                        self.insert(&mut state, symbol, start)?;
                    }
                    if found_is_eof {
                        // The search showed that the input can end here. A
                        // scanner asked once more could give the finished stack
                        // an empty token, and the search would begin again.
                        break;
                    }
                    start
                }
                Repair::Earlier { keep, symbol, at } => {
                    state.heads = vec![Head::new(keep, state.scanner_state())];
                    self.insert(&mut state, symbol, at)?;
                    at
                }
                Repair::Discard { keep, lost, resume } => {
                    let skipped = (resume > start).then_some((start, resume));
                    self.discard(&mut state, keep, &lost, skipped)?;
                    resume
                }
            };
            search.settled = pos.max(start) + 1;
            // A scanner can put back an empty token that a repair took away.
            if pos > before {
                zero_width = 0;
            }
        }
        self.complete_eof_phase(state)
    }

    /// Read one token with the live stacks at `pos`, which are the ones
    /// furthest behind.
    fn step<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        frontier: &mut Frontier,
        pos: usize,
    ) -> Result<Step, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        self.check_stop()?;
        frontier.checkpoint = pos;
        search.read_alike = None;
        let mut read = None;
        match self.read(state, search, pos)? {
            Read::Refused(start) => frontier.reject(Rejected {
                found: None,
                start,
                heads: std::mem::take(&mut state.heads),
                skipped: state.skipped.clone(),
            }),
            Read::Token(symbol, span) => {
                let eof = self.tables.eof_symbol;
                if symbol == eof {
                    // Trailing extras are read even if this fails.
                    frontier.checkpoint = span.0;
                }
                let split = std::mem::take(&mut search.split);
                let at_end = symbol == eof && pos >= search.input.len();
                if split.is_empty() && (frontier.ahead.is_empty() || at_end) {
                    search.read_alike = Some(symbol);
                    let undo = Undo::new(state);
                    let before = last_token_end(&state.heads);
                    search.keep_scanned_states(state);
                    let (mut next, used) = self.process_token(state, symbol, span)?;
                    mark_token_end(&mut next, before, span, self.separates(symbol));
                    state.check_accepts()?;
                    if used {
                        state.heads = next;
                        return Ok(if symbol == eof {
                            Step::Finished
                        } else {
                            Step::Moved {
                                pos: span.1,
                                read: Some((span.1, self.shifted(symbol, span))),
                            }
                        });
                    }
                    undo.restore(state);
                    frontier.reject(Rejected {
                        found: Some((symbol, span.1)),
                        start: span.0,
                        heads: std::mem::take(&mut state.heads),
                        skipped: state.skipped.clone(),
                    });
                } else {
                    read = self.step_apart(state, search, frontier, split, (symbol, span))?;
                }
            }
        }
        if let Some((pos, parked)) = frontier.ahead.pop_first() {
            state.heads = parked.heads;
            state.skipped = Skipped::default();
            return Ok(Step::Moved { pos, read });
        }
        let stopped = frontier
            .rejected
            .take()
            .ok_or_else(|| GlrError::Parse("no stack is left to repair".into()))?;
        state.heads = stopped.heads;
        state.skipped = stopped.skipped;
        Ok(Step::Refused {
            found: stopped.found,
            start: stopped.start,
        })
    }

    fn shifted(&self, symbol: SymbolId, span: (usize, usize)) -> Shifted {
        if self.declared_extra(symbol) {
            Shifted::Extra
        } else if span.0 == span.1 {
            Shifted::Empty
        } else {
            Shifted::Text
        }
    }

    /// Let every group of stacks read its own token and wait at its end.
    fn step_apart<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        frontier: &mut Frontier,
        split: Vec<Group>,
        (symbol, span): (SymbolId, (usize, usize)),
    ) -> Result<Option<(usize, Shifted)>, GlrError> {
        let unscanned = state.heads.clone();
        let heads = std::mem::take(&mut state.heads);
        let skipped = std::mem::take(&mut state.skipped);
        let mut groups = Vec::new();
        if split.is_empty() {
            groups.push((symbol, span, (0..heads.len()).collect()));
        }
        for (token, members) in split {
            let Some(token) = token else {
                frontier.reject(Rejected {
                    found: None,
                    start: search.stopped,
                    heads: pick(&heads, &members),
                    skipped: skipped.clone(),
                });
                continue;
            };
            let symbol = u16::try_from(token.kind).map(SymbolId).map_err(|_| {
                GlrError::Lex(format!("terminal ID {} is out of range", token.kind))
            })?;
            groups.push((symbol, (token.start as usize, token.end as usize), members));
        }
        state.heads = heads;
        search.keep_scanned_states(state);
        let heads = std::mem::take(&mut state.heads);
        let mut read = None;
        for (symbol, span, members) in groups {
            state.skipped.clone_from(&skipped);
            if symbol == self.tables.eof_symbol {
                // The others are still before the end of the input.
                let mut heads = pick(&heads, &members);
                state.lay_skipped(&mut heads)?;
                self.park(state, &mut frontier.ahead, span.0, &heads)?;
                continue;
            }
            state.heads = pick(&unscanned, &members);
            let undo = Undo::new(state);
            state.heads = pick(&heads, &members);
            let before = last_token_end(&state.heads);
            let separates = self.separates(symbol);
            let (mut next, used) = self.process_token(state, symbol, span)?;
            if used {
                mark_token_end(&mut next, before, span, separates);
                // Waiting stacks keep the input skipped so far. An extra
                // leaves it pending.
                state.lay_skipped(&mut next)?;
                self.park(state, &mut frontier.ahead, span.1, &next)?;
                let shifted = self.shifted(symbol, span);
                read = Some(
                    read.map_or((span.1, shifted), |(end, known): (usize, Shifted)| {
                        (span.1.max(end), shifted.max(known))
                    }),
                );
            } else {
                undo.restore(state);
                frontier.reject(Rejected {
                    found: Some((symbol, span.1)),
                    start: span.0,
                    heads: std::mem::take(&mut state.heads),
                    skipped: skipped.clone(),
                });
            }
        }
        state.heads.clear();
        Ok(read)
    }

    /// Whether `top` stays as it is when it meets this extra.
    fn steps_over(&self, top: crate::StateId, extra: SymbolId) -> bool {
        leaf_actions(self.tables.actions(top, extra)).any(|action| {
            matches!(*action, Action::Shift(to) if self.automatic_extra_shift(top, extra, to))
        })
    }

    /// As [`Self::read`], but leave the stacks before any extras.
    fn peek<L>(
        &self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        pos: usize,
    ) -> Result<Read, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let heads = state.heads.clone();
        let read = self.read(state, search, pos);
        state.heads = heads;
        read
    }

    /// Read the next token in the modes of the live stacks. Their scanner
    /// states then follow the extras before it.
    fn read<L>(
        &self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        pos: usize,
    ) -> Result<Read, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let size = search.input.len();
        let end_of_input = NextToken {
            kind: u32::from(self.tables.eof_symbol.0),
            start: size as u32,
            end: size as u32,
        };
        search.broken = None;
        search.long_reads = 0;
        search.scanned_states.clear();
        search.split.clear();
        if pos >= size && search.scanner.is_none() {
            return Ok(Read::Token(self.tables.eof_symbol, (size, size)));
        }
        let tops = state.head_states()?;
        let mut pos = pos;
        let (token, groups, scans) = loop {
            // Stacks read alike if they have one lex mode and either all or
            // none of them follow a token directly.
            let mut known: Vec<((LexMode, bool), Option<NextToken>)> = Vec::new();
            let mut scans: Vec<(NextToken, usize, ExternalScannerSnapshot)> = Vec::new();
            let mut unscanned: Vec<(usize, Option<NextToken>)> = Vec::new();
            let mut stopped = pos;
            for (index, (head, &top)) in state.heads.iter().zip(&tops).enumerate() {
                let mode = self.tables.lex_mode(top);
                if let Some(scanner) = search.scanner.as_deref_mut()
                    && let Some((token, after)) =
                        self.scan_branch(scanner, head, top, search.input, pos, Scan::Valid)
                {
                    scans.push((token, index, after));
                    continue;
                }
                let reader = (mode, head.token_end == Some(pos));
                if let Some((_, own)) = known.iter().find(|(known, _)| *known == reader) {
                    unscanned.push((index, *own));
                    continue;
                }
                let read = if pos >= size {
                    Ok(end_of_input)
                } else {
                    (search.lexer)(search.input, pos, mode, reader.1)
                };
                let own = match read {
                    Ok(token) => Some(token),
                    Err(LexRefusal::NoToken { at, read_to }) => {
                        stopped = stopped.max(at);
                        search.long_reads += read_to.saturating_sub(pos) / BYTES_PER_STEP;
                        None
                    }
                    Err(LexRefusal::Broken { at, message }) => {
                        search.broken = Some(at);
                        return Err(GlrError::Lex(message));
                    }
                };
                known.push((reader, own));
                unscanned.push((index, own));
            }
            search.stopped = stopped;
            // As in a plain parse, ask the scanner for any token if nothing
            // else fits.
            if self.tokens_per_stack
                && scans.is_empty()
                && !unscanned.is_empty()
                && unscanned.iter().all(|(_, own)| own.is_none())
                && let Some(scanner) = search.scanner.as_deref_mut()
            {
                let mut elsewhere = None;
                unscanned.retain(|(index, _)| {
                    let (Some(head), Some(&top)) = (state.heads.get(*index), tops.get(*index))
                    else {
                        return true;
                    };
                    let any = self.scan_branch(scanner, head, top, search.input, pos, Scan::Any);
                    let Some((token, after)) = any else {
                        return true;
                    };
                    let read = |mode| (search.lexer)(search.input, pos, mode, false).ok();
                    if *elsewhere.get_or_insert_with(|| some_mode_reads_text(&self.tables, read)) {
                        return true;
                    }
                    scans.push((token, *index, after));
                    false
                });
            }
            // A scanner token is only for the stacks whose scan gave it.
            let mut groups: Vec<Group> = Vec::new();
            for (token, index, _) in &scans {
                match groups.iter_mut().find(|(own, _)| *own == Some(*token)) {
                    Some((_, members)) => members.push(*index),
                    None => groups.push((Some(*token), vec![*index])),
                }
            }
            self.share_tokens(search.input, &tops, unscanned, &mut groups)?;
            for (own, _) in &mut groups {
                if own.is_none() && stopped >= size {
                    *own = Some(end_of_input);
                }
            }
            let Some(token) = groups.iter().find_map(|(own, _)| *own) else {
                return Ok(Read::Refused(stopped));
            };
            // The scanner has to look again after each extra.
            if search.scanner.is_some()
                && scans.is_empty()
                && groups.len() == 1
                && token.end as usize > pos
                && u16::try_from(token.kind).is_ok_and(|kind| {
                    let extra = SymbolId(kind);
                    self.declared_extra(extra)
                        && tops.iter().all(|&top| self.steps_over(top, extra))
                })
            {
                if let Some(scanner) = search.scanner.as_deref_mut() {
                    for head in &mut state.heads {
                        if let Some(before) = &head.snapshot
                            && let Some(after) = scanner.after_extra(search.input, token, before)
                        {
                            head.snapshot = Some(after);
                        }
                    }
                }
                pos = token.end as usize;
                continue;
            }
            break (token, groups, scans);
        };
        search.scanned_states = scans
            .into_iter()
            .map(|(_, index, after)| (index, after))
            .collect();
        for token in groups.iter().filter_map(|(own, _)| own.as_ref()) {
            self.check_range(token, pos, search.input)?;
        }
        if groups.len() > 1 {
            search.split = groups;
        }
        let (symbol, span) = self.check_range(&token, pos, search.input)?;
        Ok(Read::Token(symbol, span))
    }

    /// Group stacks by the token they take: all share the best one, except
    /// those that wait for their own.
    fn share_tokens(
        &self,
        input: &str,
        tops: &[crate::StateId],
        mut unread: Vec<(usize, Option<NextToken>)>,
        groups: &mut Vec<Group>,
    ) -> Result<(), GlrError> {
        while !unread.is_empty() {
            let mut candidates: Vec<TokenCandidate> = Vec::new();
            for token in unread.iter().filter_map(|(_, own)| *own) {
                if candidates.iter().all(|known| known.token != token) {
                    candidates.push(TokenCandidate {
                        token,
                        origin: CandidateOrigin::Internal,
                    });
                }
            }
            let index = |(index, _): &(usize, Option<NextToken>)| *index;
            if candidates.is_empty() {
                groups.push((None, unread.iter().map(index).collect()));
                break;
            }
            let users: Vec<_> = unread
                .iter()
                .filter_map(|(index, _)| tops.get(*index).copied())
                .collect();
            let first = select_candidate(self.tables, &candidates, &users)?.token;
            let (shorter, sharing): (Vec<_>, Vec<_>) = unread
                .into_iter()
                .partition(|(_, own)| own.is_some_and(|own| self.waits(input, first, own)));
            groups.push((Some(first), sharing.iter().map(index).collect()));
            unread = shorter;
        }
        Ok(())
    }

    /// The symbol and range of a token that the lexer returned at `pos`.
    fn check_range(
        &self,
        token: &NextToken,
        pos: usize,
        input: &str,
    ) -> Result<(SymbolId, (usize, usize)), GlrError> {
        let size = input.len();
        let symbol = u16::try_from(token.kind)
            .map(SymbolId)
            .map_err(|_| GlrError::Lex(format!("terminal ID {} is out of range", token.kind)))?;
        let span = (token.start as usize, token.end as usize);
        if span.0 < pos || input.get(span.0..span.1).is_none() {
            return Err(GlrError::Lex(format!(
                "invalid token range {}..{} at byte {pos}",
                span.0, span.1
            )));
        }
        if symbol == self.tables.eof_symbol && span != (size, size) {
            return Err(GlrError::Lex(format!(
                "premature EOF at {}..{} for {size} bytes",
                span.0, span.1
            )));
        }
        Ok((symbol, span))
    }

    fn repair_token<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        error: &GlrUnexpectedToken,
        read_to: usize,
    ) -> Result<Repair, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let (start, end) = (error.byte_start, error.byte_end);
        // A line break can be a token once a missing bracket is there. So a
        // symbol may also belong before the white space.
        let gap = search.input.get(read_to..start).unwrap_or_default();
        let line_end = (gap.contains('\n') && gap.trim_ascii().is_empty()).then_some(read_to);
        let allowance = STEPS_PER_ERROR.min(SEARCH_STEPS.saturating_sub(search.spent));
        search.begin_trials(state);
        let mut steps = allowance;
        let undo = Undo::new(state);
        let span = (start, end);
        let repair = self.search_token(state, search, &error.expected, span, line_end, &mut steps);
        undo.restore(state);
        search.spent += allowance - steps;
        search.end_trials();
        repair
    }

    fn search_token<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        expected: &[SymbolId],
        (start, end): (usize, usize),
        line_end: Option<usize>,
        steps: &mut usize,
    ) -> Result<Repair, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let far = self.far_repair(state, search, expected, (start, end), line_end, steps);
        if let Some(repair) = far {
            return Ok(repair);
        }
        if let Some(repair) = self.earlier_repair(state, search, start) {
            return Ok(repair);
        }
        let skipped = self.progress(state, search, end, steps);
        if skipped == PROOF {
            return Ok(Repair::Skip);
        }

        let mut insert = (0, None);
        let mut replace = None;
        // The stacks after each symbol that fits here, for later trials.
        let mut guesses = Vec::new();
        let before = Undo::new(state);
        for &symbol in expected {
            if symbol == self.tables.eof_symbol || *steps == 0 {
                continue;
            }
            *steps -= 1;
            if self.insert(state, symbol, start).unwrap_or(false)
                && !search.opens_free_text(self, state, start, steps)
            {
                search.keep_stacks(state);
                guesses.push((state.heads.clone(), state.skipped.clone()));
                let read = self.progress(state, search, start, steps);
                if read > insert.0 {
                    insert = (read, Some(symbol));
                }
                if read < PROOF
                    && replace.is_none()
                    && self.progress(state, search, end, steps) == PROOF
                {
                    replace = Some(symbol);
                }
            }
            before.reset(state);
            if insert.0 == PROOF {
                break;
            }
            if let Some(at) = line_end
                && self.insert(state, symbol, at).unwrap_or(false)
            {
                let fits = self.reads_gap(state, search, at, start)
                    && self.progress(state, search, at, steps) == PROOF;
                before.reset(state);
                if fits {
                    self.stack_limit = None;
                    return Ok(Repair::Insert(symbol, at));
                }
            }
        }
        self.stack_limit = None;
        let below = self.descent(state, MAX_DISCARDED_ENTRIES + 2)?;
        let started = below.len() > 1;
        if let (PROOF, Some(symbol)) = insert {
            let resume = self.without_guess(state, search, (symbol, start), (start, end), steps);
            return Ok(resume.map_or(Repair::Insert(symbol, start), |at| {
                discard_at(&below, 0, at)
            }));
        }
        // A tree of guesses about one unusable token would say nothing about
        // the source.
        if let Some(symbol) = replace
            && (started
                || !matches!(self.peek(state, search, end), Ok(Read::Token(symbol, _)) if symbol == self.tables.eof_symbol))
        {
            let resume = self.without_guess(state, search, (symbol, end), (start, end), steps);
            return Ok(resume.map_or(Repair::Replace(symbol), |at| discard_at(&below, 0, at)));
        }
        // An exhausted search has compared nothing fairly.
        if *steps == 0 {
            return Ok(Repair::Skip);
        }

        // Give up the least: input tokens skipped plus stack entries lost.
        // An unfinished part may have to go, such as the comma in `{a: 1,}`.
        let mut least: Option<(usize, usize, usize)> = None;
        let mut later_insert = None;
        // The unusable token costs one. So does each token or gap after it,
        // and each character that no live stack reads, as in the
        // deterministic parser.
        let mut price = 0;
        let mut resume = start;
        for skipped in 0..=MAX_SKIPPED_TOKENS {
            if price > MAX_SKIPPED_TOKENS
                || *steps == 0
                || least.is_some_and(|(cost, ..)| price >= cost)
            {
                break;
            }
            let limit = least.map_or(usize::MAX, |(cost, ..)| cost - price);
            // The whole stack was already tried on the text up to `end`.
            let from = usize::from(skipped < 2);
            if let Some((cost, lost)) =
                self.cheapest_discard(state, search, &below, from, resume, limit, steps)
            {
                least = Some((price + cost, lost, resume));
            }
            // Leaving out several tokens and then adding one is done in steps,
            // the first of which leaves out this token. An added symbol that
            // lets the parser read beyond this token keeps more, as when two
            // statements in a row lack their `;`.
            let filled = price + INSERTION_COST;
            if skipped > 0
                && insert.0 < 2
                && resume < search.input.len()
                && least.is_none_or(|(cost, ..)| filled < cost)
                && guesses.iter().any(|(heads, skipped)| {
                    state.heads.clone_from(heads);
                    state.skipped.clone_from(skipped);
                    let fits = self.progress(state, search, resume, steps) == PROOF;
                    before.reset(state);
                    fits
                })
            {
                later_insert = Some(filled);
                break;
            }
            if resume >= search.input.len() {
                break;
            }
            resume = if skipped == 0 {
                price = 1;
                end
            } else {
                *steps = steps.saturating_sub(1);
                let found = self.peek(state, search, resume);
                *steps = steps.saturating_sub(search.long_reads);
                match found {
                    Ok(Read::Token(_, (start, end))) if end > resume => {
                        price += usize::from(start > resume) + usize::from(end > start);
                        end
                    }
                    Ok(Read::Refused(at)) => {
                        let end = search.whole_token(self, at).1.max(resume + 1);
                        let text = search.input.get(at..end).unwrap_or_default();
                        price += usize::from(at > resume) + text.chars().count();
                        end
                    }
                    _ => break,
                }
            };
        }
        self.stack_limit = None;
        // A longer part may be missing, if that loses less than giving up text.
        let cheapest = later_insert.or(least.map(|(cost, ..)| cost));
        let affordable = cheapest.map_or(MAX_INSERTED, |cost| {
            (cost.saturating_sub(1) / INSERTION_COST).min(MAX_INSERTED)
        });
        let mut run = None;
        if affordable > 1 {
            let allowance = FRUITLESS_RUN_STEPS
                .saturating_sub(search.fruitless)
                .min(*steps);
            let mut left = allowance;
            run = self.missing_run(state, search, start, affordable, &mut left);
            *steps -= allowance - left;
            if run.is_none() {
                search.fruitless += allowance - left;
            }
        }
        if let Some(symbols) = run {
            return Ok(Repair::Complete(symbols));
        }
        if later_insert.is_some() {
            return Ok(Repair::Skip);
        }
        // Leaving out the token let the parser read on until the next mistake.
        if skipped > 0
            && skipped >= insert.0
            && least.is_none_or(|(cost, ..)| cost > PARTIAL_SKIP_COST)
        {
            return Ok(Repair::Skip);
        }
        // Reading at least the unusable token itself moves forward.
        if let Some(symbol) = insert.1
            && least.is_none_or(|(cost, ..)| cost >= INSERTION_COST)
        {
            return Ok(Repair::Insert(symbol, start));
        }
        Ok(least.map_or(Repair::Skip, |(_, lost, resume)| {
            discard_at(&below, lost, resume)
        }))
    }

    /// The repair after which the parser reads [`FAR_TOKENS`] or finishes. It
    /// leaves out the token, adds one symbol or leaves out the end of a
    /// quotation without a start.
    fn far_repair<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        expected: &[SymbolId],
        (start, end): (usize, usize),
        line_end: Option<usize>,
        steps: &mut usize,
    ) -> Option<Repair>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let far = |read: Advance| read.finished || read.tokens == FAR_TOKENS;
        if far(self.read_ahead(state, search, end, FAR_TOKENS, steps)) {
            return Some(Repair::Skip);
        }
        let before = Undo::new(state);
        for at in line_end.into_iter().chain([start]) {
            for &symbol in expected {
                if *steps == 0 {
                    return None;
                }
                *steps -= 1;
                let explains = symbol != self.tables.eof_symbol
                    && self.insert(state, symbol, at).unwrap_or(false)
                    && (at == start || self.reads_gap(state, search, at, start))
                    && !search.opens_free_text(self, state, at, steps)
                    // Between the quotes, white space can still be skipped.
                    && !(at < start && search.opens_free_text(self, state, start, steps))
                    && {
                        search.keep_stacks(state);
                        far(self.read_ahead(state, search, at, FAR_TOKENS, steps))
                    };
                before.reset(state);
                self.stack_limit = None;
                if explains {
                    return Some(Repair::Insert(symbol, at));
                }
            }
        }
        if *steps == 0 {
            return None;
        }
        let resume = after_lone_quote(search.input.as_bytes(), start)?;
        let explains = resume > end
            && resume < search.input.len()
            && far(self.read_ahead(state, search, resume, FAR_TOKENS, steps));
        self.stack_limit = None;
        let below = self.descent(state, 1).ok()?;
        explains.then(|| discard_at(&below, 0, resume))
    }

    /// Whether the white space from `at` to `start` can be a token here. Only
    /// then does it matter on which side of it a symbol is missing.
    fn reads_gap<L>(
        &self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        at: usize,
        start: usize,
    ) -> bool
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        search.scanner.is_some()
            || matches!(self.peek(state, search, at), Ok(Read::Token(_, span)) if span.0 < start)
    }

    /// One symbol left out further back, after which the parser reads the text
    /// up to `start` in another way and then [`FAR_TOKENS`] or the rest.
    fn earlier_repair<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        start: usize,
    ) -> Option<Repair>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        if !state.skipped.is_empty() {
            return None;
        }
        let allowance =
            EARLIER_STEPS.min(FRUITLESS_EARLIER_STEPS.saturating_sub(search.fruitless_earlier));
        let mut steps = allowance;
        let below = self.descent(state, MAX_EARLIER_ENTRIES + 1).ok()?;
        let before = Undo::new(state);
        let mut found = None;
        'search: for entry in below.iter().skip(1) {
            let Some(&node) = entry.above.last() else {
                break;
            };
            let Some(first) = state.nodes.span(node) else {
                break;
            };
            // An empty token can change the scanner's state at this very place.
            if first.0 < search.settled
                || first.0 == search.settled && state.nodes.starts_empty(node)
            {
                break;
            }
            if first.0 >= start {
                continue;
            }
            let text = search.input.get(..first.0).unwrap_or_default();
            let gap = text.get(text.trim_end().len()..).unwrap_or_default();
            let line_end = gap.contains('\n').then_some(first.0 - gap.len());
            state.heads = vec![Head::new(entry.vertex, state.scanner_state())];
            let heads = state.heads.clone();
            let Ok(tops) = state.head_states() else { break };
            let mut expected = self.expected_terminals_for_tops(&tops);
            let quotes = search.quotes(self, &tops);
            expected.retain(|symbol| !quotes.contains(&u32::from(symbol.0)));
            for at in line_end.into_iter().chain([first.0]) {
                for &symbol in &expected {
                    if steps == 0 {
                        break 'search;
                    }
                    steps -= 1;
                    state.heads.clone_from(&heads);
                    if symbol != self.tables.eof_symbol
                        && self.insert(state, symbol, at).unwrap_or(false)
                        && !search.takes_anything(self, state)
                    {
                        search.keep_stacks(state);
                        let read =
                            self.read_from(state, search, at, (start, FAR_TOKENS), &mut steps);
                        if read.finished || read.tokens == FAR_TOKENS {
                            found = Some(Repair::Earlier {
                                keep: entry.vertex,
                                symbol,
                                at,
                            });
                            break 'search;
                        }
                    }
                    before.reset(state);
                }
            }
        }
        before.reset(state);
        self.stack_limit = None;
        if found.is_none() {
            search.fruitless_earlier += allowance - steps;
        }
        found
    }

    /// The shortest run of two to `longest` symbols after which the parser reads
    /// on from the unusable token. A longer guess fits more text by chance, so
    /// it must explain more of what follows than one symbol does.
    fn missing_run<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        position: usize,
        longest: usize,
        steps: &mut usize,
    ) -> Option<Vec<SymbolId>>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        // Trials share the graph, so all of them are rewound together.
        let undo = Undo::new(state);
        // Stacks that were tried or are about to be. A run that leads to the
        // same ones reads the same text. The first length is not tried here.
        let mut seen = FxHashSet::default();
        let mut runs = vec![(state.heads.clone(), state.skipped.clone(), Vec::new())];
        let mut found = None;
        'search: for length in 1..=longest {
            let mut longer = Vec::new();
            for (heads, skipped, symbols) in runs {
                state.heads.clone_from(&heads);
                let Ok(tops) = state.head_states() else {
                    break 'search;
                };
                for symbol in self.expected_terminals_for_tops(&tops) {
                    if *steps == 0 || self.stopped() {
                        break 'search;
                    }
                    *steps -= 1;
                    search.pay_for_links(state, steps);
                    state.heads.clone_from(&heads);
                    state.skipped.clone_from(&skipped);
                    if symbol == self.tables.eof_symbol
                        || !self.insert(state, symbol, position).unwrap_or(false)
                    {
                        continue;
                    }
                    if let Some(stacks) = search.name_stacks(state)
                        && !seen.insert((length > 1, stacks))
                    {
                        continue;
                    }
                    let mut symbols: Vec<SymbolId> = symbols.clone();
                    symbols.push(symbol);
                    search.keep_stacks(state);
                    // One missing symbol was already tried.
                    if length > 1 && !search.opens_free_text(self, state, position, steps) {
                        let read = self.read_ahead(state, search, position, GUESS_TOKENS, steps);
                        if read.finished || read.tokens == GUESS_TOKENS {
                            found = Some(symbols);
                            break 'search;
                        }
                    }
                    longer.push((
                        std::mem::take(&mut state.heads),
                        std::mem::take(&mut state.skipped),
                        symbols,
                    ));
                }
            }
            runs = longer;
        }
        undo.restore(state);
        self.stack_limit = None;
        found
    }

    fn repair_end<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        error: &mut GlrUnexpectedToken,
    ) -> Result<Repair, GlrError>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let end = error.byte_start;
        let below = self.descent(state, usize::MAX)?;
        // Without any accepted token there is nothing to finish.
        let Some(under) = below.get(1) else {
            return Ok(Repair::Stop);
        };
        // A separator with nothing after it is one item too many, provided
        // that the input was finished before it.
        let mut steps = STEPS_PER_ERROR;
        search.walked = state.graph.walked();
        let separator = under
            .above
            .first()
            .filter(|&&id| {
                state.skipped.is_empty() && !state.nodes.is_skipped(id) && state.nodes.is_leaf(id)
            })
            .and_then(|&id| state.nodes.symbol(id).zip(state.nodes.span(id)))
            .filter(|(_, span)| matches!(search.input.get(span.0..span.1), Some("," | ";")));
        if let Some((symbol, span)) = separator {
            let undo = Undo::new(state);
            state.heads = vec![Head::new(under.vertex, state.scanner_state())];
            let finished = self.progress(state, search, end, &mut steps) == PROOF;
            undo.restore(state);
            if finished {
                (error.byte_start, error.byte_end) = span;
                error.found = Some(symbol);
                error.found_is_eof = false;
                error.expected = vec![self.tables.eof_symbol];
                return Ok(discard_at(&below, 1, end));
            }
        }
        // Deep nesting needs one symbol for every open part, which is too far
        // for an exhaustive search. Try the shortest completions first.
        let mut closing = CLOSING_STEPS;
        let completion = match self.completion(state, search, &below, end, 0, &mut steps) {
            None => self.completion(state, search, &below, end, 1, &mut closing),
            some => some,
        };
        self.stack_limit = None;
        if let Some(symbols) = completion {
            return Ok(Repair::Complete(symbols));
        }
        // Keep the finished part of the input rather than nothing.
        steps = steps.max(MAX_DISCARDED_ENTRIES);
        let least = self.cheapest_discard(state, search, &below, 1, end, usize::MAX, &mut steps);
        self.stack_limit = None;
        Ok(match least {
            Some((_, lost)) if lost + 1 < below.len() => discard_at(&below, lost, end),
            _ => Repair::Stop,
        })
    }

    /// Symbols that finish the input when added at its end. Each candidate
    /// costs its length plus `per_open_entry` for each entry that no added
    /// symbol has closed, and the cheapest is extended first.
    fn completion<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        below: &[Entry],
        end: usize,
        per_open_entry: usize,
        steps: &mut usize,
    ) -> Option<Vec<SymbolId>> {
        let undo = Undo::new(state);
        let mut depths: FxHashMap<usize, Option<usize>> = below
            .iter()
            .rev()
            .enumerate()
            .map(|(depth, entry)| (entry.vertex, Some(depth)))
            .collect();
        let mut shapes = Shapes::new(&state.graph);
        // The fewest symbols that led to each stack. More of them for the same
        // stack can only give a longer completion.
        let mut shortest = FxHashMap::default();
        // Trials share the graph, so all of them are rewound together.
        let mut trials = vec![(state.heads.clone(), Vec::<SymbolId>::new())];
        let mut pending = BinaryHeap::from([Reverse((0, 0, 0))]);
        let mut found = None;
        'search: while let Some(Reverse((_, _, index))) = pending.pop() {
            let Some((heads, symbols)) = trials.get_mut(index).map(std::mem::take) else {
                continue;
            };
            let Ok(tops) = heads
                .iter()
                .map(|head| state.graph.head_state(head))
                .collect::<Result<Vec<_>, _>>()
            else {
                break;
            };
            for symbol in self.expected_terminals_for_tops(&tops) {
                if *steps == 0 || self.stopped() {
                    break 'search;
                }
                *steps -= 1;
                search.pay_for_links(state, steps);
                state.heads.clone_from(&heads);
                if symbol == self.tables.eof_symbol {
                    let roots = state.roots.len();
                    let accepted = self.process_token(state, symbol, (end, end)).is_ok()
                        && state.roots.len() > roots;
                    if accepted {
                        found = Some(symbols);
                        break 'search;
                    }
                    continue;
                }
                if !self.insert(state, symbol, end).unwrap_or(false) {
                    continue;
                }
                let length = symbols.len() + 1;
                if let Some(stacks) = shapes.heads(&state.graph, &state.nodes, &state.heads) {
                    let known = shortest.entry(stacks).or_insert(usize::MAX);
                    if *known <= length {
                        continue;
                    }
                    *known = length;
                }
                let open = state
                    .heads
                    .first()
                    .and_then(|head| untouched(state, head, &mut depths))
                    .unwrap_or(0)
                    * per_open_entry;
                let mut symbols = symbols.clone();
                symbols.push(symbol);
                pending.push(Reverse((symbols.len() + open, open, trials.len())));
                trials.push((std::mem::take(&mut state.heads), symbols));
            }
        }
        undo.restore(state);
        found
    }

    /// The smallest loss, starting with `from` entries, after which the input
    /// at `position` reads on, with its cost. Losing everything before the
    /// error costs extra.
    #[allow(clippy::too_many_arguments)]
    fn cheapest_discard<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        below: &[Entry],
        from: usize,
        position: usize,
        limit: usize,
        steps: &mut usize,
    ) -> Option<(usize, usize)>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        for (lost, entry) in below
            .iter()
            .enumerate()
            .take(MAX_DISCARDED_ENTRIES + 1)
            .skip(from)
        {
            let restart = lost > 0 && lost + 1 == below.len();
            let cost = lost + if restart { RESTART_COST } else { 0 };
            if cost >= limit {
                break;
            }
            let undo = Undo::new(state);
            if lost > 0 {
                state.heads = vec![Head::new(entry.vertex, state.scanner_state())];
            }
            let read = self.progress(state, search, position, steps);
            undo.restore(state);
            if read == PROOF {
                return Some((cost, lost));
            }
        }
        None
    }

    /// The top `limit` entries of one stack below the first head, topmost
    /// first.
    fn descent(&self, state: &GlrState, limit: usize) -> Result<Vec<Entry>, GlrError> {
        let mut below = Vec::new();
        let Some(head) = state.heads.first() else {
            return Ok(below);
        };
        let top = head.vertex();
        // A link leads to an older vertex unless empty symbols repeat, so what
        // was passed only matters from the first link that does not.
        let mut seen: Option<rustc_hash::FxHashSet<usize>> = None;
        let mut passed = 0;
        let mut lowest = usize::MAX;
        let mut at = top;
        let mut above = Vec::new();
        loop {
            below.push(Entry { vertex: at, above });
            if below.len() >= limit {
                return Ok(below);
            }
            above = Vec::new();
            // Skipped input is no entry of its own.
            loop {
                // Repeated empty symbols can put a vertex below itself.
                if seen.is_none() && at >= lowest {
                    let down = |&at: &usize| state.graph.first_link(at).map(|(to, _)| to);
                    let walk = std::iter::successors(Some(top), down);
                    seen = Some(walk.take(passed).collect());
                }
                if seen.as_mut().is_some_and(|seen| !seen.insert(at)) {
                    return Ok(below);
                }
                lowest = at;
                passed += 1;
                let skipped = state.graph.is_skipped(at);
                let Some((to, node)) = state.graph.first_link(at) else {
                    return Ok(below);
                };
                above.push(node);
                at = to;
                if !skipped {
                    break;
                }
            }
        }
    }

    /// How many tokens the parser reads from `position`, up to [`PROOF`].
    /// Reaching a finished parse counts as proof. The state is restored.
    fn progress<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        position: usize,
        steps: &mut usize,
    ) -> usize
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let trial = search
            .lasting_stacks(state)
            .map(|stacks| (stacks, position));
        if let Some(trial) = &trial
            && let Some(&known) = search.facts(&trial.0).tried.get(trial)
        {
            return known;
        }
        let read = self.read_ahead(state, search, position, PROOF, steps);
        let read = if read.finished { PROOF } else { read.tokens };
        // Without any steps left, the trial may have stopped early.
        if *steps > 0
            && let Some(trial) = trial
        {
            search.facts(&trial.0).tried.insert(trial, read);
        }
        read
    }

    /// Read up to `limit` tokens and restore the state.
    fn read_ahead<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        position: usize,
        limit: usize,
        steps: &mut usize,
    ) -> Advance
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        self.read_from(state, search, position, (position, limit), steps)
    }

    /// As [`Self::read_ahead`], but count only the tokens from `counted` on.
    /// No token may hide that place.
    fn read_from<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        position: usize,
        (counted, limit): (usize, usize),
        steps: &mut usize,
    ) -> Advance
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let stacks = search.lasting_stacks(state);
        let undo = Undo::new(state);
        if let Some(stacks) = &stacks
            && search.scanner.is_none()
        {
            let known = self.follow_known(state, search, stacks, position, (counted, limit), steps);
            undo.reset(state);
            if let Some(known) = known {
                undo.restore(state);
                return known;
            }
        }
        // The stacks and what they read so far, while they stay together.
        let mut path = stacks.map(|stacks| (stacks, Tokens::new()));
        let mut read = Advance {
            tokens: 0,
            position,
            finished: false,
        };
        let mut frontier = Frontier::default();
        // Stacks that split up can read the same text as different tokens.
        let place = counted;
        let mut counted = counted;
        while read.tokens < limit && *steps > 0 {
            *steps -= 1;
            let roots = state.roots.len();
            let from = read.position;
            let step = self.step(state, search, &mut frontier, from);
            *steps = steps.saturating_sub(search.long_reads);
            search.pay_for_links(state, steps);
            path = path.zip(search.read_alike).and_then(|(mut path, symbol)| {
                path.1.push(symbol);
                let tops = match &step {
                    Ok(Step::Moved { .. }) => Some(state.head_states().ok()?),
                    Ok(Step::Refused { .. }) => None,
                    _ => return None,
                };
                search.facts(&path.0).after.insert(path.clone(), tops);
                Some(path)
            });
            match step {
                Ok(Step::Moved { pos, read: shifted }) => {
                    if let Some((end, shifted)) = shifted
                        && from >= counted
                    {
                        read.tokens += usize::from(shifted == Shifted::Text);
                        counted = end;
                    }
                    read.position = pos;
                    let before = search.input.get(from..place).unwrap_or_default();
                    if pos > place && !before.trim_ascii().is_empty() {
                        break;
                    }
                }
                Ok(Step::Finished) => {
                    read.finished = state.roots.len() > roots;
                    break;
                }
                Ok(Step::Refused { start, .. }) => {
                    read.position = start;
                    break;
                }
                Err(_) => break,
            }
        }
        undo.restore(state);
        read
    }

    /// As [`Self::read_ahead`], if earlier trials of these stacks have shown
    /// all of it. This only has to read the tokens. The live stacks change.
    fn follow_known<L>(
        &self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        stacks: &HeadShapes,
        position: usize,
        (counted, limit): (usize, usize),
        steps: &mut usize,
    ) -> Option<Advance>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let mut read = Advance {
            tokens: 0,
            position,
            finished: false,
        };
        let mut path = (stacks.clone(), Tokens::new());
        while read.tokens < limit && *steps > 0 {
            *steps -= 1;
            let next = self.read(state, search, read.position);
            *steps = steps.saturating_sub(search.long_reads);
            let (symbol, span) = match next {
                Ok(Read::Token(symbol, span)) if search.split.is_empty() => (symbol, span),
                Ok(Read::Refused(at)) => {
                    read.position = at;
                    break;
                }
                _ => return None,
            };
            path.1.push(symbol);
            let Some(tops) = search.facts(stacks).after.get(&path)? else {
                read.position = span.0;
                break;
            };
            let shifted = self.shifted(symbol, span);
            if span.0 < counted && span.1 > counted {
                break;
            }
            read.tokens += usize::from(shifted == Shifted::Text && read.position >= counted);
            read.position = span.1;
            let ended = match shifted {
                Shifted::Text => Some(span.1),
                Shifted::Empty => last_token_end(&state.heads),
                Shifted::Extra if span.0 == span.1 => last_token_end(&state.heads),
                Shifted::Extra => None,
            };
            state.heads = tops
                .iter()
                .map(|&top| state.graph.stand_in(top, ended))
                .collect();
        }
        Some(read)
    }

    /// Where to continue without a guessed symbol, if the parser stops with it
    /// at a token that it could have read otherwise. The guess would turn that
    /// correct token into a second mistake.
    fn without_guess<L>(
        &mut self,
        state: &mut GlrState,
        search: &mut Search<'_, '_, L>,
        (symbol, position): (SymbolId, usize),
        (start, end): (usize, usize),
        steps: &mut usize,
    ) -> Option<usize>
    where
        L: FnMut(&str, usize, LexMode, bool) -> Result<NextToken, LexRefusal>,
    {
        let undo = Undo::new(state);
        let read = self
            .insert(state, symbol, start)
            .unwrap_or(false)
            .then(|| self.read_ahead(state, search, position, GUESS_TOKENS, steps));
        undo.restore(state);
        let read = read?;
        if read.finished || read.tokens == GUESS_TOKENS || read.position < end {
            return None;
        }
        let resume = read.position;
        let rest = self.read_ahead(state, search, resume, PROOF, steps);
        self.stack_limit = None;
        (rest.tokens == PROOF || (rest.finished && resume < search.input.len())).then_some(resume)
    }

    /// Shift a symbol the source lacks. Return false, with the stacks as they
    /// were, if no stack takes it.
    fn insert(
        &mut self,
        state: &mut GlrState,
        symbol: SymbolId,
        pos: usize,
    ) -> Result<bool, GlrError> {
        const CONTEXT: &str = "inserting a missing token";
        let heads = std::mem::take(&mut state.heads);
        let mark = state.graph.mark(&state.nodes);
        let mut missing = None;
        let mut next = Vec::new();
        let empty_at = state.symbols_end(pos);
        let mut ready = self.reduce_heads(state, &heads, symbol, empty_at)?;
        if !state.skipped.is_empty() && self.any_symbol_shift(state, &ready, symbol)? {
            state.lay_skipped(&mut ready)?;
        }
        for head in ready {
            for action in leaf_actions(self.tables.actions(state.graph.head_state(&head)?, symbol))
            {
                let Action::Shift(target) = action else {
                    continue;
                };
                let node = *missing.get_or_insert_with(|| state.nodes.push_missing(symbol, pos));
                let arrival = (&head, Arrival::Push(*target, node));
                self.advance(state, &mut next, mark, arrival, pos, CONTEXT)?;
            }
        }
        let inserted = !next.is_empty();
        state.heads = if inserted { next } else { heads };
        Ok(inserted)
    }

    /// Give up the forest nodes `lost`, topmost first, and the source text
    /// `skipped`. One error node holds both, with the parts that were
    /// understood as its children.
    fn discard(
        &self,
        state: &mut GlrState,
        keep: usize,
        lost: &[NodeId],
        skipped: Option<(usize, usize)>,
    ) -> Result<(), GlrError> {
        let chunk = skipped.map(|span| state.nodes.push_skipped(span));
        if lost.is_empty() {
            if let Some(chunk) = chunk {
                state.skipped.push(chunk);
            }
            return Ok(());
        }
        let mut children: Vec<NodeId> = lost.iter().rev().copied().collect();
        children.extend(std::mem::take(&mut state.skipped).into_nodes());
        children.extend(chunk);
        state.heads = vec![Head::new(keep, state.scanner_state())];
        let node = match children.as_slice() {
            [] => return Ok(()),
            &[only] if state.nodes.symbol(only) == Some(ERROR_SYMBOL) => only,
            &[first, ..] => {
                let span = |id| {
                    let span = state.nodes.span(id);
                    span.ok_or_else(|| GlrError::Parse("missing discarded forest node".into()))
                };
                let last = children.last().copied().unwrap_or(first);
                let span = (span(first)?.0, span(last)?.1);
                state.nodes.push_given_up(span, children)
            }
        };
        state.skipped.push(node);
        Ok(())
    }
}

/// Text after a mistake that [`after_lone_quote`] looks at.
const LONGEST_LINE: usize = 1 << 10;

/// The end of a quotation whose start is missing: the first quote after `start`
/// if the rest of the line has an odd number of that kind.
#[doc(hidden)]
#[must_use]
pub fn after_lone_quote(source: &[u8], start: usize) -> Option<usize> {
    // Every mistake asks, so a file on one line must not be read each time.
    let rest = source.get(start..)?.iter().take(LONGEST_LINE);
    let line: Vec<u8> = rest.copied().take_while(|&byte| byte != b'\n').collect();
    if line.len() == LONGEST_LINE {
        return None;
    }
    // A quote behind a backslash ends nothing.
    let mut escaped = false;
    let quotes = line.iter().enumerate().filter(|&(_, &byte)| {
        let plain = !escaped;
        escaped = plain && byte == b'\\';
        plain && matches!(byte, b'"' | b'\'' | b'`')
    });
    let quotes: Vec<_> = quotes.map(|(at, &byte)| (at, byte)).collect();
    let lone = |quote: u8| {
        let mut places = quotes.iter().filter(|&&(_, byte)| byte == quote);
        let first = places.next().map(|&(at, _)| at);
        first.filter(|_| places.count() % 2 == 0)
    };
    let first = [b'"', b'\'', b'`'].into_iter().filter_map(lone).min()?;
    Some(start + first + 1)
}

/// Words that only a token for free text reads as one.
#[doc(hidden)]
pub const FREE_WORDS: &[u8] = b"x x";

/// How many entries of the original stack lie below `head`. `depths` holds the
/// answer for each vertex that is known. Another stack of the parse can share
/// only the bottom with the original one, so a walk notes what it finds.
/// Otherwise every trial would go down all of a deep input again.
fn untouched(
    state: &GlrState,
    head: &Head,
    depths: &mut FxHashMap<usize, Option<usize>>,
) -> Option<usize> {
    let mut at = head.vertex();
    let mut passed = Vec::new();
    let found = loop {
        if let Some(&known) = depths.get(&at) {
            break known;
        }
        // Repeated empty symbols can put a vertex below itself.
        depths.insert(at, None);
        passed.push(at);
        match state.graph.first_link(at) {
            Some((below, _)) => at = below,
            None => break None,
        }
    };
    depths.extend(passed.into_iter().map(|vertex| (vertex, found)));
    found
}

/// Text that starts like `token` and that only a token without an end of its
/// own reads to the last byte. After a closing bracket, or without any
/// punctuation in front, two words are enough. After other punctuation the
/// words are on two lines, so a directive or comment that takes the rest of
/// its line still counts as one whole token.
#[doc(hidden)]
pub fn free_text_sample(token: &[u8]) -> Vec<u8> {
    let opening = token
        .iter()
        .take(8)
        .take_while(|byte| byte.is_ascii_punctuation())
        .count();
    let mut sample = token.get(..opening).unwrap_or_default().to_vec();
    let space = match sample.first() {
        None | Some(b')' | b']' | b'}' | b'>') => b' ',
        Some(_) => b'\n',
    };
    sample.extend([b'x', space, b'x']);
    sample
}

fn discard_at(below: &[Entry], lost: usize, resume: usize) -> Repair {
    let Some(entry) = below.get(lost) else {
        return Repair::Skip;
    };
    Repair::Discard {
        keep: entry.vertex,
        lost: below
            .iter()
            .take(lost + 1)
            .skip(1)
            .flat_map(|entry| &entry.above)
            .copied()
            .collect(),
        resume,
    }
}
