mod build_lex_table;
mod build_parse_table;
mod coincident_tokens;
mod item;
mod item_set_builder;
mod minimize_parse_table;
mod token_conflicts;

pub(crate) use build_lex_table::LARGE_CHARACTER_RANGE_COUNT;
use build_parse_table::BuildTableResult;
pub(crate) use build_parse_table::ParseTableBuilderError;
use rustc_hash::FxHashMap;

use self::{
    build_lex_table::build_lex_table, build_parse_table::build_parse_table,
    coincident_tokens::CoincidentTokenIndex, item::ItemKeyMap,
    item_set_builder::ParseItemSetBuilder, minimize_parse_table::minimize_parse_table,
    token_conflicts::TokenConflictMap,
};
use crate::tree_sitter_tables::{
    Diagnostic,
    grammars::{InlinedProductionMap, LexicalGrammar, SyntaxGrammar},
    lookup::{InternalError, InternalResult, Lookup, try_any},
    nfa::{CharacterSet, NfaCursor},
    node_types::VariableInfo,
    rules::{AliasMap, Symbol, SymbolType, TokenSet},
    strpool::StrPool,
    tables::{ActionList, ActionListPool, LexTable, ParseAction, ParseTable, ParseTableEntry},
};

pub(crate) struct Tables {
    pub(crate) parse_table: ParseTable,
    pub(crate) main_lex_table: LexTable,
    pub(crate) keyword_lex_table: LexTable,
    pub(crate) large_character_sets: Vec<(Option<Symbol>, CharacterSet)>,
}

pub(crate) fn build_tables(
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    simple_aliases: &AliasMap,
    variable_info: &[VariableInfo],
    inlines: &InlinedProductionMap,
    str_pool: &StrPool,
    diagnostics: &mut Vec<Diagnostic>,
) -> BuildTableResult<Tables> {
    let item_key_map = ItemKeyMap::new(syntax_grammar, str_pool)?;
    let item_set_builder =
        ParseItemSetBuilder::new(syntax_grammar, lexical_grammar, inlines, &item_key_map)?;
    let following_tokens =
        get_following_tokens(syntax_grammar, lexical_grammar, &item_set_builder)?;
    let mut parse_table = build_parse_table(
        syntax_grammar,
        lexical_grammar,
        item_set_builder,
        variable_info,
        str_pool,
        diagnostics,
    )?;
    let token_conflict_map = TokenConflictMap::new(lexical_grammar, &following_tokens)?;
    let coincident_token_index =
        CoincidentTokenIndex::new(&parse_table, lexical_grammar, syntax_grammar.word_token)?;
    let keywords = identify_keywords(
        lexical_grammar,
        syntax_grammar.word_token,
        &token_conflict_map,
        &coincident_token_index,
    )?;
    populate_error_state(
        &mut parse_table,
        syntax_grammar,
        lexical_grammar,
        &coincident_token_index,
        &token_conflict_map,
        &keywords,
    )?;
    populate_used_symbols(&mut parse_table, syntax_grammar, lexical_grammar)?;
    let mut parse_table = ActionListPool::intern_table(parse_table);
    minimize_parse_table(
        &mut parse_table,
        syntax_grammar,
        lexical_grammar,
        simple_aliases,
        &token_conflict_map,
        &keywords,
    )?;
    let lex_tables = build_lex_table(
        &mut parse_table,
        syntax_grammar,
        lexical_grammar,
        &keywords,
        &coincident_token_index,
        &token_conflict_map,
    )?;
    populate_external_lex_states(&mut parse_table, syntax_grammar)?;
    mark_fragile_tokens(&mut parse_table, &token_conflict_map)?;
    parse_table
        .action_lists
        .canonicalize(&mut parse_table.states)?;

    if parse_table.states.len() > u16::MAX as usize {
        Err(ParseTableBuilderError::StateCount(parse_table.states.len()))?;
    }

    Ok(Tables {
        parse_table,
        main_lex_table: lex_tables.main_lex_table,
        keyword_lex_table: lex_tables.keyword_lex_table,
        large_character_sets: lex_tables.large_character_sets,
    })
}

fn get_following_tokens(
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    builder: &ParseItemSetBuilder,
) -> InternalResult<Vec<TokenSet>> {
    let n_terminals = lexical_grammar.variables.len();
    let n_externals = syntax_grammar.external_tokens.len();
    let mut result = vec![TokenSet::with_capacity(n_terminals, n_externals); n_terminals];
    let all_tokens = TokenSet::all_terminals(n_terminals);
    for production in &syntax_grammar.productions {
        let steps = syntax_grammar
            .steps
            .part(production.step_range(), "step of a production")?;
        for (left, right) in steps.iter().zip(steps.iter().skip(1)) {
            let left_tokens = builder.last_set(left.symbol())?;
            let right_tokens = builder.first_set(right.symbol())?;
            let right_reserved_tokens = builder.reserved_first_set(right.symbol())?;
            for left_token in left_tokens.terminals() {
                let following = result.at_mut(left_token.index, "token")?;
                following.insert_all_terminals(right_tokens);
                if let Some(reserved_tokens) = right_reserved_tokens {
                    following.insert_all_terminals(reserved_tokens);
                }
            }
        }
    }
    for extra in &syntax_grammar.extra_symbols {
        if extra.is_terminal() {
            for entry in &mut result {
                entry.insert(*extra)?;
            }
            *result.at_mut(extra.index, "token")? = all_tokens.clone();
        }
    }
    Ok(result)
}

fn populate_error_state(
    parse_table: &mut ParseTable<ParseTableEntry>,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    coincident_token_index: &CoincidentTokenIndex,
    token_conflict_map: &TokenConflictMap,
    keywords: &TokenSet,
) -> InternalResult<()> {
    let state = parse_table.states.at_mut(0u32, "state")?;
    let n = lexical_grammar.variables.len();

    // First identify the *conflict-free tokens*: tokens that do not overlap with
    // any other token in any way, besides matching exactly the same string.
    let mut conflict_free_tokens = TokenSet::new();
    for i in 0..n {
        let conflicts_with_other_tokens = try_any(0..n, |j| {
            Ok(j != i
                && !coincident_token_index.contains(Symbol::terminal(i), Symbol::terminal(j))?
                && token_conflict_map.does_match_shorter_or_longer(i, j)?)
        })?;
        if !conflicts_with_other_tokens {
            conflict_free_tokens.insert_terminal(i);
        }
    }

    let recover_entry = ParseTableEntry {
        reusable: false,
        actions: ActionList::One(ParseAction::Recover),
    };

    // Exclude from the error-recovery state any token that conflicts with one of
    // the *conflict-free tokens* identified above.
    for i in 0..n {
        let symbol = Symbol::terminal(i);
        if !conflict_free_tokens.contains(symbol)
            && !keywords.contains(symbol)
            && syntax_grammar.word_token != Some(symbol)
            && try_any(conflict_free_tokens.iter(), |t| {
                Ok(!coincident_token_index.contains(symbol, t)?
                    && token_conflict_map.does_conflict(symbol.index as usize, t.index as usize)?)
            })?
        {
            continue;
        }

        state
            .terminal_entries
            .entry(symbol)
            .or_insert_with(|| recover_entry.clone());
    }

    for (i, external_token) in syntax_grammar.external_tokens.iter().enumerate() {
        if external_token.corresponding_internal_token.is_none() {
            state
                .terminal_entries
                .entry(Symbol::external(i))
                .or_insert_with(|| recover_entry.clone());
        }
    }

    state.terminal_entries.insert(Symbol::end(), recover_entry);
    Ok(())
}

fn populate_used_symbols(
    parse_table: &mut ParseTable<ParseTableEntry>,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
) -> InternalResult<()> {
    let mut terminal_usages = vec![false; lexical_grammar.variables.len()];
    let mut non_terminal_usages = vec![false; syntax_grammar.variables.len()];
    let mut external_usages = vec![false; syntax_grammar.external_tokens.len()];
    for state in &parse_table.states {
        for symbol in state.terminal_entries.keys() {
            match symbol.kind {
                SymbolType::Terminal => *terminal_usages.at_mut(symbol.index, "token")? = true,
                SymbolType::External => {
                    *external_usages.at_mut(symbol.index, "external token")? = true;
                }
                _ => {}
            }
        }
        for symbol in state.nonterminal_entries.keys() {
            *non_terminal_usages.at_mut(symbol.index, "rule")? = true;
        }
    }
    parse_table.symbols.push(Symbol::end());
    for (i, value) in terminal_usages.into_iter().enumerate() {
        if value {
            // Assign the grammar's word token a low numerical index. This ensures that
            // it can be stored in a subtree with no heap allocations, even for grammars with
            // very large numbers of tokens. This is an optimization, but it's also important to
            // ensure that a subtree's symbol can be successfully reassigned to the word token
            // without having to move the subtree to the heap.
            // See https://github.com/tree-sitter/tree-sitter/issues/258
            if syntax_grammar.word_token == Some(Symbol::terminal(i)) {
                parse_table.symbols.insert(1, Symbol::terminal(i));
            } else {
                parse_table.symbols.push(Symbol::terminal(i));
            }
        }
    }
    for (i, value) in external_usages.into_iter().enumerate() {
        if value {
            parse_table.symbols.push(Symbol::external(i));
        }
    }
    for (i, value) in non_terminal_usages.into_iter().enumerate() {
        if value {
            parse_table.symbols.push(Symbol::non_terminal(i));
        }
    }
    Ok(())
}

fn populate_external_lex_states(
    parse_table: &mut ParseTable,
    syntax_grammar: &SyntaxGrammar,
) -> InternalResult<()> {
    let mut external_tokens_by_corresponding_internal_token = FxHashMap::default();
    for (i, external_token) in syntax_grammar.external_tokens.iter().enumerate() {
        if let Some(symbol) = external_token.corresponding_internal_token {
            external_tokens_by_corresponding_internal_token.insert(symbol.index, i);
        }
    }

    let ParseTable {
        states,
        external_lex_states,
        ..
    } = parse_table;
    // Ensure that external lex state 0 represents the absence of any
    // external tokens.
    external_lex_states.push(TokenSet::new());

    for state in states {
        let mut external_tokens = TokenSet::new();
        for token in state.terminal_entries.keys() {
            if token.is_external() {
                external_tokens.insert(*token)?;
            } else if token.is_terminal()
                && let Some(index) =
                    external_tokens_by_corresponding_internal_token.get(&token.index)
            {
                external_tokens.insert(Symbol::external(*index))?;
            }
        }

        state.external_lex_state_id = external_lex_states
            .iter()
            .position(|tokens| *tokens == external_tokens)
            .unwrap_or_else(|| {
                external_lex_states.push(external_tokens);
                external_lex_states.len() - 1
            }) as u32;
    }
    Ok(())
}

fn identify_keywords(
    lexical_grammar: &LexicalGrammar,
    word_token: Option<Symbol>,
    token_conflict_map: &TokenConflictMap,
    coincident_token_index: &CoincidentTokenIndex,
) -> InternalResult<TokenSet> {
    let word_token = match word_token {
        Some(token) if token.is_terminal() => token,
        // An external token has no lexical rule to compare with keywords.
        Some(Symbol {
            kind: SymbolType::External,
            ..
        })
        | None => return Ok(TokenSet::new()),
        // Token extraction rejects a non-terminal word token.
        Some(_) => return Err(InternalError::Broken("the word token is not a token")),
    };
    let mut cursor = NfaCursor::new(&lexical_grammar.nfa);

    // First find all of the candidate keyword tokens: tokens that start with
    // letters or underscore and can match the same string as a word token.
    let word = word_token.index as usize;
    let mut keyword_candidates = TokenSet::new();
    for (i, variable) in lexical_grammar.variables.iter().enumerate() {
        cursor.reset(vec![variable.start_state])?;
        if all_chars_are_alphabetical(&cursor)
            && token_conflict_map.does_match_same_string(i, word)?
            && !token_conflict_map.does_match_different_string(i, word)?
        {
            keyword_candidates.insert_terminal(i);
        }
    }

    // Exclude keyword candidates that shadow another keyword candidate.
    let mut keywords = TokenSet::new();
    for token in keyword_candidates.iter() {
        let shadows_another = try_any(keyword_candidates.iter(), |other_token| {
            Ok(other_token != token
                && token_conflict_map
                    .does_match_same_string(other_token.index as usize, token.index as usize)?)
        })?;
        if !shadows_another {
            keywords.insert(token)?;
        }
    }

    // Exclude keyword candidates for which substituting the keyword capture
    // token would introduce new lexical conflicts with other tokens.
    let mut result = TokenSet::new();
    for token in keywords.iter() {
        let adds_conflicts = try_any(0..lexical_grammar.variables.len(), |other_index| {
            // If the word token was already valid in every state containing
            // this keyword candidate, then substituting the word token won't
            // introduce any new lexical conflicts.
            Ok(!keyword_candidates.contains_terminal(other_index)
                && !coincident_token_index
                    .all_coincident_states_have_word(token, Symbol::terminal(other_index))?
                && !token_conflict_map.has_same_conflict_status(
                    token.index as usize,
                    word,
                    other_index,
                )?)
        })?;
        if !adds_conflicts {
            result.insert(token)?;
        }
    }
    Ok(result)
}

fn mark_fragile_tokens(
    parse_table: &mut ParseTable,
    token_conflict_map: &TokenConflictMap,
) -> InternalResult<()> {
    let mut valid_terminal_indices = Vec::new();
    for state in &mut parse_table.states {
        valid_terminal_indices.clear();
        for token in state.terminal_entries.keys() {
            if token.is_terminal() {
                valid_terminal_indices.push(token.index);
            }
        }
        for (token, id) in &mut state.terminal_entries {
            if token.is_terminal()
                && try_any(&valid_terminal_indices, |&i| {
                    token_conflict_map.does_overlap(i as usize, token.index as usize)
                })?
            {
                id.set_reusable(false);
            }
        }
    }
    Ok(())
}

fn all_chars_are_alphabetical(cursor: &NfaCursor) -> bool {
    cursor.transition_chars().all(|(chars, is_sep)| {
        if is_sep {
            true
        } else {
            chars.chars().all(|c| c.is_alphabetic() || c == '_')
        }
    })
}
