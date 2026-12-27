//! Public driver that runs the GLR engine and returns a trait-object forest.

use crate::forest_view::{Forest, ForestView, Span};
use crate::lexical_commitment::{CandidateOrigin, TokenCandidate, select_global_lexical_candidate};
use crate::parse_forest::{ERROR_SYMBOL, ForestAlternative, ForestNode, ParseForest};
use crate::{Action, ParseTable, RuleId, StateId, SymbolId};
use smallvec::SmallVec;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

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
    stack_limit_byte: Option<usize>,
    /// Telemetry instance for performance monitoring
    #[cfg(feature = "glr_telemetry")]
    telemetry: Option<&'t Telemetry>,
}

/// A GLR parse stack
#[derive(Debug, Clone, Default)]
struct ParseStack {
    states: Vec<StateId>,
    nodes: Vec<usize>, // Node IDs in the forest
    pos: usize,        // Current byte position (end of last consumed token)
    /// Total recovery cost accumulated on this path.
    error_cost: u32,
    /// Per-branch external scanner snapshot (#931); cloned on fork.
    scanner_snapshot: Option<ExternalScannerSnapshot>,
}

impl ParseStack {
    /// Get the top state from the stack, returning an error if empty.
    fn top_state(&self) -> Result<StateId, GlrError> {
        self.states
            .last()
            .copied()
            .ok_or_else(|| GlrError::Parse("Empty parse stack: no state available".to_string()))
    }
}

/// Reduction history of a single branch on one fixed lookahead. Every reduce
/// allocates a new forest node, so node identity cannot detect a stalled path.
#[derive(Clone, Default)]
struct ReductionPath {
    visits: SmallVec<[(usize, StateId); 4]>,
}

impl ReductionPath {
    fn observe(&mut self, stack: &ParseStack, lookahead: SymbolId) -> Result<(), GlrError> {
        let top = stack.top_state()?;
        let depth = stack.states.len() - 1;
        while self.visits.last().is_some_and(|&(d, _)| d > depth) {
            self.visits.pop();
        }

        // At equal depth the prefix below the top has not changed since
        // these visits. Returning to the same top repeats the whole LR stack.
        let repeated = self
            .visits
            .iter()
            .rev()
            .take_while(|&&(d, _)| d == depth)
            .any(|&(_, state)| state == top);
        // Every surviving frame from the shallowest visit up was itself
        // the top on this path. If the current top repeats one, the intervening
        // reductions can replay indefinitely without inspecting its predecessor.
        // Check the live frames only: a unary reduction can replace a frame.
        let growing = self
            .visits
            .first()
            .is_some_and(|&(base, _)| stack.states[base..depth].contains(&top));
        if repeated || growing {
            return Err(GlrError::Parse(format!(
                "parse aborted: reduction cycle in state {} on lookahead {} at byte {}",
                top.0, lookahead.0, stack.pos
            )));
        }
        self.visits.push((depth, top));
        Ok(())
    }
}

/// GLR parser state
struct GlrState {
    stacks: Vec<ParseStack>,
    forest: ParseForest,
    // Indexed by forest node ID. Terminals (including skipped chunks)
    // occupy no entry until the next reduction fills the gap.
    reductions: Vec<Option<RuleId>>,
    tried_insertions: bool,
    // One branch can reach EOF with an incomplete stack while its sibling
    // reduces the entire input. Keep the first rejection until all branches
    // at that lookahead have had a chance to supply a complete root.
    rejected_accept: Option<String>,
}

impl GlrState {
    /// An accept action must consume a complete start tree. A top node
    /// alone can hide a discarded prefix, and a non-EOF accept can drop
    /// the entire remaining suffix. Reject malformed table/stack pairs
    /// equally in debug and optimized builds.
    fn accept(
        &mut self,
        stack: &ParseStack,
        tables: &ParseTable,
        lookahead: SymbolId,
    ) -> Result<(), GlrError> {
        if lookahead != tables.eof_symbol {
            return Err(GlrError::Parse("accept action before EOF".into()));
        }
        let [root_id] = stack.nodes.as_slice() else {
            self.rejected_accept.get_or_insert_with(|| {
                format!(
                    "accepting stack has {} nodes instead of one start tree",
                    stack.nodes.len()
                )
            });
            return Ok(());
        };
        let root =
            self.forest.nodes.get(root_id).ok_or_else(|| {
                GlrError::Parse("accepting stack references an absent root".into())
            })?;
        if root.symbol != tables.start_symbol() {
            self.rejected_accept.get_or_insert_with(|| {
                format!(
                    "accepted symbol {:?} does not match start {:?}",
                    root.symbol,
                    tables.start_symbol()
                )
            });
            return Ok(());
        }
        self.forest.roots.push(root.clone());
        Ok(())
    }

    /// An invalid Accept alone cannot trigger recovery or produce a prefix.
    fn check_accepts(&mut self) -> Result<(), GlrError> {
        if self.forest.roots.is_empty()
            && let Some(reason) = self.rejected_accept.take()
        {
            return Err(GlrError::Parse(reason));
        }
        Ok(())
    }

    /// Remove unreachable repairs and reductions from rejected branches.
    fn into_accepted_forest(mut self, tables: &ParseTable) -> Forest {
        if self.tried_insertions || self.rejected_accept.is_some() {
            // The driver allocates dense IDs. Walk every alternative of every
            // root iteratively, visiting shared prefixes only once.
            let mut reachable = vec![false; self.forest.next_node_id];
            let mut pending: Vec<_> = self.forest.roots.iter().map(|node| node.id).collect();
            while let Some(id) = pending.pop() {
                if reachable[id] {
                    continue;
                }
                reachable[id] = true;
                for alternative in &self.forest.nodes[&id].alternatives {
                    pending.extend(&alternative.children);
                }
            }
            self.forest.nodes.retain(|&id, _| reachable[id]);
            for (rule, keep) in self.reductions.iter_mut().zip(reachable) {
                if !keep {
                    *rule = None;
                }
            }
        }
        let mut forest = Driver::wrap_forest(self.forest);
        forest.reductions = self.reductions;
        forest.columns = Some(
            tables
                .symbol_to_index
                .iter()
                .filter_map(|(&symbol, &column)| {
                    (usize::from(symbol.0) != column).then_some((symbol, column))
                })
                .collect(),
        );
        forest
    }
}

/// Insertion is speculative until the real lookahead shifts. A retry
/// may use a different lexical mode or an external scanner snapshot.
struct InsertionCheckpoint {
    stacks: Vec<ParseStack>,
    next_node_id: usize,
    token_start: usize,
}

impl InsertionCheckpoint {
    fn restore(self, state: &mut GlrState, pos: &mut usize) {
        state.stacks = self.stacks;
        // Forest IDs are allocated monotonically. Forget failed repairs,
        // including their costs, without scanning the entire prefix.
        for id in self.next_node_id..state.forest.next_node_id {
            state.forest.nodes.remove(&id);
        }
        state.reductions.truncate(self.next_node_id);
        state.forest.next_node_id = self.next_node_id;
        *pos = self.token_start;
    }
}

impl<'t> Driver<'t> {
    /// Maximum insertions allowed at a single position before forcing skip
    const MAX_INSERTS_PER_POS: u32 = 3;
    /// Bound a scanner that repeatedly emits a marker without advancing.
    const MAX_ZERO_WIDTH_SHIFTS_PER_POS: usize = 1024;
    /// Hard cap on the number of active stacks to prevent exponential GLR blow-ups.
    pub const MAX_ACTIVE_STACKS: usize = 1024;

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
            stack_limit_byte: None,
            #[cfg(feature = "glr_telemetry")]
            telemetry: None,
        }
    }

    /// Return `(byte_checkpoint, limit)` when the last parse refused an
    /// additional active stack. The checkpoint is the candidate stack's
    /// input cursor. It does not identify an offending input token.
    ///
    /// Every streaming or token parse clears this fact before it starts.
    /// The returned error remains [`GlrError::Parse`] for existing callers.
    #[must_use]
    pub fn active_stack_limit_failure(&self) -> Option<(usize, usize)> {
        self.stack_limit_byte
            .map(|byte| (byte, Self::MAX_ACTIVE_STACKS))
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
        let mut expected = Vec::new();
        // Symbol ids can be sparse in hand-built tables, so visit the
        // mapped symbols rather than assuming dense `0..symbol_count`.
        let mut symbols: Vec<SymbolId> = self.tables.symbol_to_index.keys().copied().collect();
        symbols.sort_unstable();
        for sym in symbols {
            if sym == ERROR_SYMBOL || self.tables.nonterminal_to_index.contains_key(&sym) {
                continue;
            }
            let actionable = tops.iter().any(|top| {
                self.tables
                    .actions(*top, sym)
                    .iter()
                    .any(|action| self.expects_lookahead(*top, sym, action))
            });
            if actionable {
                expected.push(sym);
            }
        }
        expected
    }

    /// Stack-top states for structured failure reporting.
    fn stack_tops(stacks: &[ParseStack]) -> Vec<StateId> {
        stacks
            .iter()
            .filter_map(|stk| stk.top_state().ok())
            .collect()
    }

    /// Set telemetry instance for performance monitoring
    #[cfg(feature = "glr_telemetry")]
    pub fn with_telemetry(mut self, telemetry: &'t Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Build union of valid external symbols across all active stacks
    fn union_valid_external_symbols(&self, stacks: &[ParseStack]) -> Result<Vec<bool>, GlrError> {
        let mut mask = vec![false; self.tables.external_token_count];
        for top in Self::stack_tops(stacks) {
            for (slot, valid) in mask.iter_mut().zip(self.valid_external_for_top(top)) {
                *slot |= valid;
            }
        }
        Ok(mask)
    }

    /// Parse input with Tree-sitter compatible streaming lexer.
    ///
    /// This implements the full GLR-aware lexing algorithm:
    /// - Lexes at each position based on active stack states
    /// - Handles multiple lex modes when stacks diverge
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

    /// Scan for one stack, starting from its own scanner state. Returns the
    /// token and the state that a stack shifting it must keep.
    fn scan_branch(
        &self,
        scanner: &mut dyn BranchExternalScanner,
        stack: &ParseStack,
        top: StateId,
        mode: crate::LexMode,
        input: &str,
        pos: usize,
    ) -> Option<(crate::ts_lexer::NextToken, ExternalScannerSnapshot)> {
        if mode.external_lex_state == 0 {
            return None;
        }
        let valid = self.valid_external_for_top(top);
        if !valid.contains(&true) || !scanner.restore(stack.scanner_snapshot.as_ref()?) {
            return None;
        }
        let token = scanner.scan(input, pos, &valid, mode)?;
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
        self.stack_limit_byte = None;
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
        let mut state = GlrState {
            reductions: Vec::new(),
            tried_insertions: false,
            rejected_accept: None,
            stacks: vec![ParseStack {
                states: vec![self.tables.initial_state],
                nodes: vec![],
                pos: 0,
                error_cost: 0,
                scanner_snapshot: initial_snapshot.clone(),
            }],
            forest: ParseForest {
                roots: vec![],
                nodes: HashMap::with_capacity(estimated_nodes),
                grammar: self.tables.grammar().clone(),
                source: input.to_string(),
                next_node_id: 0,
            },
        };

        let mut pos = 0usize;
        let mut inserts_at_pos: u32 = 0;
        let mut zero_width_shifts = 0;
        let mut eof_expected = None;
        let mut checkpoint: Option<InsertionCheckpoint> = None;
        // Stacks at other positions. An empty token after padding moves only
        // the stacks that take it. The stacks furthest behind always go next.
        let mut ahead: Vec<(usize, ParseStack)> = Vec::new();

        // Main parse loop - lex at each position based on active stacks
        while pos <= input.len() && !(state.stacks.is_empty() && ahead.is_empty()) {
            if let Some(first) = ahead.iter().map(|(at, _)| *at).min()
                && (first <= pos || state.stacks.is_empty())
            {
                if first != pos {
                    ahead.extend(state.stacks.drain(..).map(|stack| (pos, stack)));
                    pos = first;
                    zero_width_shifts = 0;
                    inserts_at_pos = 0;
                }
                let (here, later): (Vec<_>, Vec<_>) =
                    ahead.into_iter().partition(|(at, _)| *at == pos);
                state
                    .stacks
                    .extend(here.into_iter().map(|(_, stack)| stack));
                ahead = later;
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
            let lookahead = if pos >= input.len() && !branch_capable {
                eof
            } else {
                // Gather distinct lex modes from all active stacks
                // Use SmallVec since there are typically only 1-2 distinct modes
                let mut modes: SmallVec<[crate::LexMode; 2]> = SmallVec::new();
                for stk in &state.stacks {
                    let top = stk.top_state()?;
                    let mode = self.tables.lex_mode(top);
                    if !modes.contains(&mode) {
                        modes.push(mode);
                    }
                }

                // Collect candidate tokens from all modes
                let mut candidates = Vec::new();

                let mut zero_width = None;
                if branch_capable {
                    // Per-branch scan (#931): restore each stack's snapshot,
                    // scan, capture post state for that stack only.
                    let mut internal: SmallVec<[crate::LexMode; 2]> = SmallVec::new();
                    for (idx, stk) in state.stacks.iter().enumerate() {
                        let top = stk.top_state()?;
                        let mode = self.tables.lex_mode(top);
                        if let Some(ext) = external_scanner.as_deref_mut()
                            && let Some((token, post)) =
                                self.scan_branch(ext, stk, top, mode, input, pos)
                        {
                            branch_posts.insert(idx, (token, post));
                            if token.start as usize >= pos && token.start == token.end {
                                zero_width.get_or_insert(token);
                            }
                            if !candidates.contains(&(token, true)) {
                                candidates.push((token, true));
                            }
                            continue;
                        }
                        // Stacks in one mode get the same internal token.
                        if internal.contains(&mode) {
                            continue;
                        }
                        internal.push(mode);
                        let token = if pos >= input.len() {
                            Some(eof)
                        } else {
                            internal_lexer(input, pos, mode)
                        };
                        if let Some(token) = token
                            && !candidates.contains(&(token, false))
                        {
                            candidates.push((token, false));
                        }
                    }
                }
                for mode in if branch_capable {
                    SmallVec::new()
                } else {
                    modes
                } {
                    // Try internal lexer (it handles extras/whitespace internally via advance)
                    if let Some(token) = internal_lexer(input, pos, mode) {
                        candidates.push((token, false)); // false = internal
                    }

                    // Try external scanner if applicable
                    if mode.external_lex_state != 0
                        && let Some(ref mut ext) = external_scanner
                    {
                        // Build union of valid external symbols across all stacks
                        let valid_ext = self.union_valid_external_symbols(&state.stacks)?;

                        // Only call external scanner if at least one symbol is valid
                        if valid_ext.iter().any(|&b| b)
                            && let Some(token) = ext.scan(input, pos, &valid_ext, mode)
                        {
                            candidates.push((token, true)); // true = external
                        }
                    }
                }

                // Choose best candidate using the documented global lexical commitment policy (#928)
                if candidates.is_empty() {
                    if !ahead.is_empty() {
                        // These stacks fail while others can still continue.
                        state.stacks.clear();
                        continue;
                    }
                    if let Some(original) = checkpoint.take() {
                        original.restore(&mut state, &mut pos);
                        if self.try_skip_character(&mut state, input, &mut pos) {
                            inserts_at_pos = 0;
                            zero_width_shifts = 0;
                            continue;
                        }
                    }
                    // No token can be lexed at this position in any
                    // surviving stack's lex mode: this is an
                    // unexpected-token failure at `pos`, and the stack
                    // tops' ACTION rows name the expected terminals.
                    let tops = Self::stack_tops(&state.stacks);
                    return Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                        byte_start: pos,
                        byte_end: pos,
                        found: None,
                        found_is_eof: pos >= input.len(),
                        expected: self.expected_terminals_for_tops(&tops),
                    })));
                }

                if let Some(token) = zero_width {
                    let stacks = std::mem::take(&mut state.stacks);
                    let posts = std::mem::take(&mut branch_posts);
                    for (idx, stk) in stacks.into_iter().enumerate() {
                        match posts.get(&idx) {
                            Some((scanned, post)) if *scanned == token => {
                                branch_posts.insert(state.stacks.len(), (token, post.clone()));
                                state.stacks.push(stk);
                            }
                            _ => waiting.push(stk),
                        }
                    }
                    candidates = vec![(token, true)];
                }

                let stack_tops: Vec<StateId> = state
                    .stacks
                    .iter()
                    .filter_map(|stk| stk.top_state().ok())
                    .collect();
                let token_candidates: Vec<TokenCandidate> = candidates
                    .iter()
                    .map(|(token, is_external)| TokenCandidate {
                        token: *token,
                        origin: if *is_external {
                            CandidateOrigin::External
                        } else {
                            CandidateOrigin::Internal
                        },
                    })
                    .collect();

                select_global_lexical_candidate(self.tables, &token_candidates, &stack_tops)?.token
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
                    state.stacks.append(&mut waiting);
                    continue;
                }
            }

            // Beside a branch scanner, the lexer returns extras one by one
            // so that every stack can scan again after each of them.
            if branch_capable && token_end > pos && self.declared_extra(token_sym) {
                let tops = Self::stack_tops(&state.stacks);
                let passes = |&top: &StateId| {
                    leaf_actions(self.tables.actions(top, token_sym)).any(|action| {
                        matches!(*action, Action::Shift(to)
                            if self.automatic_extra_shift(top, token_sym, to))
                    })
                };
                if branch_posts.values().all(|(token, _)| *token != lookahead)
                    && tops.iter().all(passes)
                {
                    pos = token_end;
                    zero_width_shifts = 0;
                    continue;
                }
            }

            // Save pre-scan snapshots so a token no stack shifts (recovery
            // re-lexes at this position) does not commit scanner advance.
            let pre_commit_snapshots: Vec<Option<ExternalScannerSnapshot>> = if branch_capable {
                state
                    .stacks
                    .iter()
                    .map(|stk| stk.scanner_snapshot.clone())
                    .collect()
            } else {
                Vec::new()
            };
            // Commit post-scan snapshot only to branches whose scan produced
            // the committed token; rejected branches drop theirs (#931).
            if branch_capable {
                for (idx, stk) in state.stacks.iter_mut().enumerate() {
                    if let Some((tok, post)) = branch_posts.get(&idx)
                        && *tok == lookahead
                    {
                        stk.scanner_snapshot = Some(post.clone());
                    }
                }
                if let Some(ext) = external_scanner.as_deref_mut() {
                    // Leave shared scanner at a committed branch state if any.
                    if let Some(s) = state.stacks.iter().find_map(|s| s.scanner_snapshot.clone()) {
                        let _ = ext.restore(&s);
                    }
                }
            }
            // Process all stacks with this token
            let prev_stacks = std::mem::take(&mut state.stacks); // Take ownership to avoid clone
            // state.stacks is now empty, ready for filling with new_stacks
            let mut new_stacks = Vec::new();
            let mut has_any_real_action = false;

            let phase2_stacks = self.prepare_token_action_stacks(
                &mut state,
                prev_stacks.clone(),
                token_sym,
                token_start,
            )?;

            for stk in phase2_stacks {
                // The reduction closure has already forked the reduced
                // branches. Reapplying reductions here would duplicate them.
                let actions = self.tables.actions(stk.top_state()?, token_sym);
                #[cfg(feature = "perf_counters")]
                for action in actions {
                    if matches!(action, Action::Fork(_)) {
                        perf::inc_forks(1);
                    }
                }
                for action in leaf_actions(actions) {
                    if matches!(action, Action::Shift(_) | Action::Accept) {
                        has_any_real_action = true;
                    }
                    match *action {
                        Action::Shift(ns) => {
                            #[cfg(feature = "perf_counters")]
                            perf::inc_shifts(1);
                            let s2 = self.shift_token(
                                &mut state,
                                &stk,
                                ns,
                                token_sym,
                                (token_start, token_end),
                            )?;
                            self.push_limited_stack(&mut new_stacks, s2, "shifting a token")?;
                        }
                        Action::Accept => {
                            state.accept(&stk, self.tables, token_sym)?;
                            break;
                        }
                        _ => {}
                    }
                }
            }

            state.check_accepts()?;
            // If no stack had any real action, try recovery
            if !has_any_real_action && !waiting.is_empty() {
                // These stacks fail while others can still continue.
                state.stacks = waiting;
                continue;
            }
            if !has_any_real_action && new_stacks.is_empty() && !ahead.is_empty() {
                continue;
            }
            if !has_any_real_action && new_stacks.is_empty() {
                // Restore previous stacks for recovery, with pre-scan
                // snapshots: the lookahead was not shifted by any stack, so
                // its speculative scanner advance must not be committed.
                let mut restored = prev_stacks;
                for (stk, snap) in restored.iter_mut().zip(pre_commit_snapshots.iter()) {
                    stk.scanner_snapshot = snap.clone();
                }
                state.stacks = restored;

                // Recovery can insert several terminals at EOF. Preserve the
                // first failing frontier, before any speculative insertion,
                // so a failed repair reports what the user needed next.
                if token_sym == self.tables.eof_symbol && token_start == input.len() {
                    eof_expected.get_or_insert_with(|| {
                        self.expected_terminals_for_tops(&Self::stack_tops(&state.stacks))
                    });
                }

                // At EOF there is nothing to skip. Otherwise retain the
                // pre-repair frontier until the lexer produces a real shift.
                if token_start < input.len() && checkpoint.is_none() {
                    checkpoint = Some(InsertionCheckpoint {
                        stacks: state.stacks.clone(),
                        next_node_id: state.forest.next_node_id,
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
                if self.try_skip_character(&mut state, input, &mut pos) {
                    inserts_at_pos = 0; // Reset counter after skip
                    zero_width_shifts = 0;
                    continue;
                }

                // If we can't recover, fail
                return Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                    byte_start: token_start,
                    byte_end: token_end,
                    found: Some(token_sym),
                    found_is_eof: token_sym == self.tables.eof_symbol,
                    expected: eof_expected.unwrap_or_else(|| {
                        self.expected_terminals_for_tops(&Self::stack_tops(&state.stacks))
                    }),
                })));
            } else {
                // Track forks when we have multiple stacks from a single parent
                #[cfg(feature = "glr_telemetry")]
                if let Some(t) = self.telemetry
                    && new_stacks.len() > 1
                {
                    t.inc_fork_by((new_stacks.len() - 1) as u64);
                }
                // Commit the new frontier
                if new_stacks.len() + waiting.len() + ahead.len() > Self::MAX_ACTIVE_STACKS {
                    self.stack_limit_byte = Some(pos);
                    return Err(GlrError::Parse(format!(
                        "parse aborted: active stack limit ({}) exceeded while processing byte {}",
                        Self::MAX_ACTIVE_STACKS,
                        pos,
                    )));
                }
                state.stacks = new_stacks;
                if token_end > pos && !waiting.is_empty() {
                    ahead.extend(state.stacks.drain(..).map(|stack| (token_end, stack)));
                    // The others still have to read what the scanner skipped.
                    state.stacks = waiting;
                    checkpoint = None;
                    inserts_at_pos = 0;
                    continue;
                }
                state.stacks.append(&mut waiting);
                // Leave the shared scanner at a surviving frontier state,
                // not a rejected/dead branch's snapshot.
                if branch_capable
                    && let Some(ext) = external_scanner.as_deref_mut()
                    && let Some(s) = state
                        .stacks
                        .iter()
                        .find_map(|stk| stk.scanner_snapshot.clone())
                {
                    let _ = ext.restore(&s);
                }
                checkpoint = None;
                inserts_at_pos = 0; // Reset counter on successful real token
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

    fn push_limited_stack(
        &mut self,
        stacks: &mut Vec<ParseStack>,
        stack: ParseStack,
        context: &str,
    ) -> Result<(), GlrError> {
        self.check_stack_capacity(stacks.len(), stack.pos, context)?;
        stacks.push(stack);
        Ok(())
    }

    fn check_stack_capacity(
        &mut self,
        active: usize,
        checkpoint: usize,
        context: &str,
    ) -> Result<(), GlrError> {
        if active >= Self::MAX_ACTIVE_STACKS {
            self.stack_limit_byte = Some(checkpoint);
            return Err(GlrError::Parse(format!(
                "parse aborted: active stack limit ({}) exceeded while {}",
                Self::MAX_ACTIVE_STACKS,
                context,
            )));
        }
        Ok(())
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
        self.stack_limit_byte = None;
        self.last_token_end = 0;
        // Initialize state with grammar from parse table
        // Use initial_state from ParseTable (default 0, Tree-sitter uses 1)
        let mut state = GlrState {
            reductions: Vec::new(),
            tried_insertions: false,
            rejected_accept: None,
            stacks: vec![ParseStack {
                states: vec![self.tables.initial_state],
                nodes: vec![],
                pos: 0,
                error_cost: 0,
                scanner_snapshot: None,
            }],
            forest: ParseForest {
                roots: vec![],
                nodes: HashMap::new(),
                grammar: self.tables.grammar().clone(),
                source: String::new(),
                next_node_id: 0,
            },
        };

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

            let prev_stacks = std::mem::take(&mut state.stacks); // Take ownership to avoid clone
            // state.stacks is now empty, ready for filling with new_stacks
            let mut new_stacks = Vec::with_capacity(prev_stacks.len());

            let phase2_stacks = self.prepare_token_action_stacks(
                &mut state,
                prev_stacks.clone(),
                lookahead,
                start as usize,
            )?;

            for stk in phase2_stacks {
                // The reduction closure has already forked the reduced
                // branches. Reapplying reductions here would duplicate them.
                let actions = self.tables.actions(stk.top_state()?, lookahead);
                #[cfg(feature = "perf_counters")]
                for action in actions {
                    if matches!(action, Action::Fork(_)) {
                        perf::inc_forks(1);
                    }
                }
                for action in leaf_actions(actions) {
                    match *action {
                        Action::Shift(ns) => {
                            #[cfg(feature = "perf_counters")]
                            perf::inc_shifts(1);
                            let s2 = self.shift_token(
                                &mut state,
                                &stk,
                                ns,
                                lookahead,
                                (start as usize, end as usize),
                            )?;
                            self.push_limited_stack(&mut new_stacks, s2, "shifting a token")?;
                        }
                        Action::Accept => {
                            state.accept(&stk, self.tables, lookahead)?;
                            break;
                        }
                        _ => {}
                    }
                }
            }

            // Collect every accepting branch, including nested forks, before
            // returning a forest for an explicitly supplied EOF.
            state.check_accepts()?;
            if !state.forest.roots.is_empty() {
                return Ok(state.into_accepted_forest(self.tables));
            }
            if new_stacks.is_empty() {
                // Restore previous stacks for recovery
                state.stacks = prev_stacks;

                // In a supplied stream, reject a wrong first token. After
                // a viable prefix, try a bounded repair without losing the
                // token or the expectations from the original frontier.
                let expected = initial_expected.get_or_insert_with(|| {
                    self.expected_terminals_for_tops(&Self::stack_tops(&state.stacks))
                });
                if (lookahead == self.tables.eof_symbol
                    || state.stacks.iter().any(|stack| !stack.nodes.is_empty()))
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
                    expected: std::mem::take(expected),
                })));
            } else {
                if new_stacks.len() > Self::MAX_ACTIVE_STACKS {
                    self.stack_limit_byte = Some(start as usize);
                    return Err(GlrError::Parse(format!(
                        "parse aborted: active stack limit ({}) exceeded at byte {}",
                        Self::MAX_ACTIVE_STACKS,
                        start,
                    )));
                }
                state.stacks = new_stacks;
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
        let eof_byte = if state.forest.source.is_empty() {
            // Token-stream parses carry no source text in the forest.
            self.last_token_end
        } else {
            state.forest.source.len()
        };
        let eof_tops = Self::stack_tops(&state.stacks);
        let stacks = std::mem::take(&mut state.stacks);
        for stack in self.prepare_token_action_stacks(&mut state, stacks, eof, eof_byte)? {
            let actions = self.tables.actions(stack.top_state()?, eof);
            if leaf_actions(actions).any(|action| matches!(action, Action::Accept)) {
                state.accept(&stack, self.tables, eof)?;
            }
        }
        state.check_accepts()?;
        if !state.forest.roots.is_empty() {
            return Ok(state.into_accepted_forest(self.tables));
        }
        Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
            byte_start: eof_byte,
            byte_end: eof_byte,
            found: Some(eof),
            found_is_eof: true,
            expected: self.expected_terminals_for_tops(&eof_tops),
        })))
    }

    #[inline]
    fn shift_token(
        &self,
        state: &mut GlrState,
        stack: &ParseStack,
        target: StateId,
        symbol: SymbolId,
        span: (usize, usize),
    ) -> Result<ParseStack, GlrError> {
        let mut next = stack.clone();
        next.pos = span.1;
        // Preserve the scanner update and cursor even without an RHS child.
        if self.automatic_extra_shift(stack.top_state()?, symbol, target) {
            return Ok(next);
        }
        let node = Self::push_terminal_with_meta_static(state, symbol, span, Default::default());
        next.states.push(target);
        next.nodes.push(node);
        Ok(next)
    }

    #[inline]
    fn push_terminal_with_meta_static(
        st: &mut GlrState,
        sym: SymbolId,
        span: (usize, usize),
        meta: crate::parse_forest::ErrorMeta,
    ) -> usize {
        let id = st.forest.next_node_id;
        st.forest.next_node_id += 1;
        st.forest.nodes.insert(
            id,
            ForestNode {
                id,
                symbol: sym,
                span,
                alternatives: vec![ForestAlternative { children: vec![] }],
                error_meta: meta,
            },
        );
        id
    }

    /// Apply exactly one reduce(rid) to `stack`; return the new stack with a pushed goto state.
    fn reduce_once(
        &self,
        st: &mut GlrState,
        mut stack: ParseStack,
        rid: RuleId,
    ) -> Result<ParseStack, GlrError> {
        #[cfg(feature = "perf_counters")]
        perf::inc_reductions(1);
        #[cfg(feature = "glr_telemetry")]
        if let Some(t) = self.telemetry {
            t.inc_reduce();
        }
        let Some((lhs, rhs_len)) = self.tables.try_rule(rid) else {
            return Err(GlrError::Parse(format!(
                "unknown rule {} referenced by parse table action",
                rid.0
            )));
        };
        if rhs_len as usize > stack.nodes.len()
            || rhs_len as usize > stack.states.len().saturating_sub(1)
        {
            return Err(GlrError::Parse(format!(
                "reduce underflow: rule {} requires {} symbols but stack has {}",
                rid.0,
                rhs_len,
                stack.nodes.len()
            )));
        }

        // A skipped error chunk has a node but no parser state. Keep those
        // chunks in source order without counting them as grammar symbols.
        let mut first_child = stack.nodes.len() - usize::from(rhs_len);
        if stack.nodes.len() >= stack.states.len() {
            let mut remaining = rhs_len;
            first_child = stack.nodes.len();
            while first_child > 0 {
                let id = stack.nodes[first_child - 1];
                let node = st
                    .forest
                    .nodes
                    .get(&id)
                    .ok_or_else(|| GlrError::Parse(format!("missing forest node {id}")))?;
                if !node.error_meta.is_error {
                    if remaining == 0 {
                        break;
                    }
                    remaining -= 1;
                }
                first_child -= 1;
            }
            if remaining != 0 {
                return Err(GlrError::Parse(
                    "reduce underflow after error recovery".into(),
                ));
            }
        }
        let child_ids = stack.nodes.split_off(first_child);
        let goto_from = *stack
            .states
            .get(stack.states.len() - 1 - rhs_len as usize)
            .ok_or_else(|| {
                GlrError::Parse(format!(
                    "stack underflow: cannot find goto state for rule {}",
                    rid.0
                ))
            })?;
        stack.states.truncate(stack.states.len() - rhs_len as usize);

        // Span = [first_child.start, last_child.end], or current position if empty production
        let (start, end) = if child_ids.is_empty() {
            // Empty production - use current position
            (stack.pos, stack.pos)
        } else {
            let first_id = child_ids
                .first()
                .expect("child_ids verified non-empty above");
            let last_id = child_ids
                .last()
                .expect("child_ids verified non-empty above");
            let first = st
                .forest
                .nodes
                .get(first_id)
                .ok_or_else(|| GlrError::Parse(format!("missing forest node {first_id}")))?
                .span
                .0;
            let last = st
                .forest
                .nodes
                .get(last_id)
                .ok_or_else(|| GlrError::Parse(format!("missing forest node {last_id}")))?
                .span
                .1;
            (first, last)
        };

        // Build nonterminal node
        let id = st.forest.next_node_id;
        st.forest.next_node_id += 1;
        // Index by the allocated ID, independent of how many tokens,
        // speculative insertions or discarded bytes precede this node.
        st.reductions.resize(id, None);
        st.reductions.push(Some(rid));
        st.forest.nodes.insert(
            id,
            ForestNode {
                id,
                symbol: lhs,
                span: (start, end),
                alternatives: vec![ForestAlternative {
                    children: child_ids,
                }],
                error_meta: Default::default(), // Non-terminals have no error metadata
            },
        );

        // Goto
        let Some(ns) = self.tables.goto(goto_from, lhs) else {
            return Err(GlrError::Parse(format!(
                "missing goto: no transition from state {} on symbol {}",
                goto_from.0, lhs.0
            )));
        };
        stack.states.push(ns);
        stack.nodes.push(id);
        Ok(stack)
    }

    /// Prepare stacks for shift/accept/reduce action processing on one lookahead.
    ///
    /// Mirrors the GLR parser's two-phase token contract: when shift and reduce are both
    /// viable, retain the unreduced stack for the shift path and fork reduced stacks for
    /// the reduce path so shift/reduce ambiguity survives through EOF materialization.
    fn prepare_token_action_stacks(
        &mut self,
        state: &mut GlrState,
        stacks: Vec<ParseStack>,
        lookahead: SymbolId,
        lookahead_start: usize,
    ) -> Result<Vec<ParseStack>, GlrError> {
        use std::collections::{HashSet, VecDeque};

        let mut preserved = Vec::new();
        let mut saturated = Vec::new();
        // Scanner snapshot is branch-distinguishing state (#931): stacks
        // with the same top/node but divergent snapshots must not be merged.
        let mut seen_tops = HashSet::<(u16, usize, Option<ExternalScannerSnapshot>)>::new();
        let mut worklist = VecDeque::new();

        for mut stk in stacks {
            // Empty reductions occur at the pending token, including
            // physical EOF after skipped trivia. Nonempty reductions still
            // take their span exclusively from their children.
            stk.pos = lookahead_start;
            let top = stk.top_state()?.0;
            let top_node = stk.nodes.last().copied().unwrap_or(usize::MAX);
            // A skipped character is recorded once for all branches. That
            // shared node has no parser state and cannot identify a prefix.
            let shared_error = stk.nodes.len() >= stk.states.len()
                && state
                    .forest
                    .nodes
                    .get(&top_node)
                    .is_some_and(|node| node.error_meta.is_error);
            if shared_error || seen_tops.insert((top, top_node, stk.scanner_snapshot.clone())) {
                worklist.push_back((stk, ReductionPath::default()));
            }
        }

        while let Some((stk, mut path)) = worklist.pop_front() {
            let top = stk.top_state()?;
            let pre_actions = self.tables.actions(top, lookahead);
            let can_shift_or_accept = leaf_actions(pre_actions)
                .any(|action| matches!(action, Action::Shift(_) | Action::Accept));
            let mut reduce_rules = reduce_actions_for(pre_actions).peekable();

            if can_shift_or_accept {
                preserved.push(stk.clone());
            }

            if reduce_rules.peek().is_none() {
                if !can_shift_or_accept {
                    saturated.push(stk);
                }
                continue;
            }

            path.observe(&stk, lookahead)?;
            let mut any_reduction_applied = false;
            for rid in reduce_rules {
                self.check_stack_capacity(
                    worklist.len() + saturated.len() + preserved.len(),
                    stk.pos,
                    "expanding reduction branches",
                )?;
                let reduced = self.reduce_once(state, stk.clone(), rid)?;
                let new_top = reduced.top_state()?.0;
                let top_node = reduced.nodes.last().copied().unwrap_or(usize::MAX);
                if seen_tops.insert((new_top, top_node, reduced.scanner_snapshot.clone())) {
                    worklist.push_back((reduced, path.clone()));
                    any_reduction_applied = true;
                } else {
                    saturated.push(reduced);
                }
            }

            if !any_reduction_applied && !can_shift_or_accept {
                saturated.push(stk);
            }
        }

        let mut phase2_stacks = saturated;
        phase2_stacks.extend(preserved);
        Ok(phase2_stacks)
    }

    /// Recovery beam width - keep stacks within best_cost + RECOVERY_BEAM
    pub const RECOVERY_BEAM: u32 = 3;

    /// Try one zero-width shift per viable insertion. A candidate can be
    /// lookahead for several reductions before any state can shift it.
    /// These reductions must see the original stack, including its last
    /// real token. The next driver iteration re-lexes the real lookahead.
    fn try_insertion(&mut self, state: &mut GlrState, pos: usize) -> Result<bool, GlrError> {
        let stacks = std::mem::take(&mut state.stacks);
        let mut next = Vec::new();
        for stack in &stacks {
            let top = stack.top_state()?;
            for symbol in self.expected_terminals_for_tops(&[top]) {
                if symbol == self.tables.eof_symbol {
                    continue;
                }
                let ready =
                    self.prepare_token_action_stacks(state, vec![stack.clone()], symbol, pos)?;
                for candidate in ready {
                    for action in leaf_actions(self.tables.actions(candidate.top_state()?, symbol))
                    {
                        let Action::Shift(target) = action else {
                            continue;
                        };
                        let node_id = Self::push_terminal_with_meta_static(
                            state,
                            symbol,
                            (pos, pos),
                            crate::parse_forest::ErrorMeta {
                                missing: true,
                                cost: 1,
                                ..Default::default()
                            },
                        );
                        let mut shifted = candidate.clone();
                        shifted.nodes.push(node_id);
                        shifted.states.push(*target);
                        shifted.pos = pos;
                        shifted.error_cost = shifted.error_cost.saturating_add(1);
                        self.push_limited_stack(&mut next, shifted, "inserting a missing token")?;
                    }
                }
            }
        }
        if next.is_empty() {
            state.stacks = stacks;
            return Ok(false);
        }
        state.tried_insertions = true;
        state.stacks = Self::prune_by_cost(next);
        Ok(true)
    }

    /// If insertion cannot help, consume one character into an ERROR chunk.
    #[must_use]
    fn try_skip_character(&self, state: &mut GlrState, input: &str, pos: &mut usize) -> bool {
        if let Some(ch) = input.get(*pos..).and_then(|s| s.chars().next()) {
            let start = *pos;
            *pos += ch.len_utf8();

            // Share the forest's ID sequence with shifts and reductions.
            let node_id = state.forest.push_error_chunk((start, *pos));

            for stk in &mut state.stacks {
                stk.nodes.push(node_id);
                stk.error_cost = stk.error_cost.saturating_add(1);
                stk.pos = *pos;
            }
            state.stacks = Self::prune_by_cost(std::mem::take(&mut state.stacks));
            true
        } else {
            false
        }
    }

    fn prune_by_cost(mut stacks: Vec<ParseStack>) -> Vec<ParseStack> {
        if stacks.is_empty() {
            return stacks;
        }
        let best = stacks.iter().map(|s| s.error_cost).min().unwrap_or(0);
        stacks.retain(|s| s.error_cost <= best.saturating_add(Self::RECOVERY_BEAM));
        stacks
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
            reductions: Vec::new(),
            columns: None,
            #[cfg(any(test, feature = "test-api", feature = "test_helpers"))]
            test_hooks: Some(crate::forest_view::ForestTestHooks { error_stats }),
        }
    }
}

struct ParseForestView {
    forest: ParseForest,
    roots_cache: Vec<u32>,
    children_cache: HashMap<u32, Vec<u32>>,
}

impl ParseForestView {
    fn new(forest: ParseForest) -> Self {
        let roots_cache = forest.roots.iter().map(|n| n.id as u32).collect();

        // Pre-compute children cache
        let mut children_cache = HashMap::new();
        for (&id, node) in &forest.nodes {
            if !node.alternatives.is_empty() {
                // Take first alternative (best)
                let children: Vec<u32> = node.alternatives[0]
                    .children
                    .iter()
                    .map(|&c| c as u32)
                    .collect();
                children_cache.insert(id as u32, children);
            }
        }

        Self {
            forest,
            roots_cache,
            children_cache,
        }
    }
}

impl crate::forest_view::sealed::Sealed for ParseForestView {}

impl ForestView for ParseForestView {
    fn roots(&self) -> &[u32] {
        &self.roots_cache
    }

    fn kind(&self, id: u32) -> u32 {
        if let Some(node) = self.forest.nodes.get(&(id as usize)) {
            node.symbol.0 as u32
        } else {
            0
        }
    }

    fn span(&self, id: u32) -> Span {
        if let Some(node) = self.forest.nodes.get(&(id as usize)) {
            let (start, end) = u32_span(node.span.0, node.span.1);
            Span { start, end }
        } else {
            Span { start: 0, end: 0 }
        }
    }

    fn best_children(&self, id: u32) -> &[u32] {
        self.children_cache
            .get(&id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    fn error_meta(&self, id: u32) -> crate::parse_forest::ErrorMeta {
        self.forest
            .nodes
            .get(&(id as usize))
            .map(|node| node.error_meta)
            .unwrap_or_default()
    }
}
