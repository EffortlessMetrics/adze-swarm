pub(crate) mod actions;
mod augmentation;
pub(crate) mod lex_modes;
mod merge;
mod metadata;
mod optional_levels;
mod precedence;
mod reference_merge;
mod reserved;
mod rows;
mod steps;
mod symbols;
mod twins;

use self::actions::normalize_action_table;
use self::augmentation::augment_grammar;
pub use self::merge::LexicalInterference;
use self::merge::Merger;
use self::metadata::{build_external_scanner_states, build_symbol_metadata};
use self::optional_levels::{Meaning, OptionalLevels};
use self::precedence::{
    Continuing, PrecDecision, PrecTables, build_prec_tables, decide_reduce_reduce,
    decide_with_precedence,
};
use self::rows::{Conflict, RowBuilder, Step};
use self::steps::StepResolver;
pub use self::steps::{Level, ProductionPrecedence, RankedEntry, StepPrecedences};
use self::symbols::{
    SymbolPartitions, build_nonterminal_to_index, build_reverse_symbol_index, build_symbol_index,
};
use crate::canonical::CanonicalCollection;
use crate::lr_items::{MAX_STATES, RuleIndex};
use crate::*;
use adze_ir::*;
use std::collections::{BTreeMap, BTreeSet};

/// Build an LR(1) parse table from a grammar and its FIRST and FOLLOW sets.
///
/// Compute `first_follow` from the same grammar. The builder augments the
/// start rule internally and retains unresolved actions for GLR parsing.
/// A scanner reports a 16-bit result. A grammar declaring more external
/// tokens than that can name returns [`GLRError::StateMachine`] before table
/// construction.
pub fn build_lr1_automaton(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
) -> Result<ParseTable, GLRError> {
    Ok(build_table(grammar, first_follow, None, false)?.table)
}

/// Build an LR(1) parse table and resolve its conflicts as Tree-sitter does.
///
/// [`build_lr1_automaton`] compares the one level that each rule declares.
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
    Ok(build_table(grammar, first_follow, Some((steps, interference)), false)?.table)
}

/// The automaton of an imported grammar.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct ImportedAutomaton {
    /// Actions, gotos and lexer modes.
    pub table: ParseTable,
    /// For each state, the first one that Tree-sitter would not tell apart.
    /// Behind those follows, for each state again, the number of trees on top
    /// of a stack that Tree-sitter would have different states for if their
    /// symbols differ. The runtime needs both to choose between unranked
    /// readings as Tree-sitter does.
    pub primary_states: Vec<u16>,
    /// By lexer mode, the tokens that it reads although no state of the mode
    /// has an action for them. They are not read as the word token.
    pub reserved: BTreeMap<u16, BTreeSet<SymbolId>>,
}

/// As [`build_lr1_automaton_with_steps`], with what else the parser of an
/// imported grammar needs.
#[doc(hidden)]
pub fn build_imported_automaton(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
    steps: &StepPrecedences,
    interference: &LexicalInterference,
) -> Result<ImportedAutomaton, GLRError> {
    build_table(grammar, first_follow, Some((steps, interference)), false)
}

/// As [`build_imported_automaton`], for a grammar that leaves most decisions
/// open. States also stay apart where Tree-sitter takes the end of the input
/// for another token. Only the choice between equal readings can show that, and
/// with more states, repairs at the end of the input take longer.
#[doc(hidden)]
pub fn build_contested_automaton(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
    steps: &StepPrecedences,
    interference: &LexicalInterference,
) -> Result<ImportedAutomaton, GLRError> {
    build_table(grammar, first_follow, Some((steps, interference)), true)
}

/// Bounds the memory of a construction whose states are merged afterwards.
/// The largest published grammars have about 110,000 states.
const MAX_UNMERGED_STATES: usize = 1 << 20;

/// FIRST and FOLLOW where each rule in `ends` stands for a token at the end of
/// the input. As an empty rule, it would hand the start of the next statement
/// to the one before it, which needs a terminator.
fn sets_with_ends(
    grammar: &Grammar,
    ends: &BTreeSet<SymbolId>,
    eof: SymbolId,
) -> Result<FirstFollowSets, GLRError> {
    let mut grammar = grammar.clone();
    let end = adze_ir::Token {
        name: "end".to_owned(),
        pattern: adze_ir::TokenPattern::String("\0".to_owned()),
        fragile: false,
    };
    grammar.tokens.insert(eof, end);
    for end in ends {
        for alternative in grammar.rules.get_mut(end).into_iter().flatten() {
            alternative.rhs = vec![Symbol::Terminal(eof)];
        }
    }
    FirstFollowSets::compute(&grammar)
}

fn build_table(
    grammar: &Grammar,
    first_follow: &FirstFollowSets,
    imported: Option<(&StepPrecedences, &LexicalInterference)>,
    contested: bool,
) -> Result<ImportedAutomaton, GLRError> {
    // Result zero is reserved, and `u16::MAX` marks a missing result.
    let most = usize::from(u16::MAX) - 1;
    if grammar.externals.len() > most {
        return Err(GLRError::StateMachine(format!(
            "grammar '{}' declares {} external scanner slots. A scanner result supports at most {most}",
            grammar.name,
            grammar.externals.len(),
        )));
    }
    let steps = imported.map(|(steps, _)| steps);
    let partitions = SymbolPartitions::collect(grammar)?;
    let nonterminal_symbols = &partitions.nonterminal_symbols;
    let eof_symbol = partitions.eof_symbol;

    let with_ends = steps
        .filter(|steps| !steps.ends.is_empty())
        .map(|steps| sets_with_ends(grammar, &steps.ends, eof_symbol))
        .transpose()?;
    let first_follow = with_ends.as_ref().unwrap_or(first_follow);

    let augmented = augment_grammar(
        grammar,
        partitions.max_symbol,
        steps.map_or(&[], |steps| &steps.structured_extras),
    )?;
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
    let mut indexed_rules = RuleIndex::new(augmented_grammar)?;
    let named = steps.map(|steps| twins::hidden_with_fields(grammar, steps));
    if let (Some(steps), Some(named)) = (steps, &named) {
        let inherits = |rule: &Rule, position| twins::inherits(named, rule, 0..position);
        indexed_rules.join_items(|left, right, position| {
            // An element after others has one part less in Tree-sitter.
            steps.continues(left) == steps.continues(right)
                && inherits(left, position) == inherits(right, position)
                && left.fields == right.fields
                && grammar.alias_sequences.get(&left.production_id)
                    == grammar.alias_sequences.get(&right.production_id)
                && steps.agree_from(left.production_id, right.production_id, position)
        });
    }
    let mut collection = CanonicalCollection::build(
        &indexed_rules,
        first_follow,
        Some(augmented_start),
        eof_symbol,
        if imported.is_some() {
            MAX_UNMERGED_STATES
        } else {
            MAX_STATES
        },
    )?;

    let symbol_index = build_symbol_index(grammar, &partitions)?;
    let symbol_to_index = symbol_index.symbol_to_index;
    let internal_tokens = symbol_index.internal_tokens;
    let ext_tokens = symbol_index.ext_tokens;

    let symbol_count = symbol_to_index.len();

    // Build precedence tables once
    let rule_count = augmented_grammar.all_rules().count() as u32;
    let prec_tables = build_prec_tables(augmented_grammar, rule_count);

    // Calculate the first non-terminal index
    // Terminals are: EOF + internal tokens + external tokens.
    // So first non-terminal is at the terminal boundary.
    let first_nonterminal_idx = internal_tokens.len() + ext_tokens.len() + 1;

    let resolver = steps.map(|steps| StepResolver {
        rules: &indexed_rules,
        first_follow,
        steps,
        second: steps::second_places(&indexed_rules, steps),
    });
    let parts = OptionalLevels::new(
        augmented_grammar,
        &indexed_rules,
        first_follow,
        &prec_tables,
    );
    let column_symbols = build_reverse_symbol_index(&symbol_to_index);

    let rows = RowBuilder {
        collection: &collection,
        rules: &indexed_rules,
        symbol_to_index: &symbol_to_index,
        extras: &augmented_grammar.extras,
        augmented_start,
        eof: eof_symbol,
        ends: steps.map(|steps| &steps.ends),
    }
    .build(|conflict, cell| {
        // Terminals occupy indices [0, first_nonterminal_idx).
        if conflict.column >= first_nonterminal_idx {
            return;
        }
        // Accepting is the only choice where it is possible.
        if cell.contains(&Step::Accept) {
            *cell = vec![Step::Accept];
        } else if let Some(resolver) = &resolver {
            if let Some(symbol) = column_symbols.get(conflict.column) {
                resolver.resolve(conflict.items, *symbol, cell);
            }
        } else if let Some(symbol) = column_symbols.get(conflict.column) {
            resolve_by_rule_level(conflict, *symbol, cell, &prec_tables, &parts);
        }
    })?;
    // The rows hold everything that depends on a lookahead.
    collection.forget_lookaheads();

    let externals = ext_tokens.iter().copied().collect();
    let merger = Merger {
        rows: &rows,
        collection: &collection,
        symbols: &column_symbols,
        externals: &externals,
        extras: &augmented_grammar.extras,
    };
    let reference_states = imported.map(|(steps, interference)| {
        // Tree-sitter joins states where only a keyword and the word that it
        // is spelled like get in each other's way, or tokens in invalid text.
        let keywords = reference_merge::keywords(steps, &merger);
        let known = |&&(added, present): &&(SymbolId, SymbolId)| {
            keywords.contains(&(added, present))
                || keywords.contains(&(present, added))
                || steps.harmless.contains(&(added, present))
        };
        let ends = if contested {
            reference_merge::ends(grammar, steps, interference, eof_symbol)
        } else {
            Vec::new()
        };
        let interference = interference.iter().filter(|pair| !known(pair));
        let interference = interference.copied().chain(ends).collect();
        reference_merge::reference_states(grammar, steps, &interference, &merger)
    });
    let reference_states = reference_states.unwrap_or_default();
    let groups = match imported {
        Some((steps, interference)) => {
            merger.merge(interference, &steps.keywords, &reference_states)?
        }
        None => merger.keep_all(),
    };
    let (mut action_table, goto_table) = groups.tables(&merger);
    let primary_states = imported.map(|(steps, _)| {
        twins::primary_states(grammar, steps, &merger, &groups, &reference_states)
    });
    let state_count = action_table.len();
    let reserved = steps.map(|steps| {
        reserved::unused_columns(
            grammar,
            steps,
            &merger,
            &groups,
            &reference_states,
            &action_table,
        )
    });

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
    let reserved = reserved.unwrap_or_default();
    let lex_modes = lex_modes::build_lex_modes(&action_table, &external_scanner_states, &reserved);

    let mut by_mode: BTreeMap<u16, BTreeSet<SymbolId>> = BTreeMap::new();
    for (mode, columns) in lex_modes.iter().zip(&reserved) {
        let symbols = columns
            .iter()
            .filter_map(|column| index_to_symbol.get(*column));
        if !columns.is_empty() {
            by_mode.entry(mode.lex_state).or_default().extend(symbols);
        }
    }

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

    Ok(ImportedAutomaton {
        table,
        primary_states: primary_states.unwrap_or_default(),
        reserved: by_mode,
    })
}

/// Resolve one cell by the level that each rule declares.
fn resolve_by_rule_level(
    conflict: &Conflict<'_>,
    token: SymbolId,
    cell: &mut Vec<Step>,
    prec_tables: &PrecTables,
    parts: &OptionalLevels<'_>,
) {
    // Rules that go on, and for each reduction that ends a rule: that rule,
    // and whether it leaves out a part that it could go on with.
    let mut continuing = Continuing::default();
    let mut endings = BTreeMap::new();
    for step in cell.iter() {
        let Step::Reduce(id) = step else {
            continue;
        };
        match parts.meaning(*id, conflict.items, token) {
            Some(Meaning::GoesOn(rules)) => continuing.extend(rules),
            Some(Meaning::Ends { rule, leaves_out }) => {
                endings.insert(*id, (rule, leaves_out));
            }
            None => {
                endings.insert(*id, (*id, false));
            }
        }
    }

    // Preserve the existing reduce/reduce decision. A tie leaves the
    // whole set unresolved. A lower or unranked alternative may be
    // the only one that accepts the following input.
    let rules = endings.iter().map(|(id, (rule, _))| (*id, *rule));
    if let Some(winner) = decide_reduce_reduce(rules, prec_tables) {
        cell.retain(
            |step| !matches!(step, Step::Reduce(id) if *id != winner && endings.contains_key(id)),
        );
        endings.retain(|id, _| *id == winner);
    }

    // Only resolve a shift if all remaining reductions agree. A tie
    // in level need not imply a tie in associativity.
    let ends = |step: &Step| matches!(step, Step::Reduce(id) if endings.contains_key(id));
    if cell.iter().any(Step::shifts) {
        // No rule reads an extra that is skipped, so no level can rank that.
        let Some(shifted) = conflict.shifted else {
            return;
        };
        continuing.shift(parts.shift_items(conflict.items, shifted), |rule| {
            parts.owner(rule)
        });
    } else if cell.iter().all(ends) {
        return;
    }
    let mut decisions = endings.values().map(|(rule, leaves_out)| {
        decide_with_precedence(*rule, prec_tables, &continuing, *leaves_out)
    });
    let Some(first) = decisions.next() else {
        return;
    };
    if decisions.any(|other| other != first) {
        return;
    }
    match first {
        PrecDecision::PreferShift => cell.retain(|step| !ends(step)),
        PrecDecision::PreferReduce => cell.retain(ends),
        PrecDecision::Error | PrecDecision::NoInfo => {}
    }
}
