//! Public driver that runs the GLR engine and returns a trait-object forest.

use crate::forest_view::{Forest, ForestView, Span};
use crate::lexical_commitment::{
    CandidateOrigin, TokenCandidate, is_operator, select_global_lexical_candidate,
};
use crate::parse_forest::{ERROR_SYMBOL, ParseForest};
use crate::{Action, ParseTable, RuleId, StateId, SymbolId};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::OnceLock;

mod graph;
mod nodes;
mod recovery;
#[cfg(test)]
mod tests;
use graph::{Arrival, Head, Mark, PathError, Reduced, StackGraph};
use nodes::{NodeId, Nodes};
#[doc(hidden)]
pub use recovery::{FREE_WORDS, after_lone_quote, free_text_sample};
pub use recovery::{LexRefusal, RecoveredParse, RecoveryFailure};

#[cfg(feature = "perf_counters")]
use crate::perf;

#[cfg(feature = "glr_telemetry")]
use crate::telemetry::Telemetry;

/// Helper function to safely convert usize spans to u32, avoiding overflow on giant buffers
#[inline]
fn u32_span(start: usize, end: usize) -> (u32, u32) {
    (
        start.min(u32::MAX as usize) as u32,
        end.min(u32::MAX as usize) as u32,
    )
}

/// Structured facts for an unexpected-token GLR failure.
///
/// Carries the failing span, the offending symbol when one was lexed, and
/// the terminals that had a real action on at least one surviving stack
/// top, so callers can build diagnostics without parsing message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlrUnexpectedToken {
    /// Start byte of the offending token (or the failure position).
    pub byte_start: usize,
    /// End byte of the offending token (may equal `byte_start` at EOF).
    pub byte_end: usize,
    /// The offending symbol, or `None` when no token could be lexed.
    pub found: Option<SymbolId>,
    /// True when the failure is at end of input (the found symbol is EOF).
    pub found_is_eof: bool,
    /// Terminals with a shift, reduce, or accept action on a stack top.
    pub expected: Vec<SymbolId>,
}

fn unexpected_token_message(unexpected: &GlrUnexpectedToken) -> String {
    if unexpected.found_is_eof {
        format!(
            "unexpected end of input at byte {} (EOF)",
            unexpected.byte_start
        )
    } else {
        format!("unexpected token at byte {}", unexpected.byte_start)
    }
}

/// Error type for GLR parsing operations
#[derive(thiserror::Error, Debug)]
pub enum GlrError {
    /// Lexer error
    #[error("lexer error: {0}")]
    Lex(String),
    /// Parse error
    #[error("parse error: {0}")]
    Parse(String),
    /// Structured unexpected-token failure with expected terminals.
    #[error("{}", unexpected_token_message(.0))]
    UnexpectedToken(Box<GlrUnexpectedToken>),
    /// Other error
    #[error("{0}")]
    Other(String),
}

/// Bounded opaque scanner state carried by one GLR branch (#931).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ExternalScannerSnapshot(Vec<u8>);
impl ExternalScannerSnapshot {
    /// Wrap serialized scanner bytes as a branch snapshot.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    /// Empty (initial/reset) snapshot.
    pub fn empty() -> Self {
        Self(Vec::new())
    }
    /// Serialized bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    /// Consume into bytes.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}
/// External scanner that can be threaded per GLR branch (#931).
///
/// Forking a stack clones its [`ExternalScannerSnapshot`]; scanning a branch
/// restores that branch's snapshot first and the post-scan snapshot is stored
/// back only on stacks that shift the scanned token. Rejected or merged-away
/// branches drop their snapshots without mutating survivors.
pub trait BranchExternalScanner {
    /// Capture current state, or `None` when state cannot be snapshotted.
    fn snapshot(&self) -> Option<ExternalScannerSnapshot>;
    /// Restore a branch snapshot; `false` when restoration failed.
    fn restore(&mut self, snapshot: &ExternalScannerSnapshot) -> bool;
    /// Scan at `pos` from the currently restored state.
    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        mode: crate::LexMode,
    ) -> Option<crate::ts_lexer::NextToken>;
    /// Whether a stack may take a scanner token over `span` that it has not
    /// asked for. White space may only become a token if the internal lexer
    /// reads nothing behind it, whatever the parser accepts there.
    #[doc(hidden)]
    fn is_unread(&self, _input: &str, _span: std::ops::Range<usize>) -> bool {
        false
    }
    /// Called before the internal lexer reads for stacks whose last token
    /// ends right there (`follows`), or for stacks that skipped an extra since.
    #[doc(hidden)]
    fn before_internal_lexer(&mut self, _follows: bool) {}
    /// State of a branch in state `before` once it skips `extra`, which the
    /// internal lexer found. `None` keeps `before`. Only an extra whose rest
    /// the scanner has read changes the state.
    #[doc(hidden)]
    fn after_extra(
        &mut self,
        input: &str,
        extra: crate::ts_lexer::NextToken,
        before: &ExternalScannerSnapshot,
    ) -> Option<ExternalScannerSnapshot> {
        let _ = (input, extra, before);
        None
    }
}
/// The tokens that a scan may give.
#[derive(Clone, Copy)]
enum Scan {
    /// Those that the parse table marks for the state.
    Valid,
    /// Those with an action in the state, if the parse table marks fewer. The
    /// others follow a token that can match nothing, which the lexer reads first.
    Later,
    /// All of them. Tree-sitter asks like this once more when neither the
    /// scanner nor the lexer has found a token. Some scanners only then give
    /// one that the state has an action for. A token that the lexer reads in
    /// some other state rules this out, see [`some_mode_reads_text`].
    Any,
}

/// The [`crate::LexMode::external_lex_state`] of a call that only asks what the
/// lexer would read. The answer never becomes a token, so the lexer must not
/// remember the call, the white space it stepped over or a failure.
#[doc(hidden)]
pub const PROBE: u16 = u16::MAX;

/// Whether the lexer reads a fixed text in some mode. The lexer states that
/// Tree-sitter has also read tokens of other states, as long as they do not
/// clash. So where a state has no use for a stray `}`, Tree-sitter finds it and
/// never asks the scanner for something else. Patterns clash more often.
fn some_mode_reads_text(
    tables: &ParseTable,
    mut read: impl FnMut(crate::LexMode) -> Option<crate::ts_lexer::NextToken>,
) -> bool {
    let is_text = |token: crate::ts_lexer::NextToken| {
        let mut symbols = tables.symbol_metadata.iter();
        let known = symbols.find(|symbol| u32::from(symbol.symbol_id.0) == token.kind);
        known.is_some_and(|symbol| symbol.is_visible && !symbol.is_named)
    };
    let modes: BTreeSet<_> = tables.lex_modes.iter().map(|mode| mode.lex_state).collect();
    let mut modes = modes.into_iter().map(|lex_state| crate::LexMode {
        lex_state,
        external_lex_state: PROBE,
    });
    modes.any(|mode| read(mode).is_some_and(is_text))
}

struct LegacyScanner<E>(E);
impl<E> BranchExternalScanner for LegacyScanner<E>
where
    E: FnMut(&str, usize, &[bool], crate::LexMode) -> Option<crate::ts_lexer::NextToken>,
{
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        None
    }
    fn restore(&mut self, _s: &ExternalScannerSnapshot) -> bool {
        false
    }
    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        mode: crate::LexMode,
    ) -> Option<crate::ts_lexer::NextToken> {
        (self.0)(input, pos, valid, mode)
    }
}

/// Visit fork branches in table order. A plain action cell needs no
/// allocation, and nested forks use an explicit stack instead of recursion.
fn leaf_actions(actions: &[Action]) -> impl Iterator<Item = &Action> {
    let mut current = actions.iter();
    let mut parents = Vec::new();
    std::iter::from_fn(move || {
        loop {
            match current.next() {
                Some(Action::Fork(branches)) => {
                    if !current.as_slice().is_empty() {
                        parents.push(current.clone());
                    }
                    current = branches.iter();
                }
                Some(action) => return Some(action),
                None => current = parents.pop()?,
            }
        }
    })
}

fn reduce_actions_for(actions: &[Action]) -> impl Iterator<Item = RuleId> + '_ {
    leaf_actions(actions).filter_map(|action| match action {
        Action::Reduce(rid) => Some(*rid),
        _ => None,
    })
}

/// Stacks that a reduction made and that read their own token.
struct Rereading {
    /// The scanner state of each stack before the token at hand.
    before: Vec<Option<ExternalScannerSnapshot>>,
    heads: Vec<Head>,
}

/// Which external tokens to ask the scanner for.
type SharedMask = std::sync::Arc<[bool]>;

/// GLR parser driver that executes the parsing algorithm
pub struct Driver<'t> {
    /// LR tables used by the driver
    #[allow(dead_code)]
    tables: &'t ParseTable,
    /// Only needed when a declared extra shifts to the current state.
    required_extra_loops: OnceLock<HashSet<(StateId, SymbolId)>>,
    /// Last committed input boundary. Also used for token-stream EOF
    /// failure positions when the forest carries no source text.
    last_token_end: usize,
    // Kept per invocation so the public GlrError::Parse(String) contract
    // can remain intact without making downstream adapters parse prose.
    stack_limit: Option<(usize, usize)>,
    /// [`Self::MAX_SHARED_LINKS`], except in tests of the bound.
    shared_link_limit: usize,
    /// [`Self::MAX_ACTIVE_STACKS`], except in tests of the bound.
    shared_links_per_token: usize,
    /// A stricter limit that the caller set, however long the input is.
    shared_link_cap: usize,
    /// See [`Self::stop_when`].
    stop: Option<fn() -> bool>,
    /// Set by [`Self::read_tokens_per_stack`].
    tokens_per_stack: bool,
    /// The tokens of [`Scan::Later`] by state, as far as known.
    later: std::sync::Mutex<HashMap<StateId, SharedMask>>,
    /// Set by [`Self::join_across`].
    joining_extras: Vec<SymbolId>,
    /// Stacks that read again after a reduction, while [`Self::reduce_heads`]
    /// may set some aside.
    rereading: Option<Rereading>,
    /// Set by [`Self::start_at`].
    first_byte: usize,
    /// Telemetry instance for performance monitoring
    #[cfg(feature = "glr_telemetry")]
    telemetry: Option<&'t Telemetry>,
}

/// Pieces of skipped input, in order. Error recovery copies the stacks at every
/// step, and all of a long text can be pending, so copies share one list.
#[derive(Clone, Default)]
struct Skipped(Rc<Vec<NodeId>>);

impl Skipped {
    fn push(&mut self, node: NodeId) {
        Rc::make_mut(&mut self.0).push(node);
    }

    fn into_nodes(self) -> Vec<NodeId> {
        Rc::unwrap_or_clone(self.0)
    }
}

impl std::ops::Deref for Skipped {
    type Target = [NodeId];

    fn deref(&self) -> &[NodeId] {
        &self.0
    }
}

/// GLR parser state
struct GlrState {
    /// Tops of the live stacks, all at the same input boundary.
    heads: Vec<Head>,
    graph: StackGraph,
    nodes: Nodes,
    /// Complete start trees.
    roots: Vec<NodeId>,
    /// Bytes of source text, or zero for a stream of tokens.
    source_len: usize,
    /// Links and packed derivations retained beyond the first of each kind.
    shared_links: usize,
    /// Paths followed again without adding a derivation.
    repeats: usize,
    /// Supplied tokens that some stack has shifted.
    shifted_tokens: usize,
    tried_insertions: bool,
    /// Skipped input after the last symbol of every stack. It is laid down
    /// with the next symbol, so what is complete before it reduces first.
    skipped: Skipped,
    // One branch can reach EOF with an incomplete stack while its sibling
    // reduces the entire input. Keep the first rejection until all branches
    // at that lookahead have had a chance to supply a complete root.
    rejected_accept: Option<String>,
}

impl GlrState {
    fn new(
        tables: &ParseTable,
        source_len: usize,
        estimated_nodes: usize,
        snapshot: Option<ExternalScannerSnapshot>,
    ) -> Self {
        let (graph, head) = StackGraph::new(tables.initial_state, snapshot);
        Self {
            heads: vec![head],
            graph,
            nodes: Nodes::with_capacity(estimated_nodes),
            roots: Vec::new(),
            source_len,
            shared_links: 0,
            repeats: 0,
            shifted_tokens: 0,
            tried_insertions: false,
            skipped: Skipped::default(),
            rejected_accept: None,
        }
    }

    fn head_states(&self) -> Result<Vec<StateId>, GlrError> {
        self.heads
            .iter()
            .map(|head| self.graph.head_state(head))
            .collect()
    }

    /// Where a rule without symbols stands before a token at `start`: ahead
    /// of the pending skipped input, which goes on top of it.
    fn symbols_end(&self, start: usize) -> usize {
        let first = self.skipped.first();
        first
            .and_then(|&id| self.nodes.span(id))
            .map_or(start, |span| span.0)
    }

    /// Lay the pending skipped input over `heads`.
    fn lay_skipped(&mut self, heads: &mut [Head]) -> Result<(), GlrError> {
        for node in std::mem::take(&mut self.skipped).into_nodes() {
            for head in &mut *heads {
                self.graph.skip(head, node)?;
            }
        }
        Ok(())
    }

    /// An accept action must consume a complete start tree. A top node
    /// alone can hide a discarded prefix, and a non-EOF accept can drop
    /// the entire remaining suffix. Reject malformed table/stack pairs
    /// equally in debug and optimized builds.
    fn accept(
        &mut self,
        head: &Head,
        tables: &ParseTable,
        lookahead: SymbolId,
    ) -> Result<(), GlrError> {
        if lookahead != tables.eof_symbol {
            return Err(GlrError::Parse("accept action before EOF".into()));
        }
        let (roots, incomplete) =
            self.graph
                .complete_roots(head, &self.skipped, &mut self.nodes)?;
        if let Some(size) = incomplete {
            self.rejected_accept.get_or_insert_with(|| {
                format!("accepting stack has {size} nodes instead of one start tree")
            });
        }
        for id in roots {
            let symbol = self.nodes.symbol(id).ok_or_else(|| {
                GlrError::Parse("accepting stack references an absent root".into())
            })?;
            if symbol != tables.start_symbol() {
                self.rejected_accept.get_or_insert_with(|| {
                    format!(
                        "accepted symbol {:?} does not match start {:?}",
                        symbol,
                        tables.start_symbol()
                    )
                });
                continue;
            }
            self.roots.push(id);
        }
        Ok(())
    }

    /// An invalid Accept alone cannot trigger recovery or produce a prefix.
    fn check_accepts(&mut self) -> Result<(), GlrError> {
        if self.roots.is_empty()
            && let Some(reason) = self.rejected_accept.take()
        {
            return Err(GlrError::Parse(reason));
        }
        Ok(())
    }

    /// Remove unreachable repairs and reductions from rejected branches.
    /// Refuse a parse that is one of infinitely many.
    fn into_accepted_forest(mut self, tables: &ParseTable) -> Result<Forest, GlrError> {
        if self.tried_insertions || self.rejected_accept.is_some() || self.nodes.any_cyclic() {
            self.nodes.keep_below(&self.roots).map_err(|id| {
                let (start, end) = self.nodes.span(id).unwrap_or_default();
                let symbol = self.nodes.symbol(id).unwrap_or(ERROR_SYMBOL);
                GlrError::Parse(format!(
                    "parse aborted: reduction cycle at bytes {start}..{end}: symbol {} can derive itself, so the input has infinitely many parses",
                    symbol.0
                ))
            })?;
        }
        finish_forest(self.nodes, self.roots, tables)
    }
}

/// Symbol, span, rule and children of a node for [`Driver::forest_of`]. The
/// children are numbers of earlier nodes.
#[doc(hidden)]
pub type FinishedNode = (SymbolId, (usize, usize), Option<RuleId>, Vec<u32>);

fn finish_forest(
    nodes: Nodes,
    roots: Vec<NodeId>,
    tables: &ParseTable,
) -> Result<Forest, GlrError> {
    if nodes.is_full() {
        return Err(GlrError::Parse("the parse forest is too large".into()));
    }
    let mut forest = nodes.into_forest(roots);
    forest.columns = Some(
        tables
            .symbol_to_index
            .iter()
            .filter_map(|(&symbol, &column)| {
                (usize::from(symbol.0) != column).then_some((symbol, column))
            })
            .collect(),
    );
    Ok(forest)
}

/// Whether `own` is a shorter operator at the start of the operator `first`,
/// as `>` is in `>>`.
///
/// Only then can two readings both be right about the text. A stack that does
/// not expect a keyword would read it as a name, and one that does not expect
/// a line end would skip it. Neither may contradict a stack that knows better.
fn splits_operator(
    input: &str,
    first: crate::ts_lexer::NextToken,
    own: crate::ts_lexer::NextToken,
) -> bool {
    let text = input.get(first.start as usize..first.end as usize);
    own.start == first.start
        && own.start < own.end
        && own.end < first.end
        && text.is_some_and(is_operator)
}

/// Stacks that wait for the others to reach their position.
struct Parked {
    heads: Vec<Head>,
    /// Vertices from before this may belong to other stacks as well. Joining
    /// copies such a vertex once and then extends the copy in place.
    mark: Mark,
}

/// Insertion is speculative until the real lookahead shifts. A retry
/// may use a different lexical mode or an external scanner snapshot.
struct InsertionCheckpoint {
    heads: Vec<Head>,
    mark: Mark,
    shared_links: usize,
    repeats: usize,
    token_start: usize,
}

impl InsertionCheckpoint {
    fn restore(self, state: &mut GlrState, pos: &mut usize) {
        state.heads = self.heads;
        // Forget failed repairs, including their costs, without scanning
        // the entire prefix.
        state.graph.rewind(self.mark, &mut state.nodes);
        state.shared_links = self.shared_links;
        state.repeats = self.repeats;
        *pos = self.token_start;
    }
}

impl<'t> Driver<'t> {
    /// Maximum insertions allowed at a single position before forcing skip
    const MAX_INSERTS_PER_POS: u32 = 3;
    /// Stack links followed to name the terminals expected at one place.
    const MAX_EXPECTED_LINKS: usize = 1 << 16;
    /// Bound a scanner that repeatedly emits a marker without advancing.
    const MAX_ZERO_WIDTH_SHIFTS_PER_POS: usize = 1024;
    /// Most parser states that can be live at one input position.
    ///
    /// Parses in the same state share one stack top, so this bounds the
    /// grammar's nondeterminism, not the number of parse trees.
    pub const MAX_ACTIVE_STACKS: usize = 1024;
    /// Most alternative stack links and packed derivations in one parse of
    /// up to 1,024 tokens. A longer parse may retain
    /// [`Self::MAX_ACTIVE_STACKS`] for each token instead.
    ///
    /// Shared stacks keep ambiguity polynomial, but it still grows with the
    /// input. A single live stack uses none of this allowance. Several
    /// contexts that wait for later input can add a link each per token, even
    /// when only one of them succeeds, so long input needs the larger bound.
    pub const MAX_SHARED_LINKS: usize = 1 << 20;

    /// Create a new driver with the given parse tables
    pub fn new(tables: &'t ParseTable) -> Self {
        // EOF must be present in symbol_to_index mapping
        debug_assert!(
            tables.symbol_to_index.contains_key(&tables.eof_symbol),
            "EOF symbol {} must be present in symbol_to_index/action table",
            tables.eof_symbol.0
        );

        // Validate tables when strict-invariants feature is enabled
        #[cfg(feature = "strict-invariants")]
        {
            if let Err(e) = tables.validate() {
                panic!("Invalid parse table: {}", e);
            }
        }

        Self {
            tables,
            required_extra_loops: OnceLock::new(),
            last_token_end: 0,
            stack_limit: None,
            shared_link_limit: Self::MAX_SHARED_LINKS,
            shared_links_per_token: Self::MAX_ACTIVE_STACKS,
            shared_link_cap: usize::MAX,
            stop: None,
            tokens_per_stack: false,
            later: std::sync::Mutex::default(),
            joining_extras: Vec::new(),
            rereading: None,
            first_byte: 0,
            #[cfg(feature = "glr_telemetry")]
            telemetry: None,
        }
    }

    /// Retain at most `limit` shared links and packed derivations in each
    /// later parse. The built-in bound still applies, so a higher value has no
    /// effect.
    pub fn lower_shared_link_limit(&mut self, limit: usize) {
        self.shared_link_cap = limit;
    }

    /// End each later parse once `stop` returns `true`. The driver asks between
    /// small steps, also while it looks for repairs. The parse then fails with
    /// some [`GlrError`], so ask the source of `stop` whether that was the reason.
    /// From then on `stop` must return `true` until the parse has ended.
    pub fn stop_when(&mut self, stop: Option<fn() -> bool>) {
        self.stop = stop;
    }

    fn stopped(&self) -> bool {
        self.stop.is_some_and(|stop| stop())
    }

    fn check_stop(&self) -> Result<(), GlrError> {
        if self.stopped() {
            return Err(graph::stopped());
        }
        Ok(())
    }

    /// Let every stack read its own token, as Tree-sitter does.
    ///
    /// By default all stacks share one token, and only a shorter operator is
    /// read apart. A grammar written for Tree-sitter can give one text two
    /// tokens on purpose, such as the `<` of a template and of a comparison.
    pub fn read_tokens_per_stack(&mut self) {
        self.tokens_per_stack = true;
    }

    /// Let a token that allows no white space in front of it follow one of
    /// these extras, even if the text of the extra ends with white space.
    #[doc(hidden)]
    pub fn join_across(&mut self, extras: impl IntoIterator<Item = SymbolId>) {
        self.joining_extras = extras.into_iter().collect();
    }

    /// Whether the next token stands apart from the one before `symbol`.
    fn separates(&self, symbol: SymbolId) -> bool {
        self.declared_extra(symbol) && !self.joining_extras.contains(&symbol)
    }

    /// Whether a stack that reads `own` waits while others take `first` (#928).
    fn waits(
        &self,
        input: &str,
        first: crate::ts_lexer::NextToken,
        own: crate::ts_lexer::NextToken,
    ) -> bool {
        if self.tokens_per_stack {
            own != first
        } else {
            splits_operator(input, first, own)
        }
    }

    /// Start streaming parses at this byte, past a prefix that is not text,
    /// such as a byte order mark.
    pub fn start_at(&mut self, position: usize) {
        self.first_byte = position;
    }

    /// Return `(byte_checkpoint, limit)` when the last parse refused to
    /// retain more ambiguity. `limit` is the bound that was reached:
    /// [`Self::MAX_ACTIVE_STACKS`], [`Self::MAX_SHARED_LINKS`], the larger
    /// link bound of a parse over 1,024 tokens, or the one set with
    /// [`Self::lower_shared_link_limit`]. The checkpoint is
    /// the refused stack's input cursor. It does not identify an offending
    /// input token.
    ///
    /// Every streaming or token parse clears this fact before it starts.
    /// The returned error remains [`GlrError::Parse`] for existing callers.
    #[must_use]
    pub fn active_stack_limit_failure(&self) -> Option<(usize, usize)> {
        self.stack_limit
    }

    /// Last byte boundary committed by this invocation, before any
    /// uncommitted lookahead. This is a progress checkpoint for driver
    /// failures, distinct from an offending token's own source range.
    /// Both streaming and token parsing reset it at entry.
    #[must_use]
    pub fn input_checkpoint(&self) -> usize {
        self.last_token_end
    }

    fn declared_extra(&self, symbol: SymbolId) -> bool {
        self.tables.extras.contains(&symbol) || self.tables.grammar.extras.contains(&symbol)
    }

    /// The builders add a same-state shift for trivia only where no
    /// grammar shift exists. Remapped tables (including older v2 bytes)
    /// retain nonterminal GOTOs but discard terminal transitions.
    ///
    /// Recover just the relevant LR items from the start. An active
    /// A → α • B β predicts every B production if FIRST(β a) is nonempty.
    /// Emptiness is independent of the particular lookahead a, so each
    /// (state, nonterminal) needs expansion at most once. Follow shifts
    /// only where an active item requires that terminal. A later action
    /// or precedence decision cannot cancel an earlier required shift.
    fn collect_required_extra_loops(&self) -> HashSet<(StateId, SymbolId)> {
        use adze_ir::Symbol::{External, NonTerminal, Terminal};

        let table = self.tables;
        let mut required = HashSet::new();
        // A genuine self-shift must advance an item at dot zero,
        // otherwise the minimum dot in its kernel would increase.
        if !table.grammar.all_rules().any(|rule| {
            matches!(rule.rhs.first(), Some(Terminal(t) | External(t)) if self.declared_extra(*t))
        }) {
            return required;
        }

        // Match RuleIndex even when callers have grouped productions
        // differently in the IR's public storage.
        let mut alternatives = HashMap::new();
        for rule in table.grammar.all_rules() {
            alternatives
                .entry(rule.lhs)
                .or_insert_with(Vec::new)
                .push(rule);
        }
        let first = OnceLock::new();
        let predicts = |tail: &[adze_ir::Symbol]| {
            !matches!(tail.first(), Some(NonTerminal(_)))
                || first
                    .get_or_init(|| crate::FirstFollowSets::compute(&table.grammar))
                    .as_ref()
                    .is_ok_and(|sets| {
                        sets.first_with_lookahead(tail, table.eof_symbol)
                            .is_ok_and(|lookaheads| lookaheads.ones().next().is_some())
                    })
        };
        let start = (table.initial_state, table.start_symbol);
        let mut seen = HashSet::from([start]);
        let mut pending = vec![start];
        while let Some((from, lhs)) = pending.pop() {
            let Some(rules) = alternatives.get(&lhs) else {
                continue;
            };
            for rule in rules {
                let mut state = from;
                let mut suffix = rule.rhs.iter();
                while let Some(symbol) = suffix.next() {
                    match *symbol {
                        NonTerminal(nt) => {
                            let Some(next) = table.goto(state, nt).filter(|s| s.0 != 0) else {
                                break;
                            };
                            if !seen.contains(&(state, nt)) && predicts(suffix.as_slice()) {
                                seen.insert((state, nt));
                                pending.push((state, nt));
                            }
                            state = next;
                        }
                        Terminal(t) | External(t) => {
                            let Some(to) =
                                leaf_actions(table.actions(state, t)).find_map(|a| match a {
                                    Action::Shift(to) => Some(*to),
                                    _ => None,
                                })
                            else {
                                break;
                            };
                            if to == state && self.declared_extra(t) {
                                required.insert((state, t));
                            }
                            state = to;
                        }
                        _ => break,
                    }
                }
            }
        }
        required
    }

    fn automatic_extra_shift(&self, state: StateId, symbol: SymbolId, to: StateId) -> bool {
        to == state
            && self.declared_extra(symbol)
            && (state.0 == 0
                || !self
                    .required_extra_loops
                    .get_or_init(|| self.collect_required_extra_loops())
                    .contains(&(state, symbol)))
    }

    fn expects_lookahead(&self, state: StateId, symbol: SymbolId, action: &Action) -> bool {
        match action {
            Action::Shift(to) => !self.automatic_extra_shift(state, symbol, *to),
            Action::Fork(actions) => actions
                .iter()
                .any(|branch| self.expects_lookahead(state, symbol, branch)),
            _ => action.uses_lookahead(),
        }
    }

    /// Require a real action on at least one stack top. Automatic extras
    /// alone would mislead diagnostics. A required shift is still expected.
    fn expected_terminals_for_tops(&self, tops: &[StateId]) -> Vec<SymbolId> {
        // Symbol ids can be sparse in hand-built tables, so visit the mapped
        // symbols, which are in order. Most of them have no action, so look
        // there first: this runs at every mistake, for each column.
        let rows: Vec<_> = tops
            .iter()
            .filter_map(|top| Some((*top, self.tables.action_table.get(usize::from(top.0))?)))
            .collect();
        let columns = self.tables.symbol_to_index.iter();
        columns
            .filter(|&(&sym, &column)| {
                rows.iter().any(|(top, row)| {
                    row.get(column)
                        .into_iter()
                        .flatten()
                        .any(|action| self.expects_lookahead(*top, sym, action))
                }) && sym != ERROR_SYMBOL
                    && !self.tables.nonterminal_to_index.contains_key(&sym)
            })
            .map(|(sym, _)| *sym)
            .collect()
    }

    /// The terminals that some live stack can shift or accept at `pos`.
    ///
    /// A state shared by several rules can reduce on a terminal that only one
    /// of them allows next, so follow the reductions on the real stacks.
    fn expected_terminals(
        &mut self,
        state: &mut GlrState,
        pos: usize,
    ) -> Result<Vec<SymbolId>, GlrError> {
        let mut expected = self.expected_terminals_for_tops(&state.head_states()?);
        let heads = state.heads.clone();
        let empty_at = state.symbols_end(pos);
        let started = state.graph.walked();
        let (shared_links, repeats) = (state.shared_links, state.repeats);
        let stack_limit = self.stack_limit;
        state.nodes.trial = true;
        expected.retain(|&symbol| {
            // A stack that is too costly to follow keeps the table's answer.
            if state.graph.walked() - started > Self::MAX_EXPECTED_LINKS {
                return true;
            }
            let mark = state.graph.mark(&state.nodes);
            let usable = self
                .reduce_heads(state, &heads, symbol, empty_at)
                .and_then(|ready| self.any_use(state, &ready, symbol));
            state.graph.rewind(mark, &mut state.nodes);
            (state.shared_links, state.repeats) = (shared_links, repeats);
            usable.unwrap_or(true)
        });
        state.nodes.trial = false;
        // Limits reached here say nothing about the parse itself.
        self.stack_limit = stack_limit;
        Ok(expected)
    }

    /// Whether any of these reduced stacks shifts or accepts `symbol`.
    fn any_use(
        &self,
        state: &GlrState,
        heads: &[Head],
        symbol: SymbolId,
    ) -> Result<bool, GlrError> {
        for head in heads {
            let top = state.graph.head_state(head)?;
            if leaf_actions(self.tables.actions(top, symbol)).any(|action| match *action {
                Action::Shift(to) => !self.automatic_extra_shift(top, symbol, to),
                Action::Accept => true,
                _ => false,
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Set telemetry instance for performance monitoring
    #[cfg(feature = "glr_telemetry")]
    pub fn with_telemetry(mut self, telemetry: &'t Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Build union of valid external symbols across these stacks
    fn union_valid_external_symbols(&self, tops: &[StateId]) -> Vec<bool> {
        let mut mask = vec![false; self.tables.external_token_count];
        for &top in tops {
            for (slot, valid) in mask.iter_mut().zip(self.valid_external_for_top(top)) {
                *slot |= valid;
            }
        }
        mask
    }

    /// Parse input with Tree-sitter compatible streaming lexer.
    ///
    /// This implements the full GLR-aware lexing algorithm:
    /// - Lexes at each position based on active stack states
    /// - Shares one token among all stacks, except those that read a shorter operator
    /// - Integrates external scanners when present
    ///
    /// A zero-width marker can change the lex mode without consuming input.
    /// More than 1024 consecutive shifts without advancing the cursor return
    /// a lexical error.
    pub fn parse_streaming<L, E>(
        &mut self,
        input: &str,
        internal_lexer: L,
        external_scanner: Option<E>,
    ) -> Result<Forest, GlrError>
    where
        L: FnMut(&str, usize, crate::LexMode) -> Option<crate::ts_lexer::NextToken>,
        E: FnMut(&str, usize, &[bool], crate::LexMode) -> Option<crate::ts_lexer::NextToken>,
    {
        let mut legacy = external_scanner.map(LegacyScanner);
        let dyn_scanner: Option<&mut dyn BranchExternalScanner> = match legacy.as_mut() {
            Some(s) => Some(s as &mut dyn BranchExternalScanner),
            None => None,
        };
        self.parse_streaming_inner(input, internal_lexer, dyn_scanner)
    }

    /// Parse with a branch-aware external scanner (#931): each stack carries
    /// its own snapshot, fork clones it, and only shifting branches commit
    /// the post-scan snapshot.
    ///
    /// The scanner goes first on each stack, and the internal lexer covers
    /// what it declines. It also runs at the end of the input. A zero-width
    /// external token applies only to the stacks whose scan produced it. The
    /// others keep their place and lex again at the same position.
    pub fn parse_streaming_with_branch_scanner<L, S>(
        &mut self,
        input: &str,
        internal_lexer: L,
        external_scanner: Option<&mut S>,
    ) -> Result<Forest, GlrError>
    where
        L: FnMut(&str, usize, crate::LexMode) -> Option<crate::ts_lexer::NextToken>,
        S: BranchExternalScanner,
    {
        let dyn_scanner: Option<&mut dyn BranchExternalScanner> = match external_scanner {
            Some(s) => Some(s as &mut dyn BranchExternalScanner),
            None => None,
        };
        self.parse_streaming_inner(input, internal_lexer, dyn_scanner)
    }

    fn valid_external_for_top(&self, top: StateId) -> Vec<bool> {
        // The automaton records validity by scanner slot. A slot can share
        // the column of an ordinary token, so prefer it over the columns.
        if let Some(row) = self
            .tables
            .external_scanner_states
            .get(usize::from(top.0))
            .filter(|row| row.len() == self.tables.external_token_count)
        {
            return row.clone();
        }
        let mut mask = vec![false; self.tables.external_token_count];
        for ext_idx in 0..self.tables.external_token_count {
            let sym = SymbolId((self.tables.token_count + ext_idx) as u16);
            if !self.tables.actions(top, sym).is_empty() {
                mask[ext_idx] = true;
            }
        }
        mask
    }

    /// The tokens of [`Scan::Later`]. None if the state marks all of them.
    fn later_external_for_top(&self, top: StateId) -> SharedMask {
        let externals = &self.tables.grammar.externals;
        if !self.tokens_per_stack || externals.len() != self.tables.external_token_count {
            return SharedMask::default();
        }
        let mut known = self
            .later
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let find = || {
            let used = |token: &adze_ir::ExternalToken| {
                !self.tables.actions(top, token.symbol_id).is_empty()
            };
            let used: SharedMask = externals.iter().map(used).collect();
            let first = self.valid_external_for_top(top);
            let more = used.iter().zip(first).any(|(used, first)| *used && !first);
            if more { used } else { SharedMask::default() }
        };
        SharedMask::clone(known.entry(top).or_insert_with(find))
    }

    /// Scan for one stack, starting from its own scanner state. Returns the
    /// token and the state that a stack shifting it must keep.
    fn scan_branch(
        &self,
        scanner: &mut dyn BranchExternalScanner,
        head: &Head,
        top: StateId,
        input: &str,
        pos: usize,
        scan: Scan,
    ) -> Option<(crate::ts_lexer::NextToken, ExternalScannerSnapshot)> {
        let mode = self.tables.lex_mode(top);
        let valid = match scan {
            Scan::Valid if mode.external_lex_state == 0 => return None,
            Scan::Valid => self.valid_external_for_top(top),
            Scan::Later => self.later_external_for_top(top).to_vec(),
            Scan::Any => vec![true; self.tables.external_token_count],
        };
        if !valid.contains(&true) || !scanner.restore(head.snapshot.as_ref()?) {
            return None;
        }
        let token = scanner.scan(input, pos, &valid, mode)?;
        if matches!(scan, Scan::Any) {
            let symbol = SymbolId(u16::try_from(token.kind).ok()?);
            let span = pos..token.end as usize;
            if self.tables.actions(top, symbol).is_empty() || !scanner.is_unread(input, span) {
                return None;
            }
        }
        // A token whose state cannot be kept would corrupt later scans.
        Some((token, scanner.snapshot()?))
    }

    fn parse_streaming_inner<L>(
        &mut self,
        input: &str,
        mut internal_lexer: L,
        mut external_scanner: Option<&mut dyn BranchExternalScanner>,
    ) -> Result<Forest, GlrError>
    where
        L: FnMut(&str, usize, crate::LexMode) -> Option<crate::ts_lexer::NextToken>,
    {
        self.stack_limit = None;
        self.last_token_end = 0;
        let branch_capable = external_scanner
            .as_ref()
            .map(|s| s.snapshot().is_some())
            .unwrap_or(false);
        let initial_snapshot = if branch_capable {
            external_scanner.as_ref().and_then(|s| s.snapshot())
        } else {
            None
        };
        let estimated_nodes = (input.len() / 10).max(64);
        let mut state = GlrState::new(self.tables, input.len(), estimated_nodes, initial_snapshot);
        state.graph.stop = self.stop;

        let mut pos = self.first_byte;
        let mut inserts_at_pos: u32 = 0;
        let mut zero_width_shifts = 0;
        let mut rereads = 0;
        let mut eof_expected = None;
        // The first token that no stack could use. Repairs follow it.
        let mut mistake: Option<GlrUnexpectedToken> = None;
        let mut checkpoint: Option<InsertionCheckpoint> = None;
        // Stacks at other positions. An empty token after padding moves only
        // the stacks that take it. The stacks furthest behind always go next.
        let mut ahead: BTreeMap<usize, Parked> = BTreeMap::new();
        // Stacks that failed here while others wait, with the first such
        // token. Recovery sees all of them if no other token fits either.
        let mut rejected: Option<(crate::ts_lexer::NextToken, Vec<Head>)> = None;

        // Main parse loop - lex at each position based on active stacks
        while pos <= input.len() && !(state.heads.is_empty() && ahead.is_empty()) {
            self.check_stop()?;
            if let Some(first) = ahead.keys().next().copied()
                && (first <= pos || state.heads.is_empty())
            {
                let heads = std::mem::take(&mut state.heads);
                self.park(&mut state, &mut ahead, pos, &heads)?;
                if first != pos {
                    pos = first;
                    zero_width_shifts = 0;
                    inserts_at_pos = 0;
                    rejected = None;
                }
                if let Some(parked) = ahead.remove(&pos) {
                    state.heads = parked.heads;
                }
            }
            if self.last_token_end != pos {
                rereads = 0;
            }
            self.last_token_end = pos;
            let mut branch_posts: std::collections::HashMap<
                usize,
                (crate::ts_lexer::NextToken, ExternalScannerSnapshot),
            > = std::collections::HashMap::new();
            let eof = crate::ts_lexer::NextToken {
                kind: self.tables.eof_symbol.0 as u32,
                start: pos as u32,
                end: pos as u32,
            };
            // Stacks that wait while others take a zero-width token.
            let mut waiting = Vec::new();
            // If we're at EOF, use EOF token
            let mut split = false;
            let lookahead = if pos >= input.len() && !branch_capable {
                eof
            } else {
                // Gather distinct lex modes from all active stacks
                // Use SmallVec since there are typically only 1-2 distinct modes
                let mut modes: SmallVec<[crate::LexMode; 2]> = SmallVec::new();
                let tops = state.head_states()?;
                for &top in &tops {
                    let mode = self.tables.lex_mode(top);
                    if !modes.contains(&mode) {
                        modes.push(mode);
                    }
                }

                // Collect candidate tokens from all modes
                let mut candidates = Vec::new();
                // Stacks with one lex mode read alike, unless a branch scanner
                // is there and only some of them follow a token directly.
                type Reader = (crate::LexMode, bool);
                let mut by_mode: SmallVec<[(Reader, SmallVec<[TokenCandidate; 2]>); 2]> =
                    SmallVec::new();
                let candidate = |token, external| TokenCandidate {
                    token,
                    origin: if external {
                        CandidateOrigin::External
                    } else {
                        CandidateOrigin::Internal
                    },
                };

                let mut scanned = None;
                if branch_capable {
                    // Per-branch scan (#931): restore each stack's snapshot,
                    // scan, capture post state for that stack only.
                    let mut internal: SmallVec<[Reader; 2]> = SmallVec::new();
                    let mut unread = false;
                    let empty = |token: &crate::ts_lexer::NextToken| {
                        // A zero-width token goes before all others.
                        token.start as usize >= pos && token.start == token.end
                    };
                    for (idx, (head, &top)) in state.heads.iter().zip(&tops).enumerate() {
                        let mode = self.tables.lex_mode(top);
                        // Stacks in one mode get the same internal token. But
                        // some tokens fit only right after another one, where
                        // a different stack may have skipped white space.
                        let reader = (mode, head.token_end == Some(pos));
                        let Some(ext) = external_scanner.as_deref_mut() else {
                            continue;
                        };
                        let mut found = self.scan_branch(ext, head, top, input, pos, Scan::Valid);
                        if found.is_none() && !internal.contains(&reader) {
                            internal.push(reader);
                            ext.before_internal_lexer(reader.1);
                            let token = if pos >= input.len() {
                                Some(eof)
                            } else {
                                internal_lexer(input, pos, mode)
                            };
                            let own = token.map(|token| candidate(token, false));
                            by_mode.push((reader, own.into_iter().collect()));
                            match token {
                                Some(token) if !candidates.contains(&(token, false)) => {
                                    candidates.push((token, false));
                                }
                                Some(_) => {}
                                None => unread = true,
                            }
                        }
                        if found.is_none()
                            && (by_mode.iter().find(|(known, _)| *known == reader)).is_some_and(
                                |(_, own)| {
                                    let behind = |start| start as usize > pos;
                                    own.iter()
                                        .all(|own| own.token == eof || behind(own.token.start))
                                },
                            )
                        {
                            found = self.scan_branch(ext, head, top, input, pos, Scan::Later);
                        }
                        if let Some((token, post)) = found {
                            branch_posts.insert(idx, (token, post));
                            if scanned.is_none_or(|first| empty(&token) && !empty(&first)) {
                                scanned = Some(token);
                            }
                            if !candidates.contains(&(token, true)) {
                                candidates.push((token, true));
                            }
                        }
                    }
                    // A token that another stack reads here is one that Tree-sitter
                    // would find for this stack too, and end it.
                    if candidates.is_empty() && self.tokens_per_stack && unread {
                        let mut elsewhere = None;
                        for (idx, (head, &top)) in state.heads.iter().zip(&tops).enumerate() {
                            if let Some(ext) = external_scanner.as_deref_mut()
                                && let Some((token, post)) =
                                    self.scan_branch(ext, head, top, input, pos, Scan::Any)
                                && !*elsewhere.get_or_insert_with(|| {
                                    some_mode_reads_text(self.tables, |mode| {
                                        internal_lexer(input, pos, mode)
                                    })
                                })
                            {
                                branch_posts.insert(idx, (token, post));
                                scanned = scanned.or(Some(token));
                                candidates.push((token, true));
                            }
                        }
                    }
                }
                for mode in if branch_capable {
                    SmallVec::new()
                } else {
                    modes
                } {
                    let mut own = SmallVec::new();
                    // Try internal lexer (it handles extras/whitespace internally via advance)
                    if let Some(token) = internal_lexer(input, pos, mode) {
                        candidates.push((token, false)); // false = internal
                        own.push(candidate(token, false));
                    }

                    // Try external scanner if applicable
                    if mode.external_lex_state != 0
                        && let Some(ref mut ext) = external_scanner
                    {
                        // Build union of valid external symbols across this mode's stacks
                        let users: Vec<_> = tops
                            .iter()
                            .copied()
                            .filter(|&top| self.tables.lex_mode(top) == mode)
                            .collect();
                        let valid_ext = self.union_valid_external_symbols(&users);

                        // Only call external scanner if at least one symbol is valid
                        if valid_ext.iter().any(|&b| b)
                            && let Some(token) = ext.scan(input, pos, &valid_ext, mode)
                        {
                            candidates.push((token, true)); // true = external
                            own.push(candidate(token, true));
                        }
                    }
                    by_mode.push(((mode, false), own));
                }

                if candidates.is_empty() {
                    if !ahead.is_empty() {
                        // These stacks fail while others can still continue.
                        state.heads.clear();
                        continue;
                    }
                    if let Some(original) = checkpoint.take() {
                        original.restore(&mut state, &mut pos);
                        // These stacks may stand on entries that are gone now.
                        rejected = None;
                        if self.try_skip_character(&mut state, input, &mut pos)? {
                            inserts_at_pos = 0;
                            zero_width_shifts = 0;
                            continue;
                        }
                    }
                    // No token can be lexed at this position in any
                    // surviving stack's lex mode: this is an
                    // unexpected-token failure at `pos`, and the stack
                    // tops name the expected terminals.
                    let expected = self.expected_terminals(&mut state, pos)?;
                    return Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                        byte_start: pos,
                        byte_end: pos,
                        found: None,
                        found_is_eof: pos >= input.len(),
                        expected,
                    })));
                }

                // Each stack scans from its own state, so a scanner token is
                // only for the stacks whose scan gave it. The others read
                // again at this position, whatever they would find.
                if let Some(token) = scanned {
                    let heads = std::mem::take(&mut state.heads);
                    let posts = std::mem::take(&mut branch_posts);
                    for (idx, head) in heads.into_iter().enumerate() {
                        match posts.get(&idx) {
                            Some((own, post)) if *own == token => {
                                branch_posts.insert(state.heads.len(), (token, post.clone()));
                                state.heads.push(head);
                            }
                            _ => waiting.push(head),
                        }
                    }
                }

                // The token that each stack would read alone (#928).
                let mut own_tokens: SmallVec<[Option<TokenCandidate>; 4]> = SmallVec::new();
                let first = if scanned.is_some() {
                    split = scanned.is_some_and(|token| token.start < token.end);
                    scanned
                } else {
                    let mut own_by_mode: SmallVec<[(Reader, TokenCandidate); 2]> = SmallVec::new();
                    for (reader, own) in &by_mode {
                        let users: Vec<_> = tops
                            .iter()
                            .copied()
                            .filter(|&top| self.tables.lex_mode(top) == reader.0)
                            .collect();
                        if !own.is_empty() {
                            let best = select_global_lexical_candidate(self.tables, own, &users)?;
                            let best = own.iter().find(|known| known.token == best.token);
                            own_by_mode.extend(best.map(|own| (*reader, *own)));
                        }
                    }
                    let heads = state.heads.iter().zip(&tops).enumerate();
                    own_tokens.extend(heads.map(|(idx, (head, &top))| {
                        let scanned = branch_posts.get(&idx);
                        scanned
                            .map(|(token, _)| candidate(*token, true))
                            .or_else(|| {
                                let follows = branch_capable && head.token_end == Some(pos);
                                let reader = (self.tables.lex_mode(top), follows);
                                let mut known = own_by_mode.iter();
                                known
                                    .find(|(known, _)| *known == reader)
                                    .map(|(_, own)| *own)
                            })
                    }));
                    // Only a token that some stack reads can go first. The
                    // others would leave every stack waiting.
                    let mut distinct: Vec<TokenCandidate> = Vec::new();
                    for own in own_tokens.iter().flatten() {
                        if !distinct.contains(own) {
                            distinct.push(*own);
                        }
                    }
                    Some(select_global_lexical_candidate(self.tables, &distinct, &tops)?.token)
                };
                let first = first.ok_or_else(|| GlrError::Lex("no token was read".into()))?;

                // Stacks that read a shorter operator wait their turn. All
                // others share the first token, whatever they read alone.
                let shorter = |own: &Option<TokenCandidate>| {
                    own.is_some_and(|own| self.waits(input, first, own.token))
                };
                if own_tokens.iter().any(shorter) {
                    let heads = std::mem::take(&mut state.heads);
                    let posts = std::mem::take(&mut branch_posts);
                    for (idx, (head, own)) in heads.into_iter().zip(&own_tokens).enumerate() {
                        if shorter(own) {
                            waiting.push(head);
                            continue;
                        }
                        if let Some(post) = posts.get(&idx) {
                            branch_posts.insert(state.heads.len(), post.clone());
                        }
                        state.heads.push(head);
                    }
                    split = true;
                }
                first
            };

            // Process this token through the GLR parser
            let token_sym = SymbolId(u16::try_from(lookahead.kind).map_err(|_| {
                GlrError::Lex(format!("terminal ID {} is out of range", lookahead.kind))
            })?);
            let token_start = lookahead.start as usize;
            let token_end = lookahead.end as usize;
            if token_start < pos || input.get(token_start..token_end).is_none() {
                return Err(GlrError::Lex(format!(
                    "invalid token range {token_start}..{token_end} at byte {pos}"
                )));
            }
            if token_sym == self.tables.eof_symbol
                && (token_start != input.len() || token_end != input.len())
            {
                return Err(GlrError::Lex(format!(
                    "premature EOF at {token_start}..{token_end} for {} bytes",
                    input.len()
                )));
            }

            // A generated lexer may reach EOF only after consuming declared
            // extras. Recovery must insert at that proven physical EOF, not
            // at the request position before those extras. Preserve insertion
            // limits when the cursor is already there.
            if token_sym == self.tables.eof_symbol
                && token_start == input.len()
                && token_end == input.len()
                && token_start > pos
            {
                pos = token_start;
                // Reductions can fail before the EOF acceptance check.
                // The trailing extras have already been consumed here.
                self.last_token_end = pos;
                inserts_at_pos = 0;
                if !ahead.is_empty() {
                    // Stacks before the end of the input go first.
                    state.heads.append(&mut waiting);
                    continue;
                }
            }

            // Beside a branch scanner, the lexer returns extras one by one
            // so that every stack can scan again after each of them.
            if branch_capable
                && waiting.is_empty()
                && token_end > pos
                && self.declared_extra(token_sym)
            {
                let tops = state.head_states()?;
                let passes = |&top: &StateId| {
                    leaf_actions(self.tables.actions(top, token_sym)).any(|action| {
                        matches!(*action, Action::Shift(to)
                            if self.automatic_extra_shift(top, token_sym, to))
                    })
                };
                if branch_posts.values().all(|(token, _)| *token != lookahead)
                    && tops.iter().all(passes)
                {
                    if let Some(scanner) = external_scanner.as_deref_mut() {
                        for head in &mut state.heads {
                            if let Some(before) = &head.snapshot
                                && let Some(after) = scanner.after_extra(input, lookahead, before)
                            {
                                head.snapshot = Some(after);
                            }
                        }
                    }
                    if !self.separates(token_sym) {
                        for head in &mut state.heads {
                            head.token_end = Some(token_end);
                        }
                    }
                    pos = token_end;
                    zero_width_shifts = 0;
                    continue;
                }
            }

            // Keep the heads with their pre-scan snapshots. Recovery re-lexes
            // here if no stack shifts the token, and must not commit its
            // speculative scanner advance.
            let before = state.heads.clone();
            // Commit post-scan snapshot only to branches whose scan produced
            // the committed token; rejected branches drop theirs (#931).
            if branch_capable {
                for (idx, head) in state.heads.iter_mut().enumerate() {
                    if let Some((tok, post)) = branch_posts.get(&idx)
                        && *tok == lookahead
                    {
                        head.snapshot = Some(post.clone());
                    }
                }
                if let Some(ext) = external_scanner.as_deref_mut() {
                    // Leave shared scanner at a committed branch state if any.
                    if let Some(s) = state.heads.iter().find_map(|head| head.snapshot.clone()) {
                        let _ = ext.restore(&s);
                    }
                }
            }
            if self.tokens_per_stack && state.skipped.is_empty() {
                self.rereading = Some(Rereading {
                    before: before.iter().map(|head| head.snapshot.clone()).collect(),
                    heads: Vec::new(),
                });
            }
            // Process all stacks with this token
            let processed = self.process_token(&mut state, token_sym, (token_start, token_end));
            // A failed parse must not leave this for the next one.
            let mut again = (self.rereading.take()).map_or_else(Vec::new, |known| known.heads);
            let (mut next, has_any_real_action) = processed?;
            if !again.is_empty() {
                rereads += 1;
                if rereads > Self::MAX_ZERO_WIDTH_SHIFTS_PER_POS {
                    // Inserted symbols can make a scanner offer empty tokens
                    // forever. The input is at fault then, not the scanner.
                    if let Some(mistake) = mistake {
                        return Err(GlrError::UnexpectedToken(Box::new(mistake)));
                    }
                    return Err(GlrError::Lex(format!(
                        "too many reductions without a token at byte {pos}"
                    )));
                }
                for head in &mut again {
                    head.token_end = before.iter().filter_map(|head| head.token_end).max();
                }
                waiting.append(&mut again);
                if token_sym == self.tables.eof_symbol {
                    state.check_accepts()?;
                    state.heads = waiting;
                    continue;
                }
            }
            // An empty token leaves white space before it in place.
            let ended = if token_start == token_end {
                before.iter().filter_map(|head| head.token_end).max()
            } else {
                (!self.separates(token_sym)).then_some(token_end)
            };
            for head in &mut next {
                head.token_end = ended;
            }

            state.check_accepts()?;
            // If no stack had any real action, try recovery
            if !has_any_real_action && !waiting.is_empty() {
                // These stacks fail while others can still continue.
                if split {
                    let (_, heads) = rejected.get_or_insert_with(|| (lookahead, Vec::new()));
                    heads.extend(before);
                }
                state.heads = waiting;
                continue;
            }
            if !has_any_real_action && !ahead.is_empty() {
                rejected = None;
                state.heads.clear();
                continue;
            }
            if !has_any_real_action && !state.roots.is_empty() {
                // Other stacks have accepted the input. These had only read
                // its end again.
                state.heads.clear();
                break;
            }
            if !has_any_real_action {
                // No stack could use any token. Recover from the first one.
                let (failed, mut heads) =
                    rejected.take().unwrap_or_else(|| (lookahead, Vec::new()));
                let token_sym = SymbolId(failed.kind as u16);
                let (token_start, token_end) = (failed.start as usize, failed.end as usize);
                heads.extend(before);
                state.heads = heads;

                if mistake.is_none() {
                    let expected = self.expected_terminals(&mut state, token_start)?;
                    mistake = Some(GlrUnexpectedToken {
                        byte_start: token_start,
                        byte_end: token_end,
                        found: Some(token_sym),
                        found_is_eof: token_sym == self.tables.eof_symbol,
                        expected,
                    });
                }

                // Recovery can insert several terminals at EOF. Preserve the
                // first failing frontier, before any speculative insertion,
                // so a failed repair reports what the user needed next.
                if token_sym == self.tables.eof_symbol
                    && token_start == input.len()
                    && eof_expected.is_none()
                {
                    eof_expected = Some(self.expected_terminals(&mut state, token_start)?);
                }

                // At EOF there is nothing to skip. Otherwise retain the
                // pre-repair frontier until the lexer produces a real shift.
                if token_start < input.len() && checkpoint.is_none() {
                    checkpoint = Some(InsertionCheckpoint {
                        heads: state.heads.clone(),
                        mark: state.graph.mark(&state.nodes),
                        shared_links: state.shared_links,
                        repeats: state.repeats,
                        token_start,
                    });
                }
                if inserts_at_pos < Self::MAX_INSERTS_PER_POS
                    && self.try_insertion(&mut state, token_start)?
                {
                    // The missing terminal is anchored after any extras.
                    // A new mode must not re-lex before that boundary.
                    if token_start > pos {
                        zero_width_shifts = 0;
                    }
                    pos = token_start;
                    inserts_at_pos = inserts_at_pos.saturating_add(1);
                    continue;
                }

                // Skip a complete character so the next lexer call starts
                // at a UTF-8 boundary.
                if let Some(original) = checkpoint.take() {
                    original.restore(&mut state, &mut pos);
                    eof_expected = None;
                }
                if self.try_skip_character(&mut state, input, &mut pos)? {
                    inserts_at_pos = 0; // Reset counter after skip
                    zero_width_shifts = 0;
                    continue;
                }

                // If we can't recover, fail
                let expected = match eof_expected {
                    Some(expected) => expected,
                    None => self.expected_terminals(&mut state, token_start)?,
                };
                return Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                    byte_start: token_start,
                    byte_end: token_end,
                    found: Some(token_sym),
                    found_is_eof: token_sym == self.tables.eof_symbol,
                    expected,
                })));
            } else {
                // Track forks when we have multiple stacks from a single parent
                #[cfg(feature = "glr_telemetry")]
                if let Some(t) = self.telemetry
                    && next.len() > 1
                {
                    t.inc_fork_by((next.len() - 1) as u64);
                }
                // Commit the new frontier
                state.heads = next;
                state.shifted_tokens += 1;
                rejected = None;
                if state.heads.len() + waiting.len() > Self::MAX_ACTIVE_STACKS {
                    return Err(self.refuse_stacks(
                        pos,
                        Self::MAX_ACTIVE_STACKS,
                        "scanning a zero-width token",
                    ));
                }
                if token_end > pos && !waiting.is_empty() {
                    let heads = std::mem::take(&mut state.heads);
                    self.park(&mut state, &mut ahead, token_end, &heads)?;
                    // The others still have to read what the scanner skipped.
                    state.heads = waiting;
                    checkpoint = None;
                    inserts_at_pos = 0;
                    continue;
                }
                state.heads.append(&mut waiting);
                // Leave the shared scanner at a surviving frontier state,
                // not a rejected/dead branch's snapshot.
                if branch_capable
                    && let Some(ext) = external_scanner.as_deref_mut()
                    && let Some(s) = state.heads.iter().find_map(|head| head.snapshot.clone())
                {
                    let _ = ext.restore(&s);
                }
                checkpoint = None;
                // A scanner can answer each insertion with another empty token.
                if token_end > pos {
                    inserts_at_pos = 0;
                }
            }

            // Check for EOF acceptance
            if token_sym == self.tables.eof_symbol {
                break;
            }

            // A marker can change parser/scanner state without consuming a
            // character. Re-lex at the same byte and bound a stuck scanner.
            if token_end > pos {
                pos = token_end;
                zero_width_shifts = 0;
            } else {
                zero_width_shifts += 1;
                if zero_width_shifts > Self::MAX_ZERO_WIDTH_SHIFTS_PER_POS {
                    if let Some(mistake) = mistake {
                        return Err(GlrError::UnexpectedToken(Box::new(mistake)));
                    }
                    return Err(GlrError::Lex(format!(
                        "too many zero-width tokens at byte {pos}"
                    )));
                }
            }
        }

        self.complete_eof_phase(state).map_err(|mut error| {
            if let GlrError::UnexpectedToken(failure) = &mut error
                && failure.found_is_eof
                && let Some(expected) = eof_expected
            {
                failure.expected = expected;
            }
            error
        })
    }

    fn refuse_stacks(&mut self, checkpoint: usize, limit: usize, context: &str) -> GlrError {
        self.stack_limit = Some((checkpoint, limit));
        GlrError::Parse(format!(
            "parse aborted: active stack limit ({limit}) exceeded while {context}"
        ))
    }

    /// Links that one parse may retain after the tokens it has shifted.
    fn link_limit(&self, state: &GlrState) -> usize {
        let grown = state
            .shifted_tokens
            .saturating_mul(self.shared_links_per_token);
        self.shared_link_limit.max(grown).min(self.shared_link_cap)
    }

    /// Bound the links that make stacks share a head or a derivation.
    fn retain_links(
        &mut self,
        state: &mut GlrState,
        added: usize,
        checkpoint: usize,
        context: &str,
    ) -> Result<(), GlrError> {
        state.shared_links += added;
        let limit = self.link_limit(state);
        if state.shared_links > limit {
            return Err(self.refuse_stacks(checkpoint, limit, context));
        }
        Ok(())
    }

    /// Move one configuration of a ready head into the next set of heads.
    fn advance(
        &mut self,
        state: &mut GlrState,
        next: &mut Vec<Head>,
        mark: Mark,
        (head, arrival): (&Head, Arrival),
        checkpoint: usize,
        context: &str,
    ) -> Result<(), GlrError> {
        let joined = state
            .graph
            .arrive(next, mark, &mut state.nodes, head, arrival)?;
        if next.len() > Self::MAX_ACTIVE_STACKS {
            return Err(self.refuse_stacks(checkpoint, Self::MAX_ACTIVE_STACKS, context));
        }
        self.retain_links(state, joined, checkpoint, context)
    }

    /// Set stacks aside until the parser reaches `at`. Different tokens can
    /// lead stacks to one state there, and those join at once. So the limit
    /// counts each configuration of a position once.
    fn park(
        &mut self,
        state: &mut GlrState,
        ahead: &mut BTreeMap<usize, Parked>,
        at: usize,
        heads: &[Head],
    ) -> Result<(), GlrError> {
        if heads.is_empty() {
            return Ok(());
        }
        let parked = ahead.entry(at).or_insert_with(|| Parked {
            heads: Vec::new(),
            mark: state.graph.mark(&state.nodes),
        });
        for head in heads {
            let known = parked.heads.len();
            self.advance(
                state,
                &mut parked.heads,
                parked.mark,
                (head, Arrival::Unchanged),
                at,
                "joining stacks that read different tokens",
            )?;
            if parked.heads.len() > known {
                parked.mark = state.graph.mark(&state.nodes);
            }
        }
        Ok(())
    }

    /// Reduce on `symbol`, then shift or accept it on every head. Returns the
    /// heads after the token and whether any head could use it.
    fn process_token(
        &mut self,
        state: &mut GlrState,
        symbol: SymbolId,
        span: (usize, usize),
    ) -> Result<(Vec<Head>, bool), GlrError> {
        let heads = std::mem::take(&mut state.heads);
        let empty_at = state.symbols_end(span.0);
        let mut ready = self.reduce_heads(state, &heads, symbol, empty_at)?;
        let used = !ready.is_empty();
        if !state.skipped.is_empty() && self.any_symbol_shift(state, &ready, symbol)? {
            state.lay_skipped(&mut ready)?;
        }
        let mark = state.graph.mark(&state.nodes);
        let mut terminal = None;
        let mut next = Vec::with_capacity(ready.len());
        for head in ready {
            // The reduction closure has already followed the reductions.
            let top = state.graph.head_state(&head)?;
            let actions = self.tables.actions(top, symbol);
            #[cfg(feature = "perf_counters")]
            for action in actions {
                if matches!(action, Action::Fork(_)) {
                    perf::inc_forks(1);
                }
            }
            for action in leaf_actions(actions) {
                match *action {
                    Action::Shift(target) => {
                        #[cfg(feature = "perf_counters")]
                        perf::inc_shifts(1);
                        let arrival = if self.automatic_extra_shift(top, symbol, target) {
                            Arrival::Unchanged
                        } else {
                            let node = *terminal
                                .get_or_insert_with(|| state.nodes.push(symbol, span, None, []));
                            Arrival::Push(target, node)
                        };
                        self.advance(
                            state,
                            &mut next,
                            mark,
                            (&head, arrival),
                            span.1,
                            "shifting a token",
                        )?;
                    }
                    Action::Accept => {
                        state.accept(&head, self.tables, symbol)?;
                        break;
                    }
                    _ => {}
                }
            }
        }
        Ok((next, used))
    }

    /// Whether `symbol` becomes a grammar symbol on any of these stacks.
    fn any_symbol_shift(
        &self,
        state: &GlrState,
        heads: &[Head],
        symbol: SymbolId,
    ) -> Result<bool, GlrError> {
        for head in heads {
            let top = state.graph.head_state(head)?;
            if leaf_actions(self.tables.actions(top, symbol)).any(|action| {
                matches!(*action, Action::Shift(target)
                    if !self.automatic_extra_shift(top, symbol, target))
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Parse from a token stream.
    ///
    /// Filter whitespace and comments before parsing. A synthetic extra
    /// shift consumes no grammar slot. Required recursive shifts do.
    /// For Tree-sitter compatibility, use parse_streaming instead which handles per-position lexing.
    pub fn parse_tokens<I>(&mut self, tokens: I) -> Result<Forest, GlrError>
    where
        I: IntoIterator<
            Item = (
                u32, /* kind */
                u32, /* start */
                u32, /* end */
            ),
        >,
    {
        self.stack_limit = None;
        self.last_token_end = 0;
        // Initialize state with grammar from parse table
        // Use initial_state from ParseTable (default 0, Tree-sitter uses 1)
        let mut state = GlrState::new(self.tables, 0, 0, None);
        state.graph.stop = self.stop;

        // Keep the token until it shifts. A zero-width repair changes
        // the stack but consumes none of the supplied input.
        let mut tokens = tokens.into_iter().fuse();
        let mut pending = tokens.next();
        let mut insertions = 0;
        let mut initial_expected = None;
        while let Some((kind, start, end)) = pending {
            let lookahead = SymbolId(
                u16::try_from(kind)
                    .map_err(|_| GlrError::Lex(format!("terminal ID {kind} is out of range")))?,
            );
            if start > end || (start as usize) < self.last_token_end {
                return Err(GlrError::Lex(format!("invalid token range {start}..{end}")));
            }
            if lookahead == self.tables.eof_symbol && (start != end || tokens.next().is_some()) {
                return Err(GlrError::Lex(
                    "explicit EOF must be a final zero-width token".into(),
                ));
            }

            let before = state.heads.clone();
            let (next, _) =
                self.process_token(&mut state, lookahead, (start as usize, end as usize))?;

            // Collect every accepting branch, including nested forks, before
            // returning a forest for an explicitly supplied EOF.
            state.check_accepts()?;
            if !state.roots.is_empty() {
                return state.into_accepted_forest(self.tables);
            }
            if next.is_empty() {
                // Restore previous stacks for recovery
                state.heads = before;

                // In a supplied stream, reject a wrong first token. After
                // a viable prefix, try a bounded repair without losing the
                // token or the expectations from the original frontier.
                if initial_expected.is_none() {
                    initial_expected = Some(self.expected_terminals(&mut state, start as usize)?);
                }
                let mut started = false;
                for head in &state.heads {
                    started |= !state.graph.is_empty(head)?;
                }
                if (lookahead == self.tables.eof_symbol || started)
                    && insertions < Self::MAX_INSERTS_PER_POS
                    && self.try_insertion(&mut state, start as usize)?
                {
                    insertions += 1;
                    continue;
                }

                // If insertion didn't help, fail
                return Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                    byte_start: start as usize,
                    byte_end: end as usize,
                    found: Some(lookahead),
                    found_is_eof: lookahead == self.tables.eof_symbol,
                    expected: initial_expected.unwrap_or_default(),
                })));
            } else {
                state.heads = next;
                state.shifted_tokens += 1;
                self.last_token_end = end as usize;
                pending = tokens.next();
                insertions = 0;
                initial_expected = None;
            }
        }

        self.complete_eof_phase(state)
    }

    /// Finish an implicit EOF with the same reduction and acceptance
    /// rules as an explicit token. A start reduction is not an Accept.
    fn complete_eof_phase(&mut self, mut state: GlrState) -> Result<Forest, GlrError> {
        let eof = self.tables.eof();
        let eof_byte = if state.source_len == 0 {
            // Token-stream parses carry no source text in the forest.
            self.last_token_end
        } else {
            state.source_len
        };
        let heads = state.heads.clone();
        for head in self.reduce_heads(&mut state, &heads, eof, eof_byte)? {
            let actions = self.tables.actions(state.graph.head_state(&head)?, eof);
            if leaf_actions(actions).any(|action| matches!(action, Action::Accept)) {
                state.accept(&head, self.tables, eof)?;
            }
        }
        state.check_accepts()?;
        if !state.roots.is_empty() {
            return state.into_accepted_forest(self.tables);
        }
        let expected = self.expected_terminals(&mut state, eof_byte)?;
        Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
            byte_start: eof_byte,
            byte_end: eof_byte,
            found: Some(eof),
            found_is_eof: true,
            expected,
        })))
    }

    /// Follow every reduction on one lookahead and return the heads that can
    /// then shift or accept it.
    ///
    /// When a state can both shift and reduce, its head stays ready while the
    /// reduction adds others, so a shift/reduce ambiguity survives.
    fn reduce_heads(
        &mut self,
        state: &mut GlrState,
        heads: &[Head],
        lookahead: SymbolId,
        lookahead_start: usize,
    ) -> Result<Vec<Head>, GlrError> {
        const CONTEXT: &str = "expanding reduction branches";
        enum Work {
            /// Follow all paths from a vertex.
            Vertex(usize, usize),
            /// Follow the paths that a later link added.
            Link(usize, usize, usize),
        }

        let link_limit = self.link_limit(state);
        let mut ready = Vec::new();
        let mut closure = state.graph.begin_closure(&state.nodes);
        let mut work = VecDeque::new();
        // Vertices whose links at the time have all been followed.
        let mut followed: Vec<(usize, usize)> = Vec::new();
        // Vertices added here that are waiting in the queue or ready. One that
        // only reduced is finished, so a long unit chain is one live stack.
        let mut live = 0;
        // Of several actions, Tree-sitter follows the last one with the token at
        // hand. The other reductions make new stacks, which read on their own.
        // In a state that takes other tokens, a scanner can give them another.
        let mut modes: FxHashMap<(usize, usize), crate::LexMode> = FxHashMap::default();
        let mut again: Vec<(usize, usize)> = Vec::new();
        for (at, head) in heads.iter().enumerate() {
            // A stack that reads again goes back to the state before the scan.
            let before = self.rereading.as_ref();
            let before = before.and_then(|known| known.before.get(at)?.as_ref());
            let snapshot = closure.snapshot_index(&head.snapshot, before);
            if self.rereading.is_some() {
                let mode = self.tables.lex_mode(state.graph.head_state(head)?);
                modes.insert((head.vertex(), snapshot), mode);
            }
            work.push_back(Work::Vertex(head.vertex(), snapshot));
        }

        while let Some(item) = work.pop_front() {
            self.check_stop()?;
            let (sources, required): (SmallVec<[(usize, usize); 1]>, _) = match item {
                Work::Vertex(vertex, snapshot) => {
                    let added = vertex >= closure.first_vertex();
                    let actions = self.tables.actions(state.graph.state(vertex)?, lookahead);
                    if leaf_actions(actions)
                        .any(|action| matches!(action, Action::Shift(_) | Action::Accept))
                    {
                        ready.push(Head::new(vertex, closure.snapshot(snapshot)));
                    } else {
                        live -= usize::from(added);
                    }
                    followed.push((vertex, snapshot));
                    (smallvec::smallvec![(vertex, snapshot)], None)
                }
                Work::Link(vertex, link, snapshot) => {
                    let sources = if closure.is_nested() {
                        SmallVec::from_slice(&followed)
                    } else {
                        smallvec::smallvec![(vertex, snapshot)]
                    };
                    (sources, Some((vertex, link)))
                }
            };
            // Find every path before adding links. A link added below has its
            // own work item, so following it here would repeat a parse.
            let mut results = 0;
            let mut reductions: SmallVec<[_; 2]> = SmallVec::new();
            for (source, snapshot) in sources {
                let top = state.graph.state(source)?;
                let mut rules: SmallVec<[RuleId; 2]> = SmallVec::new();
                let actions = self.tables.actions(top, lookahead);
                let shifts = leaf_actions(actions).any(|action| matches!(action, Action::Shift(_)));
                for rule in reduce_actions_for(actions) {
                    // Repeating a rule in one cell cannot add a parse.
                    if !rules.contains(&rule) {
                        rules.push(rule);
                    }
                }
                let last = rules.last().copied().filter(|_| !shifts);
                for rule in rules {
                    let Some((lhs, rhs_len)) = self.tables.try_rule(rule) else {
                        return Err(GlrError::Parse(format!(
                            "unknown rule {} referenced by parse table action",
                            rule.0
                        )));
                    };
                    // Bound the search on its own. Only what a path adds is
                    // retained, and some paths repeat a known derivation.
                    let allowance = link_limit.saturating_add(1).saturating_sub(results);
                    let paths = state
                        .graph
                        .paths(&closure, source, usize::from(rhs_len), required, allowance)
                        .map_err(|error| match error {
                            PathError::Graph(error) => error,
                            PathError::Underflow { available } => {
                                graph::underflow(rule, usize::from(rhs_len), available)
                            }
                            PathError::TooMany => {
                                self.refuse_stacks(lookahead_start, link_limit, CONTEXT)
                            }
                        })?;
                    results += paths.len();
                    let read = modes.get(&(source, snapshot)).copied();
                    reductions.push((rule, lhs, (snapshot, read), paths, last == Some(rule)));
                }
            }
            // With nothing else live, one result replaces the only parse. It
            // shortens that stack or follows a unit rule, so neither a long
            // unwind nor a long unit chain counts as ambiguity.
            let alone = work.is_empty() && ready.is_empty() && results == 1;
            for (rule, lhs, (snapshot, read), paths, last) in reductions {
                for (at, path) in paths.into_iter().enumerate() {
                    self.check_stop()?;
                    #[cfg(feature = "perf_counters")]
                    perf::inc_reductions(1);
                    #[cfg(feature = "glr_telemetry")]
                    if let Some(t) = self.telemetry {
                        t.inc_reduce();
                    }
                    let below = state.graph.state(path.to)?;
                    let Some(target) = self.tables.goto(below, lhs) else {
                        return Err(GlrError::Parse(format!(
                            "missing goto: no transition from state {} on symbol {}",
                            below.0, lhs.0
                        )));
                    };
                    // An empty production sits at the lookahead. Any
                    // other span comes from the first and last child.
                    let edge = |id: Option<&NodeId>| match id {
                        None => Ok((lookahead_start, lookahead_start)),
                        Some(id) => state
                            .nodes
                            .span(*id)
                            .ok_or_else(|| GlrError::Parse(format!("missing forest node {id}"))),
                    };
                    let span = (
                        edge(path.children.first())?.0,
                        edge(path.children.last())?.1,
                    );
                    match state.graph.reduce(
                        &mut closure,
                        &mut state.nodes,
                        (path.to, target, snapshot),
                        (rule, lhs),
                        span,
                        path.children,
                    )? {
                        Reduced::NewVertex(vertex) => {
                            live += 1;
                            if live > Self::MAX_ACTIVE_STACKS {
                                return Err(self.refuse_stacks(
                                    lookahead_start,
                                    Self::MAX_ACTIVE_STACKS,
                                    CONTEXT,
                                ));
                            }
                            let mode = self.tables.lex_mode(target);
                            let same = last && at == 0 || mode.external_lex_state == 0;
                            // A keyword that means nothing here is a word.
                            let useless = self.tables.actions(target, lookahead).is_empty();
                            if read.is_some_and(|read| (!same || useless) && read != mode) {
                                again.push((vertex, snapshot));
                            } else {
                                modes.extend(read.map(|read| ((vertex, snapshot), read)));
                                work.push_back(Work::Vertex(vertex, snapshot));
                            }
                        }
                        Reduced::NewLink(vertex, link) => {
                            if !alone {
                                self.retain_links(state, 1, lookahead_start, CONTEXT)?;
                            }
                            // A vertex still in the queue will follow
                            // this link with its others.
                            if again.contains(&(vertex, snapshot)) {
                                continue;
                            }
                            if closure.is_nested() || followed.contains(&(vertex, snapshot)) {
                                work.push_back(Work::Link(vertex, link, snapshot));
                            }
                        }
                        Reduced::SameStacks => {
                            self.retain_links(state, 1, lookahead_start, CONTEXT)?;
                        }
                        Reduced::Repeat => {
                            state.repeats += 1;
                            if state.repeats > link_limit {
                                return Err(self.refuse_stacks(
                                    lookahead_start,
                                    link_limit,
                                    CONTEXT,
                                ));
                            }
                        }
                    }
                }
            }
        }
        if let Some(rereading) = &mut self.rereading {
            let heads = again.into_iter();
            let heads = heads.map(|(at, snapshot)| Head::new(at, closure.before(snapshot)));
            rereading.heads.extend(heads);
        }
        Ok(ready)
    }

    /// Recovery beam width.
    ///
    /// Every live stack has seen the same insertions and skips, so they all
    /// share one recovery cost and the driver never needs to prune by it.
    pub const RECOVERY_BEAM: u32 = 3;

    /// Try one zero-width shift per viable insertion. A candidate can be
    /// lookahead for several reductions before any state can shift it.
    /// These reductions must see the original stack, including its last
    /// real token. The next driver iteration re-lexes the real lookahead.
    fn try_insertion(&mut self, state: &mut GlrState, pos: usize) -> Result<bool, GlrError> {
        const CONTEXT: &str = "inserting a missing token";
        let heads = std::mem::take(&mut state.heads);
        let mut candidates = std::collections::BTreeMap::<SymbolId, Vec<Head>>::new();
        for head in &heads {
            let top = state.graph.head_state(head)?;
            for symbol in self.expected_terminals_for_tops(&[top]) {
                if symbol != self.tables.eof_symbol {
                    candidates.entry(symbol).or_default().push(head.clone());
                }
            }
        }
        let mark = state.graph.mark(&state.nodes);
        let mut next = Vec::new();
        for (symbol, viable) in candidates {
            let mut missing = None;
            for head in self.reduce_heads(state, &viable, symbol, pos)? {
                for action in
                    leaf_actions(self.tables.actions(state.graph.head_state(&head)?, symbol))
                {
                    let Action::Shift(target) = action else {
                        continue;
                    };
                    let node =
                        *missing.get_or_insert_with(|| state.nodes.push_missing(symbol, pos));
                    self.advance(
                        state,
                        &mut next,
                        mark,
                        (&head, Arrival::Push(*target, node)),
                        pos,
                        CONTEXT,
                    )?;
                }
            }
        }
        if next.is_empty() {
            state.heads = heads;
            return Ok(false);
        }
        state.tried_insertions = true;
        state.heads = next;
        Ok(true)
    }

    /// If insertion cannot help, consume one character into an ERROR chunk.
    fn try_skip_character(
        &self,
        state: &mut GlrState,
        input: &str,
        pos: &mut usize,
    ) -> Result<bool, GlrError> {
        if let Some(ch) = input.get(*pos..).and_then(|s| s.chars().next()) {
            let start = *pos;
            *pos += ch.len_utf8();

            // Share the forest's ID sequence with shifts and reductions.
            let node_id = state.nodes.push_skipped((start, *pos));

            for head in &mut state.heads {
                state.graph.skip(head, node_id)?;
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// The forest of one finished tree. Children come before their node, and the
    /// root comes last.
    #[doc(hidden)]
    pub fn forest_of(&self, tree: Vec<FinishedNode>) -> Option<Forest> {
        let mut nodes = Nodes::with_capacity(tree.len());
        for (symbol, span, rule, children) in tree {
            if children.iter().any(|&child| child >= nodes.next_id()) {
                return None;
            }
            nodes.push(symbol, span, rule, children);
        }
        let root = nodes.next_id().checked_sub(1)?;
        finish_forest(nodes, vec![root], self.tables).ok()
    }

    /// Convert internal parse forest to public Forest
    pub(crate) fn wrap_forest(mut forest: ParseForest) -> Forest {
        // Deterministic root selection: prefer largest span, then earliest start position
        forest.roots.sort_by_key(|n| {
            (
                std::cmp::Reverse(n.span.1.saturating_sub(n.span.0)), // Largest span first
                n.span.0, // Then earliest start position
            )
        });
        // Remove duplicate roots by ID
        forest.roots.dedup_by_key(|n| n.id);

        #[cfg(any(test, feature = "test-api", feature = "test_helpers"))]
        let error_stats = forest.debug_error_stats();

        let view = Box::new(ParseForestView::new(forest));
        Forest {
            view,
            columns: None,
            #[cfg(any(test, feature = "test-api", feature = "test_helpers"))]
            test_hooks: Some(crate::forest_view::ForestTestHooks { error_stats }),
        }
    }
}

/// What a view reports about one forest node.
struct NodeView {
    kind: u32,
    span: Span,
    error_meta: crate::parse_forest::ErrorMeta,
    /// Range of the first derivation in [`ParseForestView::children`].
    children: std::ops::Range<usize>,
}

/// Holds only what the view reports. An ambiguous forest can have a node for
/// most pairs of input positions, so it does not keep the driver's nodes.
struct ParseForestView {
    roots: Vec<u32>,
    nodes: FxHashMap<u32, NodeView>,
    /// First derivation of every node, one after another.
    children: Vec<u32>,
}

impl ParseForestView {
    fn new(forest: ParseForest) -> Self {
        let roots = forest.roots.iter().map(|node| node.id as u32).collect();
        let mut nodes = FxHashMap::default();
        nodes.reserve(forest.nodes.len());
        let mut children = Vec::new();
        for (id, node) in forest.nodes {
            let from = children.len();
            if let Some(best) = node.alternatives.first() {
                children.extend(best.children.iter().map(|&child| child as u32));
            }
            let (start, end) = u32_span(node.span.0, node.span.1);
            nodes.insert(
                id as u32,
                NodeView {
                    kind: u32::from(node.symbol.0),
                    span: Span { start, end },
                    error_meta: node.error_meta,
                    children: from..children.len(),
                },
            );
        }
        Self {
            roots,
            nodes,
            children,
        }
    }
}

impl crate::forest_view::sealed::Sealed for ParseForestView {}

impl ForestView for ParseForestView {
    fn roots(&self) -> &[u32] {
        &self.roots
    }

    fn kind(&self, id: u32) -> u32 {
        self.nodes.get(&id).map_or(0, |node| node.kind)
    }

    fn span(&self, id: u32) -> Span {
        self.nodes
            .get(&id)
            .map_or(Span { start: 0, end: 0 }, |node| node.span)
    }

    fn best_children(&self, id: u32) -> &[u32] {
        self.nodes
            .get(&id)
            .and_then(|node| self.children.get(node.children.clone()))
            .unwrap_or(&[])
    }

    fn error_meta(&self, id: u32) -> crate::parse_forest::ErrorMeta {
        self.nodes
            .get(&id)
            .map(|node| node.error_meta)
            .unwrap_or_default()
    }
}
