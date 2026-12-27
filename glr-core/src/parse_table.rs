use crate::{TableError, parse_forest};
use adze_ir::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Lexer mode for a parser state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serialization", derive(Serialize, Deserialize))]
pub struct LexMode {
    /// Internal lexer DFA state
    pub lex_state: u16,
    /// State for the external scanner (if any)
    pub external_lex_state: u16,
}

/// How GOTO table columns are indexed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serialization", derive(Serialize, Deserialize))]
pub enum GotoIndexing {
    /// Use nonterminal_to_index mapping (standard)
    NonterminalMap,
    /// Use SymbolId.0 directly as column index (some table generators)
    DirectSymbolId,
}

/// GLR-compatible parse table supporting multiple actions per state
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serialization", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "strict_docs", allow(missing_docs))]
pub struct ParseTable {
    /// ACTION table: indexed by `[state][terminal]` using symbol_to_index
    pub action_table: Vec<Vec<ActionCell>>,
    /// GOTO table: indexed by `[state][nonterminal]` using nonterminal_to_index or direct ID
    pub goto_table: Vec<Vec<StateId>>,
    /// Metadata (name, visibility, etc.) for each symbol in the grammar.
    pub symbol_metadata: Vec<SymbolMetadata>,
    /// Total number of parser states.
    pub state_count: usize,
    /// Total number of symbols (terminals + non-terminals).
    pub symbol_count: usize,
    /// Maps terminal symbols to ACTION table column indices
    pub symbol_to_index: BTreeMap<SymbolId, usize>,
    /// Index -> SymbolId, perfectly mirroring `symbol_to_index`.
    pub index_to_symbol: Vec<SymbolId>,
    /// For each state, a bitset indicating which external tokens are valid
    pub external_scanner_states: Vec<Vec<bool>>,
    /// Grammar rules for reduction
    pub rules: Vec<ParseRule>,
    /// Maps nonterminal symbols to GOTO table column indices
    pub nonterminal_to_index: BTreeMap<SymbolId, usize>,
    /// How GOTO table columns are indexed
    pub goto_indexing: GotoIndexing,
    /// EOF symbol ID
    pub eof_symbol: SymbolId,
    /// Start symbol ID
    pub start_symbol: SymbolId,
    /// Grammar metadata
    pub grammar: Grammar,
    /// Initial parser state (default: 0, Tree-sitter uses 1)
    pub initial_state: StateId,
    /// Number of tokens (regular terminals)
    pub token_count: usize,
    /// Number of external tokens (from external scanner)
    pub external_token_count: usize,
    /// Lex modes for each state (length == state_count)
    pub lex_modes: Vec<LexMode>,
    /// Terminal symbols to skip as whitespace/comments
    pub extras: Vec<SymbolId>,
    /// Dynamic precedence for each rule (optional)
    pub dynamic_prec_by_rule: Vec<i16>,
    /// Associativity for each rule: -1=Right, 0=None, +1=Left
    pub rule_assoc_by_rule: Vec<i8>,
    /// Alias sequences for rules
    pub alias_sequences: Vec<Vec<Option<SymbolId>>>,
    /// Field names
    pub field_names: Vec<String>,
    /// Map (rule, child_index) -> field_id
    pub field_map: BTreeMap<(RuleId, u16), u16>,
}

/// Parse rule for reduction
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serialization", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "strict_docs", allow(missing_docs))]
pub struct ParseRule {
    /// Left-hand side non-terminal symbol of the rule.
    pub lhs: SymbolId,
    /// Number of symbols on the right-hand side.
    pub rhs_len: u16,
}

impl ParseRule {
    /// Number of children consumed by a reduction in either automaton.
    /// The IR encodes an empty alternative as either [] or [Epsilon].
    pub(crate) fn from_ir(rule: &Rule) -> Result<Self, crate::GLRError> {
        let width = match rule.rhs.as_slice() {
            [Symbol::Epsilon] => 0,
            rhs => rhs.len(),
        };
        Ok(Self {
            lhs: rule.lhs,
            rhs_len: u16::try_from(width).map_err(|_| {
                crate::GLRError::StateMachine("Rule RHS length would overflow u16".into())
            })?,
        })
    }
}

impl Default for ParseTable {
    fn default() -> Self {
        Self {
            action_table: vec![],
            goto_table: vec![],
            symbol_metadata: vec![],
            state_count: 0,
            symbol_count: 0,
            symbol_to_index: BTreeMap::new(),
            index_to_symbol: vec![],
            external_scanner_states: vec![],
            rules: vec![],
            nonterminal_to_index: BTreeMap::new(),
            goto_indexing: GotoIndexing::NonterminalMap,
            eof_symbol: SymbolId(0),
            start_symbol: SymbolId(0),
            grammar: Grammar::new("default".to_string()),
            initial_state: StateId(0),
            token_count: 0,
            external_token_count: 0,
            lex_modes: vec![],
            extras: vec![],
            dynamic_prec_by_rule: vec![],
            rule_assoc_by_rule: vec![],
            alias_sequences: vec![],
            field_names: vec![],
            field_map: BTreeMap::new(),
        }
    }
}

impl ParseTable {
    /// Builder method to auto-detect GOTO indexing
    pub fn with_detected_goto_indexing(mut self) -> Self {
        self.detect_goto_indexing();
        self
    }

    /// Normalize EOF symbol to SymbolId(0) for consistency
    /// This ensures compatibility with various table producers
    pub fn normalize_eof_to_zero(mut self) -> Self {
        // If EOF is already 0, nothing to do
        if self.eof_symbol == SymbolId(0) {
            return self;
        }

        let old_eof = self.eof_symbol;
        // Log the normalization for debugging
        #[cfg(debug_assertions)]
        debug_trace!("Normalizing EOF from {:?} to SymbolId(0)", old_eof);

        // Get the indices for remapping
        let old_idx = self.symbol_to_index.get(&old_eof).copied();
        let zero_idx = self.symbol_to_index.get(&SymbolId(0)).copied();

        // Swap columns in ACTION table if both indices exist
        if let (Some(old_idx), Some(zero_idx)) = (old_idx, zero_idx) {
            for row in &mut self.action_table {
                if old_idx < row.len() && zero_idx < row.len() {
                    row.swap(old_idx, zero_idx);
                }
            }
            // Now: 0 → old_idx, old_eof → (removed)
            self.symbol_to_index.insert(SymbolId(0), old_idx);
            self.symbol_to_index.remove(&old_eof);

            // Update index_to_symbol if it exists
            if old_idx < self.index_to_symbol.len() {
                self.index_to_symbol[old_idx] = SymbolId(0);
            }
        } else if let Some(old_idx) = old_idx {
            // Only old EOF existed: move its column mapping to 0
            self.symbol_to_index.remove(&old_eof);
            self.symbol_to_index.insert(SymbolId(0), old_idx);

            // Update index_to_symbol if it exists
            if old_idx < self.index_to_symbol.len() {
                self.index_to_symbol[old_idx] = SymbolId(0);
            }
        } else {
            // Neither mapped: ensure EOF->0 exists so consumers don't panic
            self.symbol_to_index.insert(SymbolId(0), 0);
        }

        // Update EOF symbol
        self.eof_symbol = SymbolId(0);
        self
    }

    /// Detect a GOTO layout when exactly one candidate has a start edge.
    /// If both columns are populated, the declared layout is authoritative.
    pub fn detect_goto_indexing(&mut self) {
        let Some(row) = self.goto_table.get(usize::from(self.initial_state.0)) else {
            return;
        };
        let has_target = |column: usize| {
            row.get(column)
                .is_some_and(|target| target.0 != 0 && target.0 != u16::MAX)
        };
        let mapped = self
            .nonterminal_to_index
            .get(&self.start_symbol)
            .copied()
            .is_some_and(has_target);
        let direct = has_target(usize::from(self.start_symbol.0));
        self.goto_indexing = match (mapped, direct) {
            (true, false) => GotoIndexing::NonterminalMap,
            (false, true) => GotoIndexing::DirectSymbolId,
            _ => self.goto_indexing,
        };
    }

    /// Get the terminal boundary (tokens + external tokens)
    #[inline]
    pub fn terminal_boundary(&self) -> usize {
        self.token_count + self.external_token_count
    }

    /// Classify a symbol by its ACTION column. Grammar symbol IDs may be
    /// sparse or interleaved. Tables without an index use dense IDs.
    /// Some formats store EOF outside the ordinary terminal columns.
    #[inline]
    pub fn is_terminal(&self, sym: SymbolId) -> bool {
        if self.symbol_to_index.is_empty() {
            return usize::from(sym.0) < self.terminal_boundary();
        }
        self.symbol_to_index
            .get(&sym)
            .is_some_and(|&col| sym == self.eof_symbol || col < self.terminal_boundary())
    }

    /// Get valid symbols mask for a state (terminals that have actions)
    pub fn valid_symbols(&self, state: StateId) -> Vec<bool> {
        let n = self.terminal_boundary();
        let mut v = vec![false; n];
        if let Some(row) = self.action_table.get(usize::from(state.0)) {
            for (valid, cell) in v.iter_mut().zip(row) {
                // v2 represents an unavailable action by an explicit Error.
                *valid = cell.iter().any(Action::uses_lookahead);
            }
        }
        v
    }

    /// Get actions for a state and symbol.
    ///
    /// Returns the slice of [`Action`]s for the given `(state, terminal)` pair.
    /// Returns an empty slice when no actions exist.
    ///
    /// # Examples
    ///
    /// ```
    /// use adze_glr_core::{FirstFollowSets, build_lr1_automaton, Action};
    /// use adze_ir::*;
    ///
    /// let mut grammar = Grammar::new("act".into());
    /// let a = SymbolId(1);
    /// let s = SymbolId(10);
    /// grammar.tokens.insert(a, Token { name: "a".into(), pattern: TokenPattern::String("a".into()), fragile: false });
    /// grammar.rule_names.insert(s, "S".into());
    /// grammar.rules.insert(s, vec![
    ///     Rule { lhs: s, rhs: vec![Symbol::Terminal(a)], precedence: None, associativity: None, fields: vec![], production_id: ProductionId(0) },
    /// ]);
    ///
    /// let ff = FirstFollowSets::compute(&grammar).unwrap();
    /// let table = build_lr1_automaton(&grammar, &ff).unwrap();
    ///
    /// // Initial state should have a Shift on terminal 'a'
    /// let actions = table.actions(table.initial_state, a);
    /// assert!(actions.iter().any(|a| matches!(a, Action::Shift(_))));
    /// ```
    #[inline]
    pub fn actions(&self, state: StateId, sym: SymbolId) -> &'_ [Action] {
        let s = state.0 as usize;
        let Some(&col) = self.symbol_to_index.get(&sym) else {
            return &[];
        };
        if s >= self.action_table.len() || col >= self.action_table[s].len() {
            return &[];
        }
        &self.action_table[s][col]
    }

    fn declared_extra(&self, symbol: SymbolId) -> bool {
        self.extras.contains(&symbol) || self.grammar.extras.contains(&symbol)
    }

    /// Column for a terminal edge before and after a layout conversion.
    /// A compact GOTO can reuse an ACTION column for a nonterminal. It
    /// does not carry a terminal edge in that slot.
    fn terminal_columns(&self, symbol: SymbolId) -> Option<(usize, usize)> {
        let &mapped = self.symbol_to_index.get(&symbol)?;
        if !self.is_terminal(symbol)
            || symbol == self.eof_symbol
            || self.index_to_symbol.get(mapped) != Some(&symbol)
            || self.nonterminal_to_index.contains_key(&symbol)
            || self.nonterminal_to_index.values().any(|&col| col == mapped)
        {
            return None;
        }
        let direct = usize::from(symbol.0);
        Some(match self.goto_indexing {
            GotoIndexing::NonterminalMap => (mapped, direct),
            GotoIndexing::DirectSymbolId => (direct, mapped),
        })
    }

    /// The builder adds automatic shifts where there was no shift in
    /// the LR item sets. A recursive production can also shift to itself.
    /// Only the semantic shift has a retained terminal transition. Zero
    /// denotes padding in these rows, never a real incoming edge to start.
    pub(crate) fn automatic_extra_shift(
        &self,
        from: StateId,
        symbol: SymbolId,
        to: StateId,
    ) -> bool {
        if to != from || !self.declared_extra(symbol) {
            return false;
        }
        let edge = self
            .terminal_columns(symbol)
            .and_then(|(column, _)| self.goto_table.get(usize::from(from.0))?.get(column));
        matches!(from.0, 0 | u16::MAX) || edge != Some(&from)
    }

    /// Preserve only the self-edges needed for extra disambiguation. A
    /// sparse terminal ID with no such edge must not widen a direct table.
    fn remapped_extra_loops(&self) -> Vec<(StateId, usize)> {
        let mut edges = Vec::new();
        for &symbol in self.grammar.extras.iter().chain(&self.extras) {
            let Some((source, destination)) = self.terminal_columns(symbol) else {
                continue;
            };
            for (index, row) in self.goto_table.iter().enumerate().skip(1) {
                if let Some(&state) = row.get(source)
                    && state.0 != u16::MAX
                    && usize::from(state.0) == index
                {
                    edges.push((state, destination));
                }
            }
        }
        edges
    }

    fn restore_extra_loops(&mut self, edges: Vec<(StateId, usize)>) {
        for (state, column) in edges {
            // Each source state was read above and remapping includes
            // every destination column in its computed width.
            if let Some(target) = self
                .goto_table
                .get_mut(usize::from(state.0))
                .and_then(|row| row.get_mut(column))
            {
                *target = state;
            }
        }
    }

    /// Get goto state for a nonterminal.
    ///
    /// Returns the target state after reducing to `nt` in the given `state`,
    /// or `None` if no transition exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    /// use adze_ir::*;
    ///
    /// let mut grammar = Grammar::new("goto".into());
    /// let a = SymbolId(1);
    /// let s = SymbolId(10);
    /// grammar.tokens.insert(a, Token { name: "a".into(), pattern: TokenPattern::String("a".into()), fragile: false });
    /// grammar.rule_names.insert(s, "S".into());
    /// grammar.rules.insert(s, vec![
    ///     Rule { lhs: s, rhs: vec![Symbol::Terminal(a)], precedence: None, associativity: None, fields: vec![], production_id: ProductionId(0) },
    /// ]);
    ///
    /// let ff = FirstFollowSets::compute(&grammar).unwrap();
    /// let table = build_lr1_automaton(&grammar, &ff).unwrap();
    ///
    /// // After shifting 'a' and reducing S→a, goto(0, S) should exist
    /// let target = table.goto(table.initial_state, s);
    /// assert!(target.is_some(), "goto(initial, S) should exist");
    /// ```
    #[inline]
    pub fn goto(&self, state: StateId, nt: SymbolId) -> Option<StateId> {
        // A retained terminal shift is not a nonterminal transition.
        if self.goto_indexing == GotoIndexing::DirectSymbolId
            && self.declared_extra(nt)
            && self.terminal_columns(nt).is_some()
        {
            return None;
        }
        let s = state.0 as usize;
        let col = match self.goto_indexing {
            GotoIndexing::NonterminalMap => *self.nonterminal_to_index.get(&nt)?,
            GotoIndexing::DirectSymbolId => usize::from(nt.0),
        };
        let ns = *self.goto_table.get(s)?.get(col)?;
        // A remapped row has zero padding between sparse nonterminals.
        // Direct producers can have a partial or absent reverse map, so
        // a real target must not depend on membership in that map.
        if ns.0 == 0
            && self.goto_indexing == GotoIndexing::DirectSymbolId
            && !self.nonterminal_to_index.is_empty()
            && !self.nonterminal_to_index.contains_key(&nt)
        {
            return None;
        }
        (ns.0 != u16::MAX).then_some(ns)
    }

    /// Get rule information by ID
    #[inline]
    pub fn rule(&self, id: RuleId) -> (SymbolId, u16) {
        let r = &self.rules[id.0 as usize];
        (r.lhs, r.rhs_len)
    }

    /// Get rule information by ID without panicking.
    ///
    /// Returns `None` for rules a malformed table omits. Prefer this over
    /// [`ParseTable::rule`] when the ID comes from a decoded or deserialized
    /// table: such tables are untrusted bytes and may reference rules that do
    /// not exist. Mirrors the fail-closed [`ParseTable::actions`] and
    /// [`ParseTable::goto`] contract.
    #[inline]
    pub fn try_rule(&self, id: RuleId) -> Option<(SymbolId, u16)> {
        self.rules.get(id.0 as usize).map(|r| (r.lhs, r.rhs_len))
    }

    /// Get EOF symbol
    #[inline]
    pub fn eof(&self) -> SymbolId {
        self.eof_symbol
    }

    /// Get start symbol
    #[inline]
    pub fn start_symbol(&self) -> SymbolId {
        self.start_symbol
    }

    /// Get grammar reference
    #[inline]
    pub fn grammar(&self) -> &Grammar {
        &self.grammar
    }

    /// Get the ERROR symbol (by convention, symbol 0 or -1 in Tree-sitter)
    #[inline]
    pub fn error_symbol(&self) -> SymbolId {
        // Tree-sitter convention: ERROR is typically symbol 0
        // We could also check for a symbol named "ERROR" in the grammar
        SymbolId(0)
    }

    /// Get valid symbols mask for a state (terminals that have actions)
    #[inline]
    pub fn valid_symbols_mask(&self, state: StateId) -> Vec<bool> {
        self.valid_symbols(state)
    }

    /// Get lex mode for a state
    #[inline]
    pub fn lex_mode(&self, state: StateId) -> LexMode {
        let idx = state.0 as usize;
        if idx < self.lex_modes.len() {
            self.lex_modes[idx]
        } else {
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            }
        }
    }

    /// Check if a symbol is an extra (whitespace/comment)
    #[inline]
    pub fn is_extra(&self, sym: SymbolId) -> bool {
        self.extras.contains(&sym)
    }

    /// Validate parse table invariants
    ///
    /// This method checks critical invariants that must hold for correct parsing:
    /// - EOF symbol is not internal ERROR sentinel
    /// - EOF symbol is a proper sentinel:
    ///   Tree-sitter-style `0` or `>= token_count + external_token_count`
    /// - EOF symbol is present in symbol_to_index mapping
    #[must_use = "validation result must be checked"]
    pub fn validate(&self) -> Result<(), TableError> {
        let terminal_boundary = self.terminal_boundary();

        if self.eof_symbol == parse_forest::ERROR_SYMBOL {
            return Err(TableError::EofIsError);
        }

        let eof_is_zero_sentinel = self.eof_symbol == SymbolId(0);

        // Check EOF is a terminal sentinel. Tree-sitter-compatible tables use
        // symbol 0 for EOF; other producers may place EOF beyond all terminal
        // and external token symbols.
        if !eof_is_zero_sentinel && (self.eof_symbol.0 as usize) < terminal_boundary {
            return Err(TableError::EofNotSentinel {
                eof: self.eof_symbol.0,
                token_count: self.token_count as u32,
                external_count: self.external_token_count as u32,
            });
        }

        // Check EOF is in symbol_to_index
        if !self.symbol_to_index.contains_key(&self.eof_symbol) {
            return Err(TableError::EofMissingFromIndex);
        }

        Ok(())
    }

    /// Remap GOTO table from NonterminalMap layout to DirectSymbolId layout.
    /// No-op if already DirectSymbolId.
    pub fn remap_goto_to_direct_symbol_id(mut self) -> Self {
        if matches!(self.goto_indexing, GotoIndexing::DirectSymbolId) {
            return self;
        }
        let extra_loops = self.remapped_extra_loops();
        let max_sym = self
            .nonterminal_to_index
            .keys()
            .map(|s| s.0 as usize)
            .chain(extra_loops.iter().map(|&(_, col)| col))
            .max()
            .unwrap_or(0);
        let new_width = max_sym + 1;

        for row in &mut self.goto_table {
            // Defensive check: ensure all column indices are valid
            debug_assert!(
                self.nonterminal_to_index.values().all(|&c| c < row.len()),
                "nonterminal_to_index contains a column >= row width"
            );

            let mut new_row = vec![StateId(0); new_width];
            // Move each mapped nonterminal from its old column into the col = symbol id
            for (sym, &old_col) in &self.nonterminal_to_index {
                if old_col < row.len() {
                    new_row[sym.0 as usize] = row[old_col];
                }
            }
            *row = new_row;
        }
        self.restore_extra_loops(extra_loops);
        self.goto_indexing = GotoIndexing::DirectSymbolId;
        self
    }

    /// Remap GOTO table from DirectSymbolId layout to NonterminalMap layout.
    /// No-op if already NonterminalMap.
    pub fn remap_goto_to_nonterminal_map(mut self) -> Self {
        if matches!(self.goto_indexing, GotoIndexing::NonterminalMap) {
            return self;
        }
        let extra_loops = self.remapped_extra_loops();
        let width = self
            .nonterminal_to_index
            .values()
            .copied()
            .chain(extra_loops.iter().map(|&(_, col)| col))
            .max()
            .unwrap_or(0)
            + 1;
        for row in &mut self.goto_table {
            // Defensive check: ensure source indices are valid
            debug_assert!(
                self.nonterminal_to_index
                    .keys()
                    .all(|s| (s.0 as usize) < row.len()),
                "nonterminal_to_index contains a symbol id >= row width"
            );

            let mut new_row = vec![StateId(0); width];
            for (sym, &col) in &self.nonterminal_to_index {
                let src = sym.0 as usize;
                if src < row.len() && col < new_row.len() {
                    new_row[col] = row[src];
                }
            }
            *row = new_row;
        }
        self.restore_extra_loops(extra_loops);
        self.goto_indexing = GotoIndexing::NonterminalMap;
        self
    }
}

/// Actions in GLR parse table (supporting multiple actions per state)
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[cfg_attr(feature = "strict_docs", allow(missing_docs))]
pub enum Action {
    /// Shift the current token and transition to the given state.
    Shift(StateId),
    /// Reduce by the given grammar rule.
    Reduce(RuleId),
    /// Accept the input (parsing complete).
    Accept,
    /// No valid action (syntax error).
    Error,
    /// Tree-sitter error recovery — insert missing node.
    Recover,
    /// GLR fork point — multiple valid actions to explore.
    Fork(Vec<Action>),
}

impl Action {
    /// Whether this action licenses an ordinary lexer lookahead candidate.
    ///
    /// Reductions and acceptance consume the identity of the current lookahead
    /// even before a shift. Nested forks license it when any branch can use it;
    /// errors and recovery-only actions do not admit ordinary grammar tokens.
    pub fn uses_lookahead(&self) -> bool {
        match self {
            Self::Shift(_) | Self::Reduce(_) | Self::Accept => true,
            Self::Fork(actions) => actions.iter().any(Self::uses_lookahead),
            _ => false,
        }
    }
}

/// Action cell that can hold multiple actions for GLR
pub type ActionCell = Vec<Action>;

/// Symbol metadata for the parse table
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serialization", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "strict_docs", allow(missing_docs))]
pub struct SymbolMetadata {
    /// Human-readable symbol name.
    pub name: String,
    /// Whether the symbol is visible in the syntax tree.
    pub is_visible: bool,
    /// Whether the symbol is a named node (vs anonymous).
    pub is_named: bool,
    /// Whether the symbol is a supertype node.
    pub is_supertype: bool,
    // Additional fields required by API contracts
    /// Whether the symbol is a terminal (leaf token).
    pub is_terminal: bool,
    /// Whether the symbol is an extra (e.g., whitespace, comments).
    pub is_extra: bool,
    /// Whether the symbol is fragile (invalidated by edits).
    pub is_fragile: bool,
    /// Unique identifier for this symbol.
    pub symbol_id: SymbolId,
}
