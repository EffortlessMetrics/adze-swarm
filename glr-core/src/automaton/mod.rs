pub(crate) mod actions;
mod augmentation;
pub(crate) mod lex_modes;
mod merge;
mod metadata;
mod precedence;
mod steps;
mod symbols;

use self::actions::{add_action_with_conflict, normalize_action_table};
use self::augmentation::augment_grammar;
pub use self::merge::LexicalInterference;
use self::merge::Merger;
use self::metadata::{build_external_scanner_states, build_symbol_metadata};
use self::precedence::{
    PrecDecision, build_prec_tables, decide_reduce_reduce, decide_with_precedence,
};
use self::steps::StepResolver;
pub use self::steps::{Level, ProductionPrecedence, RankedEntry, StepPrecedences};
use self::symbols::{
    SymbolPartitions, build_nonterminal_to_index, build_reverse_symbol_index, build_symbol_index,
};
use crate::debug_trace;
use crate::lr_items::RuleIndex;
use crate::*;
use adze_ir::*;
use std::collections::BTreeMap;

/// Build an LR(1) parse table from a grammar and its FIRST and FOLLOW sets.
///
/// Compute `first_follow` from the same grammar. The builder augments the
/// start rule internally and retains unresolved actions for GLR parsing.
/// Native lex modes use a 16-bit mask. A grammar declaring more than 16
/// external tokens returns [`GLRError::StateMachine`] before table construction.
pub fn build_lr1_automaton(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
) -> Result<ParseTable, GLRError> {
    build_table(grammar, first_follow, None, |_| None::<LexicalInterference>)
}

/// Build an LR(1) parse table as [`build_lr1_automaton`] does, and merge its
/// states only if it has more than `max_entries` actions.
///
/// A table within the limit is returned unchanged. For a larger one, states
/// that differ only in their lookaheads are merged where `interference` shows
/// that the lexer cannot notice. It is called at most once.
pub fn build_lr1_automaton_within(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
    max_entries: usize,
    interference: impl FnOnce() -> LexicalInterference,
) -> Result<ParseTable, GLRError> {
    build_table(grammar, first_follow, None, |entries| {
        (entries > max_entries).then(interference)
    })
}

/// Build an LR(1) parse table and resolve its conflicts as Tree-sitter does.
///
/// [`build_lr1_automaton`] infers levels from the operator token of a rule.
/// This entry point instead takes the level of every step, which an imported
/// `grammar.js` declares, and compares the competing items themselves. Levels
/// in [`Rule::precedence`] are not consulted. States that differ only in their
/// lookaheads are then merged where `interference` shows that the lexer cannot
/// notice.
pub fn build_lr1_automaton_with_steps(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
    steps: &StepPrecedences,
    interference: &LexicalInterference,
) -> Result<ParseTable, GLRError> {
    build_table(grammar, first_follow, Some(steps), |_| Some(interference))
}

/// `merge` receives the number of actions and decides whether to merge states.
fn build_table<I: std::borrow::Borrow<LexicalInterference>>(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
    steps: Option<&StepPrecedences>,
    merge: impl FnOnce(usize) -> Option<I>,
) -> Result<ParseTable, GLRError> {
    if grammar.externals.len() > u16::BITS as usize {
        return Err(GLRError::StateMachine(format!(
            "grammar '{}' declares {} external scanner slots. The native lex mode mask supports at most {}",
            grammar.name,
            grammar.externals.len(),
            u16::BITS
        )));
    }
    let partitions = SymbolPartitions::collect(grammar)?;
    let nonterminal_symbols = &partitions.nonterminal_symbols;
    let eof_symbol = partitions.eof_symbol;

    let augmented = augment_grammar(grammar, partitions.max_symbol)?;
    let augmented_grammar = &augmented.grammar;
    let original_start = augmented.original_start;
    let augmented_start = augmented.augmented_start;

    // Build rules for reduction and collect precedence info
    let mut rules = Vec::new();
    let mut dynamic_prec_by_rule = Vec::new();
    let mut rule_assoc_by_rule = Vec::new();

    for rule in grammar.all_rules() {
        rules.push(ParseRule::from_ir(rule)?);

        // Extract precedence value for this rule
        let prec = match rule.precedence {
            _ if steps.is_some() => steps
                .and_then(|steps| steps.productions.get(&rule.production_id))
                .map_or(0, |production| production.dynamic),
            Some(adze_ir::PrecedenceKind::Static(p)) => p,
            Some(adze_ir::PrecedenceKind::Dynamic(p)) => p,
            None => 0,
        };
        dynamic_prec_by_rule.push(prec);

        // Extract associativity for this rule
        let assoc = match rule.associativity {
            Some(adze_ir::Associativity::Left) => 1,
            Some(adze_ir::Associativity::Right) => -1,
            _ => 0,
        };
        rule_assoc_by_rule.push(assoc);
    }

    // Build canonical collection of LR(1) item sets with augmented grammar
    let indexed_rules = RuleIndex::new(augmented_grammar)?;
    let collection = ItemSetCollection::try_build(
        &indexed_rules,
        first_follow,
        Some(augmented_start),
        eof_symbol,
    )?;

    let symbol_index = build_symbol_index(grammar, &partitions)?;
    let symbol_to_index = symbol_index.symbol_to_index;
    let internal_tokens = symbol_index.internal_tokens;
    let ext_tokens = symbol_index.ext_tokens;

    // Calculate the final symbol count after adding all symbols including EOF
    let indexed_symbol_count = symbol_to_index.len();

    // Create parse table with proper dimensions
    let state_count = collection.sets.len();
    let symbol_count = indexed_symbol_count; // Keep for compatibility

    let mut action_table = vec![vec![Vec::new(); indexed_symbol_count]; state_count];
    let mut goto_table = vec![vec![StateId(0); indexed_symbol_count]; state_count];

    // Track conflicts as we build the table
    let mut conflicts_by_state: BTreeMap<(usize, usize), Vec<Action>> = BTreeMap::new();

    debug_trace!(
        "DEBUG: Collection goto table has {} entries",
        collection.goto_table.len()
    );
    debug_trace!(
        "DEBUG: Augmented grammar has {} tokens",
        augmented_grammar.tokens.len()
    );

    // Debug: Print what tokens are in the augmented grammar
    debug_trace!("=== Symbol Classification Debug ===");
    debug_trace!(
        "Tokens in augmented_grammar: {:?}",
        augmented_grammar
            .tokens
            .keys()
            .map(|k| k.0)
            .collect::<Vec<_>>()
    );
    debug_trace!(
        "Externals in augmented_grammar: {:?}",
        augmented_grammar
            .externals
            .iter()
            .map(|e| e.symbol_id.0)
            .collect::<Vec<_>>()
    );
    debug_trace!("Original grammar tokens: {}", grammar.tokens.len());
    debug_trace!(
        "Collection goto_table size: {}",
        collection.goto_table.len()
    );

    // Debug state 0 specifically
    let state0_gotos: Vec<_> = collection
        .goto_table
        .iter()
        .filter(|((from, _), _)| from.0 == 0)
        .collect();
    debug_trace!("State 0 has {} goto entries", state0_gotos.len());
    for ((_, _symbol), _to_state) in &state0_gotos {
        debug_trace!("  Symbol {} -> State {}", _symbol.0, _to_state.0);
    }

    // First, add shift actions from goto table for terminals
    // This must be done BEFORE reduce actions to enable shift/reduce conflict detection
    let mut _terminal_count = 0;
    let mut _non_terminal_count = 0;

    for ((from_state, symbol), to_state) in &collection.goto_table {
        // Check if this symbol is a terminal using the tracking from collection
        let is_terminal = collection
            .symbol_is_terminal
            .get(symbol)
            .copied()
            .unwrap_or(*symbol == eof_symbol); // EOF is a terminal

        if from_state.0 == 0 {
            debug_trace!(
                "State 0 goto entry: symbol {} -> state {}, is_terminal={} (in tokens={}, in externals={}, is EOF={})",
                symbol.0,
                to_state.0,
                is_terminal,
                augmented_grammar.tokens.contains_key(symbol),
                augmented_grammar
                    .externals
                    .iter()
                    .any(|e| e.symbol_id == *symbol),
                symbol.0 == 0
            );
        }

        if is_terminal {
            _terminal_count += 1;
            if let Some(&symbol_idx) = symbol_to_index.get(symbol) {
                let state_idx = from_state.0 as usize;
                if state_idx < action_table.len() && symbol_idx < action_table[state_idx].len() {
                    // Add as a shift action
                    let new_action = Action::Shift(*to_state);
                    if state_idx == 0 {
                        debug_trace!(
                            "DEBUG: Adding shift action to state 0: symbol {} (idx={}) -> state {}",
                            symbol.0,
                            symbol_idx,
                            to_state.0
                        );
                    }
                    add_action_with_conflict(
                        &mut action_table,
                        &mut conflicts_by_state,
                        state_idx,
                        symbol_idx,
                        new_action,
                    );
                } else if state_idx == 0 {
                    debug_trace!(
                        "DEBUG: SKIPPING shift for state 0: bounds check failed - state_idx={}, symbol_idx={}, action_table.len={}, inner_len={}",
                        state_idx,
                        symbol_idx,
                        action_table.len(),
                        if state_idx < action_table.len() {
                            action_table[state_idx].len()
                        } else {
                            0
                        }
                    );
                }
            } else if from_state.0 == 0 {
                debug_trace!(
                    "DEBUG: Terminal {} not in symbol_to_index for state 0",
                    symbol.0
                );
            }
        } else {
            _non_terminal_count += 1;
        }
    }

    // Handle "extras" (like comments, whitespace, and external tokens marked as extras).
    // In every state, for every "extra" token, if there isn't already a specific
    // action, add a self-looping SHIFT action. This allows extras to appear
    // anywhere in the grammar without changing the parser's state.
    for state_idx in 0..state_count {
        for extra_symbol_id in &augmented_grammar.extras {
            if let Some(&symbol_idx) = symbol_to_index.get(extra_symbol_id) {
                // Check if an action already exists for this extra token in this state.
                // Only add self-loop if no action exists yet (empty cell means no action)
                if action_table[state_idx][symbol_idx].is_empty() {
                    // Add a self-looping shift that stays in the same state
                    action_table[state_idx][symbol_idx]
                        .push(Action::Shift(StateId(state_idx as u16)));
                }
            }
        }
    }

    // Now fill action table with reduce actions
    for item_set in &collection.sets {
        let state_idx = item_set.id.0 as usize;

        for item in &item_set.items {
            let source = indexed_rules.get(item.rule_id).ok_or_else(|| {
                GLRError::StateMachine(format!("Unknown LR(1) rule {}", item.rule_id.0))
            })?;
            if item.reduces(source) {
                // Check if this is a reduce by the augmented start rule
                if source.lhs == augmented_start {
                    if item.lookahead == eof_symbol {
                        // This is S' -> S • with lookahead $, add accept action
                        if let Some(&eof_idx) = symbol_to_index.get(&eof_symbol) {
                            add_action_with_conflict(
                                &mut action_table,
                                &mut conflicts_by_state,
                                state_idx,
                                eof_idx,
                                Action::Accept,
                            );
                        }
                    }
                    // NEVER add a regular reduce action for the augmented start rule
                    continue;
                }

                // An LR(1) reduction is specific to its item's lookahead,
                // including empty alternatives. Global FOLLOW would fork on
                // tokens reachable only after a different prefix.
                if let Some(&lookahead_idx) = symbol_to_index.get(&item.lookahead) {
                    add_action_with_conflict(
                        &mut action_table,
                        &mut conflicts_by_state,
                        state_idx,
                        lookahead_idx,
                        Action::Reduce(item.rule_id),
                    );
                }
            }
            // Note: Shift actions were already added before this loop
        }
    }

    // Shift actions were already added before reduce actions

    // Build precedence tables once
    let rule_count = augmented_grammar.all_rules().count() as u32;
    // token_count includes EOF (symbol 0 in table) plus all regular tokens.
    let token_count = (internal_tokens.len() + 1) as u32;
    let prec_tables =
        build_prec_tables(augmented_grammar, &symbol_to_index, token_count, rule_count);

    // Calculate the first non-terminal index
    // Terminals are: EOF + internal tokens + external tokens.
    // So first non-terminal is at the terminal boundary.
    let first_nonterminal_idx = internal_tokens.len() + ext_tokens.len() + 1;

    let resolver = steps.map(|steps| StepResolver {
        rules: &indexed_rules,
        first_follow,
        steps,
    });
    let column_symbols = build_reverse_symbol_index(&symbol_to_index);

    // Resolve conflicts using precedence
    for ((state_idx, symbol_idx), _actions) in conflicts_by_state {
        // Guard rail: validate indices
        debug_assert!(state_idx < action_table.len(), "state_idx out of bounds");
        debug_assert!(
            symbol_idx < action_table[0].len(),
            "symbol_idx out of bounds"
        );

        // Only resolve on terminal columns (never on gotos).
        // Terminals occupy indices [0, first_nonterminal_idx).
        if symbol_idx >= first_nonterminal_idx {
            continue; // Skip non-terminal columns
        }

        let cell = &mut action_table[state_idx][symbol_idx];

        // Guard rail: skip empty cells
        if cell.is_empty() {
            continue;
        }

        // If ACCEPT is present, keep it alone (canonical LR(1) accept)
        if cell.iter().any(|a| matches!(a, Action::Accept)) {
            *cell = vec![Action::Accept];
            continue;
        }

        if let Some(resolver) = &resolver {
            if let (Some(state), Some(symbol)) = (
                collection.sets.get(state_idx),
                column_symbols.get(symbol_idx),
            ) {
                resolver.resolve(state, *symbol, cell);
            }
            continue;
        }

        // Extract first shift and the set of reduces in the cell
        let first_shift = cell.iter().find_map(|a| {
            if let Action::Shift(s) = a {
                Some(*s)
            } else {
                None
            }
        });
        // Preserve the existing reduce/reduce decision. A tie leaves the
        // whole set unresolved. A lower or unranked alternative may be
        // the only one that accepts the following input.
        let reductions = cell.iter().filter_map(|action| match action {
            Action::Reduce(id) => Some(id.0),
            _ => None,
        });
        if let Some(winner) = decide_reduce_reduce(reductions, &prec_tables) {
            cell.retain(|action| !matches!(action, Action::Reduce(id) if id.0 != winner));
        }

        // Only resolve a shift if all remaining reductions agree. A tie
        // in level need not imply a tie in associativity.
        if let Some(s) = first_shift {
            let shifted = collection.sets.get(usize::from(s.0));
            let mut decisions = cell.iter().filter_map(|a| match a {
                Action::Reduce(r) => Some(decide_with_precedence(
                    symbol_idx,
                    r.0,
                    &prec_tables,
                    shifted,
                )),
                _ => None,
            });
            let Some(first) = decisions.next() else {
                continue;
            };
            if decisions.any(|d| d != first) {
                continue;
            }
            match first {
                PrecDecision::PreferShift => *cell = vec![Action::Shift(s)],
                PrecDecision::PreferReduce => cell.retain(|a| matches!(a, Action::Reduce(_))),
                PrecDecision::Error | PrecDecision::NoInfo => {}
            }
        }
    }

    // Add non-terminal goto entries to the goto table
    for ((from_state, symbol), _to_state) in &collection.goto_table {
        // Check if this symbol is a non-terminal using the tracking from collection
        let is_terminal = collection
            .symbol_is_terminal
            .get(symbol)
            .copied()
            .unwrap_or(*symbol == eof_symbol); // EOF is a terminal

        if !is_terminal && let Some(&symbol_idx) = symbol_to_index.get(symbol) {
            let state_idx = from_state.0 as usize;
            if state_idx < goto_table.len() && symbol_idx < goto_table[state_idx].len() {
                // "DEBUG: Setting goto for state {} non-terminal {} (id={}) -> state {}"
            }
        }
    }

    // Fill goto table from collection's goto_table (kept for compatibility)
    for ((from_state, symbol), to_state) in &collection.goto_table {
        let from_idx = from_state.0 as usize;
        if let Some(&symbol_idx) = symbol_to_index.get(symbol) {
            goto_table[from_idx][symbol_idx] = *to_state;
        }
    }

    let entries = action_table.iter().flatten().map(Vec::len).sum();
    let state_count = if let Some(interference) = merge(entries) {
        let externals = ext_tokens.iter().copied().collect();
        let extras = grammar.extras.iter().copied().collect();
        let merged = Merger {
            actions: &action_table,
            gotos: &goto_table,
            collection: &collection,
            symbols: &column_symbols,
            externals: &externals,
            extras: &extras,
            interference: interference.borrow(),
        }
        .run();
        (action_table, goto_table) = merged.apply(&action_table, &goto_table);
        action_table.len()
    } else {
        state_count
    };

    // Augmentation supplies the accept action when S' -> S • meets EOF, so no
    // further EOF reductions are needed here.

    let symbol_metadata = build_symbol_metadata(grammar);
    let external_scanner_states = build_external_scanner_states(
        augmented_grammar,
        state_count,
        &symbol_to_index,
        &action_table,
    );

    let nonterminal_to_index = build_nonterminal_to_index(&symbol_to_index, nonterminal_symbols);

    let _rule_count = rules.len();

    // Calculate proper counts for EOF symbol
    // token_count includes EOF (Symbol 0 in table) + all internal tokens
    let token_count = internal_tokens.len() + 1;
    let external_token_count = ext_tokens.len();

    // Normalize action table for deterministic output
    normalize_action_table(&mut action_table);

    let index_to_symbol = column_symbols;
    let lex_modes = lex_modes::build_lex_modes(&action_table, &external_scanner_states);

    let mut table = ParseTable {
        action_table,
        goto_table,
        symbol_metadata,
        state_count,
        symbol_count,
        symbol_to_index,
        index_to_symbol,
        external_scanner_states,
        rules,
        nonterminal_to_index,
        goto_indexing: GotoIndexing::NonterminalMap, // Will be auto-detected
        eof_symbol,
        start_symbol: original_start,
        grammar: grammar.clone(),
        initial_state: StateId(0), // Default initial state
        token_count,
        external_token_count,
        lex_modes,
        extras: vec![],             // TODO: Get from grammar metadata
        dynamic_prec_by_rule,       // Now properly populated from grammar rules
        rule_assoc_by_rule,         // Now properly populated from grammar rules
        alias_sequences: vec![],    // TODO: Get from grammar
        field_names: vec![],        // TODO: Get from grammar
        field_map: BTreeMap::new(), // TODO: Get from grammar
    };

    // Auto-detect GOTO indexing mode
    table.detect_goto_indexing();

    Ok(table)
}
