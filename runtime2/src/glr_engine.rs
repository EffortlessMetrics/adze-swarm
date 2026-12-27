//! GLR Parsing Engine
//!
//! This module implements the core GLR (Generalized LR) parsing algorithm.
//! It handles fork/merge logic for parsing ambiguous grammars.
//!
//! Contract: docs/specs/GLR_ENGINE_CONTRACT.md

use crate::Token;
use crate::deadline::Deadline;
use crate::error::{ErrorLocation, ParseError};
use adze_glr_core::{Action, ParseTable, StateId, SymbolId};
use adze_ir::RuleId;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;

/// GLR parsing engine configuration
#[derive(Debug, Clone)]
pub struct GLRConfig {
    /// Maximum number of parallel parser stacks
    ///
    /// Counts stacks that wait for the next token, stacks that still have to
    /// reduce for this one, and accepted parses.
    /// Stacks with different derivations are kept apart, so long ambiguous
    /// input reaches this limit and is refused instead of losing derivations.
    pub max_forks: usize,
    /// Maximum parse forest nodes
    pub max_forest_nodes: usize,
}

impl Default for GLRConfig {
    fn default() -> Self {
        Self {
            max_forks: 1000,
            max_forest_nodes: 10_000,
        }
    }
}

/// GLR parsing engine
///
/// Handles parsing with a ParseTable, supporting fork/merge on conflicts.
pub struct GLREngine {
    /// Reference to parse table
    parse_table: &'static ParseTable,
    /// Current parser stacks (GSS nodes)
    stacks: Vec<ParserStack>,
    /// Parse forest accumulator
    forest: ParseForest,
    /// Forest nodes by content, so that equal derivations share one node
    interned: FxHashMap<ForestNode, ForestNodeId>,
    /// End of the last shifted token
    last_token_end: usize,
    /// Configuration limits
    config: GLRConfig,
    /// When to give up
    deadline: Deadline,
}

/// A single parser stack (represents one parse path)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ParserStack {
    /// Stack of LR parser states
    states: Vec<StateId>,
    /// Stack of forest node IDs (corresponding to states)
    nodes: Vec<ForestNodeId>,
}

/// Parse forest containing all parse tree nodes
#[derive(Debug)]
pub struct ParseForest {
    /// All nodes in the forest
    pub nodes: Vec<ForestNode>,
    /// Root nodes (successful parses)
    pub roots: Vec<ForestNodeId>,
}

/// ID of a node in the parse forest
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ForestNodeId(pub usize);

/// A node in the parse forest
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ForestNode {
    /// Symbol produced by this node
    pub symbol: SymbolId,
    /// Whether the parser shifted this node as a token
    ///
    /// The other nodes are reductions. Children and range do not show this: a
    /// token can be zero-width, and a rule can match nothing.
    pub is_token: bool,
    /// Children of this node
    pub children: Vec<ForestNodeId>,
    /// Byte range in input
    pub range: Range<usize>,
}

impl GLREngine {
    /// Create a new GLR engine
    ///
    /// # Contract
    ///
    /// - `parse_table` must satisfy ParseTable invariants
    /// - `config.max_forks > 0`
    /// - `config.max_forest_nodes > 0`
    ///
    pub fn new(parse_table: &'static ParseTable, config: GLRConfig) -> Self {
        // Validate config
        assert!(config.max_forks > 0, "max_forks must be > 0");
        assert!(config.max_forest_nodes > 0, "max_forest_nodes must be > 0");

        Self {
            parse_table,
            stacks: vec![ParserStack::initial(parse_table)],
            forest: ParseForest::new(),
            interned: FxHashMap::default(),
            last_token_end: 0,
            config,
            deadline: Deadline::default(),
        }
    }

    /// Return a timeout error once `deadline` expires
    pub(crate) fn with_deadline(mut self, deadline: Deadline) -> Self {
        self.deadline = deadline;
        self
    }

    /// Parse a token stream
    ///
    /// # Contract
    ///
    /// - `tokens` must be non-empty and end with EOF token
    /// - Returns `Ok(forest)` if parsing succeeds
    /// - `forest.roots.len() >= 1` on success
    ///
    /// # Errors
    ///
    /// - `ParseError::SyntaxError`: No valid parse
    /// - `ParseError::TooManyForks`: Fork limit exceeded
    /// - `ParseError::ForestTooLarge`: Node limit exceeded
    /// - `ParseErrorKind::Timeout`: The parser's timeout expired
    ///
    pub fn parse(&mut self, tokens: &[Token]) -> Result<ParseForest, ParseError> {
        if tokens.is_empty() {
            return Err(ParseError::with_msg("Empty token stream"));
        }

        for token in tokens {
            self.process_token(token)?;

            // Check if all stacks failed (but only if we haven't accepted)
            if self.stacks.is_empty() && self.forest.roots.is_empty() {
                let start =
                    usize::try_from(token.start).expect("runtime2 token offsets fit into usize");
                return Err(ParseError::with_msg(&format!(
                    "Syntax error: unexpected token at position {}",
                    token.start
                ))
                .with_location(ErrorLocation::new(start, 1, start + 1)));
            }

            // If we have accepted parses, we can stop early
            if !self.forest.roots.is_empty() {
                break;
            }
        }

        // Check if we have any accepted parses
        if self.forest.roots.is_empty() {
            return Err(ParseError::with_msg("No parse succeeded"));
        }

        // The next parse must not find nodes of the forest that is handed over
        self.interned.clear();

        // Return the forest (ownership transfer)
        let mut forest = ParseForest::new();
        std::mem::swap(&mut forest, &mut self.forest);
        Ok(forest)
    }

    /// Process a single token
    ///
    /// This is where fork/merge happens.
    fn process_token(&mut self, token: &Token) -> Result<(), ParseError> {
        let mut new_stacks = Vec::new();

        // Take ownership of old stacks to avoid borrow conflicts
        // (allows us to iterate while mutating self.forest)
        for stack in std::mem::take(&mut self.stacks) {
            self.process_stack_with_token(stack, token, &mut new_stacks)?;
        }

        // Equal derivations share their nodes, so equal stacks are duplicates.
        // The order must not depend on hashing: it decides ties between roots.
        let mut seen = FxHashSet::default();
        new_stacks.retain(|stack| seen.insert(stack.clone()));
        self.stacks = new_stacks;
        self.last_token_end = token.end as usize;

        Ok(())
    }

    /// Process a single stack with a token
    ///
    /// Each reduction leads to a new state, which can have more actions for the
    /// same token (like Accept).
    fn process_stack_with_token(
        &mut self,
        stack: ParserStack,
        token: &Token,
        new_stacks: &mut Vec<ParserStack>,
    ) -> Result<(), ParseError> {
        let table = self.parse_table;
        let mut pending = vec![stack];

        while let Some(stack) = pending.pop() {
            self.deadline.check()?;
            // Rules that match nothing can repeat without adding a new node.
            self.check_node_limit(stack.nodes.len())?;

            let Some(state) = stack.top_state() else {
                return Err(ParseError::with_msg("Parser stack is missing a top state"));
            };

            let first_reduction = pending.len();
            let mut actions: Vec<&Action> = actions(table, state, token).iter().rev().collect();
            while let Some(action) = actions.pop() {
                match action {
                    Action::Shift(next_state) => {
                        let mut new_stack = stack.clone();
                        let node_id = self.add_node(ForestNode {
                            symbol: SymbolId(token.kind as u16),
                            is_token: true,
                            children: vec![],
                            range: (token.start as usize)..(token.end as usize),
                        })?;
                        new_stack.push(*next_state, node_id);
                        new_stacks.push(new_stack);
                    }
                    Action::Reduce(rule_id) => {
                        pending.push(self.perform_reduce(stack.clone(), *rule_id)?);
                    }
                    Action::Accept => {
                        // Mark this parse as accepted
                        if let Some(&root_node) = stack.nodes.last() {
                            self.forest.add_root(root_node);
                        }
                    }
                    Action::Fork(branches) => actions.extend(branches.iter().rev()),
                    // Error and Recover cells do not continue this parse
                    _ => {}
                }
                let branches = pending.len() + new_stacks.len() + self.forest.roots.len();
                if branches > self.config.max_forks {
                    return Err(ParseError::with_msg(&format!(
                        "Fork limit exceeded: more than {} stacks at position {}",
                        self.config.max_forks, token.start
                    )));
                }
            }
            // Continue with the first reduction in table order
            pending[first_reduction..].reverse();
        }

        Ok(())
    }

    /// Add a node, or return the equal node that is already in the forest
    fn add_node(&mut self, node: ForestNode) -> Result<ForestNodeId, ParseError> {
        if let Some(&id) = self.interned.get(&node) {
            return Ok(id);
        }
        let id = ForestNodeId(self.forest.nodes.len());
        self.check_node_limit(id.0 + 1)?;
        self.forest.nodes.push(node.clone());
        self.interned.insert(node, id);
        Ok(id)
    }

    fn check_node_limit(&self, count: usize) -> Result<(), ParseError> {
        let limit = self.config.max_forest_nodes;
        if count > limit {
            return Err(ParseError::with_msg(&format!(
                "Forest node limit exceeded: more than {limit} nodes"
            )));
        }
        Ok(())
    }

    /// Perform a reduce action
    fn perform_reduce(
        &mut self,
        mut stack: ParserStack,
        rule_id: RuleId,
    ) -> Result<ParserStack, ParseError> {
        // Get rule information
        let rule = self
            .parse_table
            .rules
            .get(rule_id.0 as usize)
            .ok_or_else(|| ParseError::with_msg(&format!("Invalid rule ID: {:?}", rule_id)))?;

        let rhs_len = rule.rhs_len as usize;
        let lhs = rule.lhs;

        if rhs_len > stack.nodes.len() || rhs_len > stack.states.len() {
            return Err(ParseError::with_msg(&format!(
                "Malformed parser stack for rule {:?}: insufficient symbols",
                rule_id
            )));
        }

        // Pop RHS symbols from stack
        let children: Vec<ForestNodeId> =
            stack.nodes.drain(stack.nodes.len() - rhs_len..).collect();

        stack.states.truncate(stack.states.len() - rhs_len);

        // Calculate byte range (span of all children)
        let range = if children.is_empty() {
            // Empty production: directly after the last token
            self.last_token_end..self.last_token_end
        } else {
            let first_child = self.forest.nodes.get(children[0].0).ok_or_else(|| {
                ParseError::with_msg("Malformed parser stack: invalid first child node id")
            })?;
            let last_child = self
                .forest
                .nodes
                .get(children[children.len() - 1].0)
                .ok_or_else(|| {
                    ParseError::with_msg("Malformed parser stack: invalid last child node id")
                })?;
            let first = first_child.range.clone();
            let last = last_child.range.clone();
            first.start..last.end
        };

        // Add nonterminal node to forest
        let node_id = self.add_node(ForestNode {
            symbol: lhs,
            is_token: false,
            children,
            range,
        })?;

        // Get goto state
        let goto_state = stack.top_state().ok_or_else(|| {
            ParseError::with_msg("Malformed parser stack: missing top state after reduce")
        })?;
        let next_state = self.get_goto(goto_state, lhs)?;

        // Push nonterminal and new state
        stack.push(next_state, node_id);

        Ok(stack)
    }

    /// Get goto state for a nonterminal
    fn get_goto(&self, state: StateId, symbol: SymbolId) -> Result<StateId, ParseError> {
        // Look up the nonterminal column index
        let column = self
            .parse_table
            .nonterminal_to_index
            .get(&symbol)
            .ok_or_else(|| {
                ParseError::with_msg(&format!(
                    "Nonterminal symbol {:?} not found in goto indexing",
                    symbol
                ))
            })?;

        // Look up goto state
        if (state.0 as usize) < self.parse_table.goto_table.len() {
            let state_gotos = &self.parse_table.goto_table[state.0 as usize];
            if *column < state_gotos.len() {
                let next_state = state_gotos[*column];
                return Ok(next_state);
            }
        }

        Err(ParseError::with_msg(&format!(
            "No goto entry for state {:?}, symbol {:?} (column {})",
            state, symbol, column
        )))
    }

    /// Reset the engine for reuse
    pub fn reset(&mut self) {
        self.stacks = vec![ParserStack::initial(self.parse_table)];
        self.forest = ParseForest::new();
        self.interned.clear();
        self.last_token_end = 0;
    }
}

/// Get the actions for a token in the given state
fn actions<'t>(table: &'t ParseTable, state: StateId, token: &Token) -> &'t [Action] {
    if table.symbol_to_index.is_empty() {
        // A table without a symbol map uses the symbol ID as the column.
        return table
            .action_table
            .get(state.0 as usize)
            .and_then(|row| row.get(token.kind as usize))
            .map_or(&[], Vec::as_slice);
    }
    // The tokenizer always writes the end of input as an empty token of kind 0.
    let symbol = if token.kind == 0 && token.start == token.end {
        table.eof_symbol
    } else {
        SymbolId(token.kind as u16)
    };
    table.actions(state, symbol)
}

impl ParserStack {
    /// The stack before the first token
    fn initial(table: &ParseTable) -> Self {
        Self {
            states: vec![table.initial_state],
            nodes: vec![],
        }
    }

    /// Get the top state
    fn top_state(&self) -> Option<StateId> {
        self.states.last().copied()
    }

    /// Push a new state and node
    fn push(&mut self, state: StateId, node: ForestNodeId) {
        self.states.push(state);
        self.nodes.push(node);
    }
}

impl ParseForest {
    /// Create a new empty forest
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            roots: Vec::new(),
        }
    }

    /// Add a root node
    fn add_root(&mut self, node_id: ForestNodeId) {
        if !self.roots.contains(&node_id) {
            self.roots.push(node_id);
        }
    }

    /// Get the number of nodes
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Get the number of roots
    pub fn root_count(&self) -> usize {
        self.roots.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_glr_core::ParseTable;

    fn shift_then_accept_table() -> &'static ParseTable {
        let table = ParseTable {
            state_count: 2,
            symbol_count: 2,
            action_table: vec![
                vec![vec![], vec![Action::Shift(StateId(1))]],
                vec![vec![Action::Accept], vec![]],
            ],
            goto_table: vec![vec![], vec![]],
            ..Default::default()
        };
        Box::leak(Box::new(table))
    }

    fn forking_shift_table() -> &'static ParseTable {
        let table = ParseTable {
            state_count: 3,
            symbol_count: 2,
            action_table: vec![
                vec![
                    vec![],
                    vec![Action::Shift(StateId(1)), Action::Shift(StateId(2))],
                ],
                vec![vec![], vec![]],
                vec![vec![], vec![]],
            ],
            goto_table: vec![vec![], vec![], vec![]],
            ..Default::default()
        };
        Box::leak(Box::new(table))
    }

    fn forking_accept_table() -> &'static ParseTable {
        let table = ParseTable {
            state_count: 3,
            symbol_count: 2,
            action_table: vec![
                vec![
                    vec![],
                    vec![Action::Shift(StateId(1)), Action::Shift(StateId(2))],
                ],
                vec![vec![Action::Accept], vec![]],
                vec![vec![Action::Accept], vec![]],
            ],
            goto_table: vec![vec![], vec![], vec![]],
            ..Default::default()
        };
        Box::leak(Box::new(table))
    }

    #[test]
    fn test_glr_config_default() {
        let config = GLRConfig::default();
        assert_eq!(config.max_forks, 1000);
        assert_eq!(config.max_forest_nodes, 10_000);
    }

    #[test]
    fn test_parse_forest_new() {
        let forest = ParseForest::new();
        assert_eq!(forest.node_count(), 0);
        assert_eq!(forest.root_count(), 0);
    }

    #[test]
    fn given_shift_then_accept_table_when_parsing_valid_tokens_then_returns_single_root() {
        // Given
        let table = shift_then_accept_table();
        let mut engine = GLREngine::new(table, GLRConfig::default());
        let tokens = vec![
            Token {
                kind: 1,
                start: 0,
                end: 1,
            },
            Token {
                kind: 0,
                start: 1,
                end: 1,
            },
        ];

        // When
        let forest = engine.parse(&tokens).expect("parse should succeed");

        // Then
        assert_eq!(forest.root_count(), 1);
        assert_eq!(forest.node_count(), 1);
        let root_node = &forest.nodes[forest.roots[0].0];
        assert_eq!(root_node.symbol, SymbolId(1));
        assert_eq!(root_node.range, 0..1);
    }

    #[test]
    fn given_empty_token_stream_when_parsing_then_returns_clear_error() {
        // Given
        let table = shift_then_accept_table();
        let mut engine = GLREngine::new(table, GLRConfig::default());

        // When
        let err = engine.parse(&[]).expect_err("empty stream should error");

        // Then
        assert!(err.to_string().contains("Empty token stream"));
    }

    #[test]
    fn given_missing_actions_when_parsing_then_returns_syntax_error_with_position() {
        // Given
        let table = ParseTable {
            state_count: 1,
            symbol_count: 2,
            action_table: vec![vec![vec![], vec![]]],
            goto_table: vec![vec![]],
            ..Default::default()
        };
        let table = Box::leak(Box::new(table));
        let mut engine = GLREngine::new(table, GLRConfig::default());
        let tokens = vec![Token {
            kind: 1,
            start: 7,
            end: 8,
        }];

        // When
        let err = engine.parse(&tokens).expect_err("parse should fail");

        // Then
        assert!(
            err.to_string()
                .contains("Syntax error: unexpected token at position 7")
        );
    }

    #[test]
    fn given_conflicting_shifts_when_fork_limit_is_small_then_parse_fails_with_limit_error() {
        // Given
        let table = forking_shift_table();
        let mut engine = GLREngine::new(
            table,
            GLRConfig {
                max_forks: 1,
                max_forest_nodes: 10,
            },
        );
        let tokens = vec![Token {
            kind: 1,
            start: 0,
            end: 1,
        }];

        // When
        let err = engine
            .parse(&tokens)
            .expect_err("fork limit should be enforced");

        // Then
        assert!(err.to_string().contains("Fork limit exceeded"));
    }

    #[test]
    fn given_forked_shifts_when_both_paths_build_the_same_tree_then_it_is_one_root() {
        // Given
        let table = forking_accept_table();
        let mut engine = GLREngine::new(table, GLRConfig::default());
        let tokens = vec![
            Token {
                kind: 1,
                start: 0,
                end: 1,
            },
            Token {
                kind: 0,
                start: 1,
                end: 1,
            },
        ];

        // When
        let forest = engine.parse(&tokens).expect("parse should succeed");

        // Then
        assert_eq!(forest.root_count(), 1);
        assert_eq!(forest.node_count(), 1);
        assert_eq!(forest.nodes[forest.roots[0].0].symbol, SymbolId(1));
    }

    #[test]
    fn given_engine_after_parse_when_reset_then_stack_and_forest_return_to_initial_state() {
        // Given
        let table = shift_then_accept_table();
        let mut engine = GLREngine::new(table, GLRConfig::default());
        let tokens = vec![
            Token {
                kind: 1,
                start: 0,
                end: 1,
            },
            Token {
                kind: 0,
                start: 1,
                end: 1,
            },
        ];
        let _ = engine.parse(&tokens).expect("parse should succeed");

        // When
        engine.reset();

        // Then
        assert_eq!(engine.stacks.len(), 1);
        assert_eq!(engine.stacks[0].states, vec![StateId(0)]);
        assert!(engine.stacks[0].nodes.is_empty());
        assert_eq!(engine.forest.node_count(), 0);
        assert_eq!(engine.forest.root_count(), 0);
    }
}
