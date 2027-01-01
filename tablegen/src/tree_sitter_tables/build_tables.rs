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
    let item_key_map = ItemKeyMap::new(syntax_grammar, str_pool);
    let item_set_builder =
        ParseItemSetBuilder::new(syntax_grammar, lexical_grammar, inlines, &item_key_map);
    let following_tokens = get_following_tokens(syntax_grammar, lexical_grammar, &item_set_builder);
    let mut parse_table = build_parse_table(
        syntax_grammar,
        lexical_grammar,
        item_set_builder,
        variable_info,
        str_pool,
        diagnostics,
    )?;
    let token_conflict_map = TokenConflictMap::new(lexical_grammar, &following_tokens);
    let coincident_token_index =
        CoincidentTokenIndex::new(&parse_table, lexical_grammar, syntax_grammar.word_token);
    let keywords = identify_keywords(
        lexical_grammar,
        syntax_grammar.word_token,
        &token_conflict_map,
        &coincident_token_index,
    );
    populate_error_state(
        &mut parse_table,
        syntax_grammar,
        lexical_grammar,
        &coincident_token_index,
        &token_conflict_map,
        &keywords,
    );
    populate_used_symbols(&mut parse_table, syntax_grammar, lexical_grammar);
    let mut parse_table = ActionListPool::intern_table(parse_table);
    minimize_parse_table(
        &mut parse_table,
        syntax_grammar,
        lexical_grammar,
        simple_aliases,
        &token_conflict_map,
        &keywords,
    );
    let lex_tables = build_lex_table(
        &mut parse_table,
        syntax_grammar,
        lexical_grammar,
        &keywords,
        &coincident_token_index,
        &token_conflict_map,
    );
    populate_external_lex_states(&mut parse_table, syntax_grammar);
    mark_fragile_tokens(&mut parse_table, &token_conflict_map);
    parse_table
        .action_lists
        .canonicalize(&mut parse_table.states);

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
) -> Vec<TokenSet> {
    let n_terminals = lexical_grammar.variables.len();
    let n_externals = syntax_grammar.external_tokens.len();
    let mut result = vec![TokenSet::with_capacity(n_terminals, n_externals); n_terminals];
    let all_tokens = (0..result.len())
        .map(Symbol::terminal)
        .collect::<TokenSet>();
    for production in &syntax_grammar.productions {
        let steps = &syntax_grammar.steps[production.step_range()];
        for i in 1..steps.len() {
            let left_tokens = builder.last_set(steps[i - 1].symbol());
            let right_tokens = builder.first_set(steps[i].symbol());
            let right_reserved_tokens = builder.reserved_first_set(steps[i].symbol());
            for left_token in left_tokens.iter() {
                if left_token.is_terminal() {
                    result[left_token.index as usize].insert_all_terminals(right_tokens);
                    if let Some(reserved_tokens) = right_reserved_tokens {
                        result[left_token.index as usize].insert_all_terminals(reserved_tokens);
                    }
                }
            }
        }
    }
    for extra in &syntax_grammar.extra_symbols {
        if extra.is_terminal() {
            for entry in &mut result {
                entry.insert(*extra);
            }
            result[extra.index as usize] = all_tokens.clone();
        }
    }
    result
}

fn populate_error_state(
    parse_table: &mut ParseTable<ParseTableEntry>,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    coincident_token_index: &CoincidentTokenIndex,
    token_conflict_map: &TokenConflictMap,
    keywords: &TokenSet,
) {
    let state = &mut parse_table.states[0];
    let n = lexical_grammar.variables.len();

    // First identify the *conflict-free tokens*: tokens that do not overlap with
    // any other token in any way, besides matching exactly the same string.
    let conflict_free_tokens = (0..n)
        .filter_map(|i| {
            let conflicts_with_other_tokens = (0..n).any(|j| {
                j != i
                    && !coincident_token_index.contains(Symbol::terminal(i), Symbol::terminal(j))
                    && token_conflict_map.does_match_shorter_or_longer(i, j)
            });
            if conflicts_with_other_tokens {
                None
            } else {
                Some(Symbol::terminal(i))
            }
        })
        .collect::<TokenSet>();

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
            && conflict_free_tokens.iter().any(|t| {
                !coincident_token_index.contains(symbol, t)
                    && token_conflict_map.does_conflict(symbol.index as usize, t.index as usize)
            })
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
}

fn populate_used_symbols(
    parse_table: &mut ParseTable<ParseTableEntry>,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
) {
    let mut terminal_usages = vec![false; lexical_grammar.variables.len()];
    let mut non_terminal_usages = vec![false; syntax_grammar.variables.len()];
    let mut external_usages = vec![false; syntax_grammar.external_tokens.len()];
    for state in &parse_table.states {
        for symbol in state.terminal_entries.keys() {
            match symbol.kind {
                SymbolType::Terminal => terminal_usages[symbol.index as usize] = true,
                SymbolType::External => external_usages[symbol.index as usize] = true,
                _ => {}
            }
        }
        for symbol in state.nonterminal_entries.keys() {
            non_terminal_usages[symbol.index as usize] = true;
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
}

fn populate_external_lex_states(parse_table: &mut ParseTable, syntax_grammar: &SyntaxGrammar) {
    let mut external_tokens_by_corresponding_internal_token = FxHashMap::default();
    for (i, external_token) in syntax_grammar.external_tokens.iter().enumerate() {
        if let Some(symbol) = external_token.corresponding_internal_token {
            external_tokens_by_corresponding_internal_token.insert(symbol.index, i);
        }
    }

    // Ensure that external lex state 0 represents the absence of any
    // external tokens.
    parse_table.external_lex_states.push(TokenSet::new());

    for i in 0..parse_table.states.len() {
        let mut external_tokens = TokenSet::new();
        for token in parse_table.states[i].terminal_entries.keys() {
            if token.is_external() {
                external_tokens.insert(*token);
            } else if token.is_terminal()
                && let Some(index) =
                    external_tokens_by_corresponding_internal_token.get(&token.index)
            {
                external_tokens.insert(Symbol::external(*index));
            }
        }

        parse_table.states[i].external_lex_state_id = parse_table
            .external_lex_states
            .iter()
            .position(|tokens| *tokens == external_tokens)
            .unwrap_or_else(|| {
                parse_table.external_lex_states.push(external_tokens);
                parse_table.external_lex_states.len() - 1
            }) as u32;
    }
}

fn identify_keywords(
    lexical_grammar: &LexicalGrammar,
    word_token: Option<Symbol>,
    token_conflict_map: &TokenConflictMap,
    coincident_token_index: &CoincidentTokenIndex,
) -> TokenSet {
    let word_token = match word_token {
        Some(token) if token.is_terminal() => token,
        // An external token has no lexical rule to compare with keywords.
        Some(Symbol {
            kind: SymbolType::External,
            ..
        })
        | None => return TokenSet::new(),
        // INVARIANT: Token extraction rejects a non-terminal word token.
        Some(_) => unreachable!(),
    };
    let mut cursor = NfaCursor::new(&lexical_grammar.nfa, Vec::new());

    // First find all of the candidate keyword tokens: tokens that start with
    // letters or underscore and can match the same string as a word token.
    let keyword_candidates = lexical_grammar
        .variables
        .iter()
        .enumerate()
        .filter_map(|(i, variable)| {
            cursor.reset(vec![variable.start_state]);
            if all_chars_are_alphabetical(&cursor)
                && token_conflict_map.does_match_same_string(i, word_token.index as usize)
                && !token_conflict_map.does_match_different_string(i, word_token.index as usize)
            {
                Some(Symbol::terminal(i))
            } else {
                None
            }
        })
        .collect::<TokenSet>();

    // Exclude keyword candidates that shadow another keyword candidate.
    let keywords = keyword_candidates
        .iter()
        .filter(|token| {
            for other_token in keyword_candidates.iter() {
                if other_token != *token
                    && token_conflict_map
                        .does_match_same_string(other_token.index as usize, token.index as usize)
                {
                    return false;
                }
            }
            true
        })
        .collect::<TokenSet>();

    // Exclude keyword candidates for which substituting the keyword capture
    // token would introduce new lexical conflicts with other tokens.

    keywords
        .iter()
        .filter(|token| {
            for other_index in 0..lexical_grammar.variables.len() {
                if keyword_candidates.contains(Symbol::terminal(other_index)) {
                    continue;
                }

                // If the word token was already valid in every state containing
                // this keyword candidate, then substituting the word token won't
                // introduce any new lexical conflicts.
                if coincident_token_index
                    .all_coincident_states_have_word(*token, Symbol::terminal(other_index))
                {
                    continue;
                }

                if !token_conflict_map.has_same_conflict_status(
                    token.index as usize,
                    word_token.index as usize,
                    other_index,
                ) {
                    return false;
                }
            }

            true
        })
        .collect()
}

fn mark_fragile_tokens(parse_table: &mut ParseTable, token_conflict_map: &TokenConflictMap) {
    let mut valid_terminal_indices = Vec::new();
    for state in &mut parse_table.states {
        valid_terminal_indices.clear();
        for token in state.terminal_entries.keys() {
            if token.is_terminal() {
                valid_terminal_indices.push(token.index);
            }
        }
        for (token, id) in &mut state.terminal_entries {
            if token.is_terminal() {
                for &i in &valid_terminal_indices {
                    if token_conflict_map.does_overlap(i as usize, token.index as usize) {
                        id.set_reusable(false);
                        break;
                    }
                }
            }
        }
    }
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
