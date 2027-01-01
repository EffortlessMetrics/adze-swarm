use std::{cmp::Ordering, mem};

use rustc_hash::{FxHashMap, FxHashSet};

use super::token_conflicts::TokenConflictMap;
use crate::tree_sitter_tables::{
    bitvec::BitMatrix,
    dedup::split_state_id_groups,
    grammars::{LexicalGrammar, SyntaxGrammar, VariableType},
    lookup::{InternalError, InternalResult, Lookup, try_any},
    rules::{AliasMap, Symbol, SymbolType, TokenSet},
    tables::{
        ActionList, ActionListId, GotoAction, ParseAction, ParseState, ParseStateId, ParseTable,
    },
};

/// Index into [`SyntaxGrammar::variables`]. All nonterminal [`Symbol`]s share
/// the same `kind`, so storing the index alone is sufficient for ordering.
type NonterminalIndex = u32;

/// A [`Symbol`] packed into a `u64` for O(1) sort-key comparison.
///
/// Layout: high 3 bits = `kind` discriminant (5 variants fit in 3 bits), low 61 bits = `index`.
/// This preserves [`Symbol`]'s derived [`Ord`] ordering (kind first, then index) as a single
/// integer comparison, and halves each entry's size vs storing a full `(Symbol, _)` tuple.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SymbolKey(u64);

const KEY_TAG_SHIFT: u32 = 61;
const KEY_INDEX_MASK: u64 = (1u64 << KEY_TAG_SHIFT) - 1;

impl SymbolKey {
    #[inline]
    fn new(sym: Symbol) -> Self {
        debug_assert!(
            u64::from(sym.index) <= KEY_INDEX_MASK,
            "symbol index too large"
        );
        Self((sym.kind as u64) << KEY_TAG_SHIFT | u64::from(sym.index))
    }

    #[inline]
    const fn symbol(self) -> Symbol {
        let kind = match self.0 >> KEY_TAG_SHIFT {
            0 => SymbolType::External,
            1 => SymbolType::End,
            2 => SymbolType::EndOfNonTerminalExtra,
            3 => SymbolType::Terminal,
            _ => SymbolType::NonTerminal,
        };
        Symbol {
            kind,
            index: self.index(),
        }
    }

    #[inline]
    const fn index(self) -> u32 {
        (self.0 & KEY_INDEX_MASK) as u32
    }

    #[inline]
    #[expect(dead_code)]
    const fn is_terminal(self) -> bool {
        (self.0 >> KEY_TAG_SHIFT) == SymbolType::Terminal as u64
    }

    #[inline]
    #[expect(dead_code)]
    const fn is_non_terminal(self) -> bool {
        (self.0 >> KEY_TAG_SHIFT) == SymbolType::NonTerminal as u64
    }
}

pub(crate) fn minimize_parse_table(
    parse_table: &mut ParseTable,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    simple_aliases: &AliasMap,
    token_conflict_map: &TokenConflictMap,
    keywords: &TokenSet,
) -> InternalResult<()> {
    let mut minimizer = Minimizer {
        parse_table,
        syntax_grammar,
        lexical_grammar,
        token_conflict_map,
        keywords,
        has_reserved_words: syntax_grammar
            .reserved_word_sets
            .iter()
            .any(|set| !set.is_empty()),
        simple_aliases,
    };
    minimizer.merge_compatible_states()?;
    minimizer.remove_unit_reductions()?;
    minimizer.remove_unused_states()?;
    minimizer.reorder_states_by_descending_size()
}

/// Bits precomputed for `token_conflicts`, all with one column for each terminal.
struct ConflictBits {
    /// Per state: which terminals have entries
    state_terminals: BitMatrix,
    /// Per token: which terminals it lexically conflicts with
    conflicts: BitMatrix,
    /// One row, the keyword set.
    keywords: BitMatrix,
    /// One row, the tokens that are also external tokens.
    internal_external: BitMatrix,
}

struct Minimizer<'a> {
    parse_table: &'a mut ParseTable,
    syntax_grammar: &'a SyntaxGrammar,
    lexical_grammar: &'a LexicalGrammar,
    token_conflict_map: &'a TokenConflictMap,
    keywords: &'a TokenSet,
    has_reserved_words: bool,
    simple_aliases: &'a AliasMap,
}

impl Minimizer<'_> {
    fn remove_unit_reductions(&mut self) -> InternalResult<()> {
        let mut aliased_symbols = FxHashSet::default();
        for i in 0..self.syntax_grammar.variables.len() {
            for production in self.syntax_grammar.variable_productions(i)? {
                for step in production?.steps {
                    if step.alias().is_some() {
                        aliased_symbols.insert(step.symbol());
                    }
                }
            }
        }

        let mut unit_reduction_symbols_by_state = FxHashMap::default();
        for (i, state) in self.parse_table.states.iter().enumerate() {
            if state.has_eof_gated_reduce {
                continue;
            }
            let mut only_unit_reductions = true;
            let mut unit_reduction_symbol = None;
            for (_, id) in &state.terminal_entries {
                for action in self.parse_table.action_lists.get(*id)? {
                    match action {
                        ParseAction::ShiftExtra => continue,
                        ParseAction::Reduce {
                            child_count: 1,
                            production_id: 0,
                            symbol,
                            ..
                        } if !self.simple_aliases.contains_key(symbol)
                            && !self.syntax_grammar.supertype_symbols.contains(symbol)
                            && !self.syntax_grammar.extra_symbols.contains(symbol)
                            && !aliased_symbols.contains(symbol)
                            && self.syntax_grammar.variable(symbol.index)?.kind
                                != VariableType::Named
                            && (unit_reduction_symbol.is_none()
                                || unit_reduction_symbol == Some(symbol)) =>
                        {
                            unit_reduction_symbol = Some(symbol);
                            continue;
                        }
                        _ => {}
                    }
                    only_unit_reductions = false;
                    break;
                }

                if !only_unit_reductions {
                    break;
                }
            }

            if let Some(symbol) = unit_reduction_symbol
                && only_unit_reductions
            {
                unit_reduction_symbols_by_state.insert(i as u32, *symbol);
            }
        }

        if unit_reduction_symbols_by_state.is_empty() {
            return Ok(());
        }

        let mut action_list_ids = FxHashMap::default();
        let ParseTable {
            states,
            action_lists,
            ..
        } = &mut *self.parse_table;
        for state in states {
            let mut done = false;
            while !done {
                done = true;
                state.update_nonterminal_references(|other_state_id, state| {
                    let Some(symbol) = unit_reduction_symbols_by_state.get(&other_state_id) else {
                        return Ok(other_state_id);
                    };
                    done = false;
                    Ok(match state.nonterminal_entries.get(symbol) {
                        Some(GotoAction::Goto(state_id)) => *state_id,
                        _ => other_state_id,
                    })
                })?;

                for id in state.terminal_entries.values_mut() {
                    let mut actions = ActionList::from_slice(action_lists.get(*id)?);
                    let mut changed = false;
                    for action in &mut *actions {
                        // A Shift onto a unit-reduction state (one whose only action reduces a
                        // single `symbol`) can skip it. Shift then reduce then goto is equivalent
                        // to shifting straight to the the goto target for `symbol` in this case.
                        if let ParseAction::Shift { state: target, .. } = action
                            && let Some(symbol) = unit_reduction_symbols_by_state.get(target)
                            && let Some(GotoAction::Goto(new_target)) =
                                state.nonterminal_entries.get(symbol)
                            && *new_target != *target
                        {
                            *target = *new_target;
                            changed = true;
                            done = false;
                        }
                    }
                    if changed {
                        let index = action_lists.intern(&mut action_list_ids, actions);
                        *id = ActionListId::new(index, id.reusable());
                    }
                }
            }
        }
        Ok(())
    }

    fn merge_compatible_states(&mut self) -> InternalResult<()> {
        let core_count = 1 + self
            .parse_table
            .states
            .iter()
            .map(|state| state.core_id)
            .max()
            .ok_or(InternalError::Broken("the parser has no states"))?;

        // Initially group the states by their parse item set core.
        let mut group_ids_by_state_id = Vec::with_capacity(self.parse_table.states.len());
        // Pre-allocate for the maximum possible number of groups (one per state) to
        // avoid reallocs as split_state_id_groups pushes new groups.
        let mut state_ids_by_group_id = Vec::with_capacity(self.parse_table.states.len());
        state_ids_by_group_id.resize(core_count as usize, Vec::new());
        for (i, state) in self.parse_table.states.iter().enumerate() {
            state_ids_by_group_id
                .at_mut(state.core_id, "group of states")?
                .push(i as u32);
            group_ids_by_state_id.push(state.core_id);
        }

        // Precompute sorted terminal entry references for merge-join in states_conflict.
        // entry_maps[state_id][i] = (symbol_key, action_list_id). Keys are packed u64s
        // (symbol_key) for easy comparison.
        let entry_maps = self
            .parse_table
            .states
            .iter()
            .map(|state| {
                let mut entries = state
                    .terminal_entries
                    .iter()
                    .map(|(sym, id)| (SymbolKey::new(*sym), *id))
                    .collect::<Vec<(SymbolKey, ActionListId)>>();
                entries.sort_unstable_by_key(|&(key, _)| key);
                entries
            })
            .collect::<Vec<_>>();

        // Precompute word-aligned bitsets so `token_conflicts` can test a candidate
        // token against a whole state's terminals.
        //   - per state: which terminal indices have entries
        //   - per token: which terminal indices it lexically conflicts with
        //   - the keyword set as bits
        let n_terminals = self.lexical_grammar.variables.len();
        let mut bits = ConflictBits {
            state_terminals: BitMatrix::new(self.parse_table.states.len(), n_terminals),
            conflicts: BitMatrix::new(n_terminals, n_terminals),
            keywords: BitMatrix::new(1, n_terminals),
            internal_external: BitMatrix::new(1, n_terminals),
        };
        for (s, state) in self.parse_table.states.iter().enumerate() {
            for symbol in state.terminal_entries.keys() {
                if symbol.is_terminal() {
                    bits.state_terminals.insert(s, symbol.index as usize)?;
                }
            }
        }
        for i in 0..n_terminals {
            for j in 0..n_terminals {
                if self.token_conflict_map.does_conflict(i, j)? {
                    bits.conflicts.insert(i, j)?;
                }
            }
        }
        for symbol in self.keywords.terminals() {
            bits.keywords.insert(0, symbol.index as usize)?;
        }
        for external in &self.syntax_grammar.external_tokens {
            if let Some(token) = external.corresponding_internal_token {
                bits.internal_external.insert(0, token.index as usize)?;
            }
        }

        split_state_id_groups(
            &self.parse_table.states,
            &mut state_ids_by_group_id,
            &mut group_ids_by_state_id,
            0,
            |left, right, groups| self.states_conflict(left, right, groups, &entry_maps, &bits),
        )?;

        // Precompute per-state sorted shift actions and nonterminal goto actions.
        // State actions are stable across loop iterations; only group assignments change.
        // Keys are packed u64s (symbol_key) for single-instruction comparison.
        let shift_maps = self
            .parse_table
            .states
            .iter()
            .map(|state| {
                let mut shifts = Vec::<(SymbolKey, ParseStateId)>::new();
                for (sym, entry) in &state.terminal_entries {
                    let action = self.parse_table.action_lists.get(*entry)?.last();
                    if let Some(ParseAction::Shift { state: s, .. }) = action {
                        shifts.push((SymbolKey::new(*sym), *s));
                    }
                }
                shifts.sort_unstable_by_key(|&(key, _)| key);
                Ok(shifts)
            })
            .collect::<InternalResult<Vec<_>>>()?;

        // Store only the symbol index: all nonterminal entries share the same kind,
        // so index alone is sufficient for sorting and comparison.
        let nonterminal_maps = self
            .parse_table
            .states
            .iter()
            .map(|state| {
                let mut entries = state
                    .nonterminal_entries
                    .iter()
                    .map(|(sym, action)| (sym.index, *action))
                    .collect::<Vec<(NonterminalIndex, GotoAction)>>();
                entries.sort_unstable_by_key(|&(idx, _)| idx);
                entries
            })
            .collect::<Vec<_>>();

        while split_state_id_groups(
            &self.parse_table.states,
            &mut state_ids_by_group_id,
            &mut group_ids_by_state_id,
            0,
            |left, right, groups| {
                self.state_successors_differ(left, right, groups, &shift_maps, &nonterminal_maps)
            },
        )? {}

        let group_of = |state: u32| {
            state_ids_by_group_id
                .iter()
                .position(|group| group.contains(&state))
                .ok_or(InternalError::Broken(
                    "the parser has no error state or no start state",
                ))
        };
        let error_group_index = group_of(0)?;
        let start_group_index = group_of(1)?;
        state_ids_by_group_id.swap(error_group_index, 0);
        state_ids_by_group_id.swap(start_group_index, 1);

        // Create a list of new parse states: one state for each group of old states.
        let mut new_states = Vec::with_capacity(state_ids_by_group_id.len());
        for state_ids in &state_ids_by_group_id {
            // Initialize the new state based on the first old state in the group.
            let Some((first_state_id, other_state_ids)) = state_ids.split_first() else {
                return Err(InternalError::Broken("a group of states is empty"));
            };
            let old_states = &mut self.parse_table.states;
            let mut parse_state = mem::take(old_states.at_mut(*first_state_id, "state")?);

            // Extend the new state with all of the actions from the other old states
            // in the group.
            for state_id in other_state_ids {
                let other_parse_state = mem::take(old_states.at_mut(*state_id, "state")?);

                parse_state.has_eof_gated_reduce |= other_parse_state.has_eof_gated_reduce;
                parse_state
                    .terminal_entries
                    .extend(other_parse_state.terminal_entries);
                parse_state
                    .nonterminal_entries
                    .extend(other_parse_state.nonterminal_entries);
                parse_state
                    .reserved_words
                    .insert_all(&other_parse_state.reserved_words);
                for &symbol in parse_state.terminal_entries.keys() {
                    parse_state.reserved_words.remove(symbol);
                }
            }

            // Update the new state's outgoing references using the new grouping.
            parse_state.update_nonterminal_references(|state_id, _| {
                group_ids_by_state_id.at(state_id, "state").copied()
            })?;
            new_states.push(parse_state);
        }

        self.parse_table.states = new_states;
        self.parse_table
            .remap_terminal_references(|id| group_ids_by_state_id.at(id, "state").copied())
    }

    /// Whether merging would newly reserve a word that one state accepts as an identifier.
    fn reserved_words_conflict(&self, state1: &ParseState, state2: &ParseState) -> bool {
        let Some(word_token) = self.syntax_grammar.word_token else {
            return false;
        };
        if state1.reserved_words == state2.reserved_words {
            return false;
        }

        let introduces_reserved_word = |state: &ParseState, other: &ParseState| {
            for token in other.reserved_words.iter() {
                if !state.reserved_words.contains(token)
                    && !state.terminal_entries.contains_key(&token)
                    && !other.terminal_entries.contains_key(&token)
                {
                    return true;
                }
            }
            false
        };

        let accepts_word1 = state1.terminal_entries.contains_key(&word_token);
        if accepts_word1 && introduces_reserved_word(state1, state2) {
            return true;
        }

        let accepts_word2 = state2.terminal_entries.contains_key(&word_token);
        accepts_word2 && introduces_reserved_word(state2, state1)
    }

    fn states_conflict(
        &self,
        state1: &ParseState,
        state2: &ParseState,
        group_ids_by_state_id: &[ParseStateId],
        entry_maps: &[Vec<(SymbolKey, ActionListId)>],
        bits: &ConflictBits,
    ) -> InternalResult<bool> {
        if self.has_reserved_words && self.reserved_words_conflict(state1, state2) {
            return Ok(true);
        }

        let entries1 = entry_maps.at(state1.id, "state")?;
        let entries2 = entry_maps.at(state2.id, "state")?;
        try_any(merge(entries1, entries2), |(key, entry1, entry2)| {
            let token = key.symbol();
            match (entry1, entry2) {
                (Some(entry1), Some(entry2)) => {
                    self.entries_conflict(entry1, entry2, group_ids_by_state_id)
                }
                (Some(_), None) => self.token_conflicts(state2, bits, token),
                _ => self.token_conflicts(state1, bits, token),
            }
        })
    }

    fn state_successors_differ(
        &self,
        state1: &ParseState,
        state2: &ParseState,
        group_ids_by_state_id: &[ParseStateId],
        shift_maps: &[Vec<(SymbolKey, ParseStateId)>],
        nonterminal_maps: &[Vec<(NonterminalIndex, GotoAction)>],
    ) -> InternalResult<bool> {
        let differ = |state1: ParseStateId, state2: ParseStateId| {
            let group1 = group_ids_by_state_id.at(state1, "state")?;
            let group2 = group_ids_by_state_id.at(state2, "state")?;
            Ok(group1 != group2)
        };
        let shifts1 = shift_maps.at(state1.id, "state")?;
        let shifts2 = shift_maps.at(state2.id, "state")?;
        let shifts_differ = try_any(merge(shifts1, shifts2), |(_, next1, next2)| {
            match (next1, next2) {
                (Some(s1), Some(s2)) => differ(s1, s2),
                _ => Ok(false),
            }
        })?;
        if shifts_differ {
            return Ok(true);
        }
        let nonterms1 = nonterminal_maps.at(state1.id, "state")?;
        let nonterms2 = nonterminal_maps.at(state2.id, "state")?;
        try_any(merge(nonterms1, nonterms2), |(_, next1, next2)| {
            match (next1, next2) {
                (Some(GotoAction::Goto(s1)), Some(GotoAction::Goto(s2))) => differ(s1, s2),
                (Some(action1), Some(action2)) => Ok(action1 != action2),
                _ => Ok(false),
            }
        })
    }

    fn entries_conflict(
        &self,
        id1: ActionListId,
        id2: ActionListId,
        group_ids_by_state_id: &[ParseStateId],
    ) -> InternalResult<bool> {
        // To be compatible, entries need to have the same actions.
        if id1.index() == id2.index() {
            return Ok(false);
        }
        let actions1 = self.parse_table.action_lists.get(id1)?;
        let actions2 = self.parse_table.action_lists.get(id2)?;
        if actions1.len() != actions2.len() {
            return Ok(true);
        }

        for (action1, action2) in actions1.iter().zip(actions2.iter()) {
            // Two shift actions are equivalent if their destinations are in the same group.
            if let (
                ParseAction::Shift {
                    state: s1,
                    is_repetition: is_repetition1,
                },
                ParseAction::Shift {
                    state: s2,
                    is_repetition: is_repetition2,
                },
            ) = (action1, action2)
            {
                let group1 = group_ids_by_state_id.at(*s1, "state")?;
                let group2 = group_ids_by_state_id.at(*s2, "state")?;
                if group1 == group2 && is_repetition1 == is_repetition2 {
                    continue;
                }

                return Ok(true);
            } else if action1 != action2 {
                return Ok(true);
            }
        }

        Ok(false)
    }

    #[inline]
    fn token_conflicts(
        &self,
        right_state: &ParseState,
        bits: &ConflictBits,
        new_token: Symbol,
    ) -> InternalResult<bool> {
        if new_token == Symbol::end_of_nonterminal_extra() {
            return Ok(true);
        }

        // Do not add external tokens; they could conflict lexically with any of the state's
        // existing lookahead tokens.
        if new_token.is_external() {
            return Ok(true);
        }

        if right_state.reserved_words.contains(new_token) {
            return Ok(false);
        }

        // Do not add tokens which are both internal and external. Their validity could
        // influence the behavior of the external scanner. `bits.internal_external` is
        // indexed by terminal index only, so gate on the kind
        if new_token.is_terminal()
            && bits
                .internal_external
                .contains(0, new_token.index as usize)?
        {
            return Ok(true);
        }

        let word_token = self.syntax_grammar.word_token;
        let new_token_is_word = word_token == Some(new_token);
        let new_token_is_keyword = word_token.is_some() && self.keywords.contains(new_token);
        // Do not add a token if it conflicts with an existing token. Test the candidate's
        // conflict row against the state's terminal bits, masking out the word/keyword
        // exemptions.
        let conflicts = bits.conflicts.row(new_token.index as usize)?;
        let right_terminals = bits.state_terminals.row(right_state.id as usize)?;
        let keywords = bits.keywords.row(0)?;
        let words = conflicts.iter().zip(right_terminals).zip(keywords);
        for (w, ((&conflicts, &terminals), &keywords)) in words.enumerate() {
            let mut candidates = terminals & conflicts;
            if new_token_is_keyword
                && let Some(word) = word_token
                && word.is_terminal()
                && word.index as usize / 64 == w
            {
                candidates &= !(1u64 << (word.index as usize % 64));
            }
            if new_token_is_word {
                candidates &= !keywords;
            }
            if candidates != 0 {
                return Ok(true);
            }
        }

        Ok(false)
    }

    fn remove_unused_states(&mut self) -> InternalResult<()> {
        let ParseTable {
            states,
            action_lists,
            ..
        } = &mut *self.parse_table;
        // States 0 (the error state) and 1 (the start state) are always used.
        let mut is_used = (0..states.len()).map(|id| id <= 1).collect::<Vec<_>>();
        for state in states.iter() {
            state.for_each_referenced_state(action_lists, |referenced_state| {
                *is_used.at_mut(referenced_state, "state")? = true;
                Ok(())
            })?;
        }
        let mut next_id = 0;
        let new_ids = is_used
            .iter()
            .map(|&is_used| {
                let id = next_id;
                next_id += u32::from(is_used);
                id
            })
            .collect::<Vec<u32>>();
        let mut used = is_used.into_iter();
        states.retain(|_| used.next() == Some(true));
        for state in states {
            state.update_nonterminal_references(|id, _| new_ids.at(id, "state").copied())?;
        }
        self.parse_table
            .remap_terminal_references(|id| new_ids.at(id, "state").copied())
    }

    fn reorder_states_by_descending_size(&mut self) -> InternalResult<()> {
        // Get a mapping of old state index -> new_state_index
        let mut old_ids_by_new_id = self
            .parse_table
            .states
            .iter()
            .enumerate()
            .map(|(i, state)| {
                // Don't change states 0 (the error state) or 1 (the start state).
                // Reorder all the other states by descending symbol count.
                let size = state.terminal_entries.len() + state.nonterminal_entries.len();
                let key = if i <= 1 {
                    i32::MIN + i as i32
                } else {
                    -(size as i32)
                };
                (key, i as u32)
            })
            .collect::<Vec<_>>();
        old_ids_by_new_id.sort_unstable_by_key(|(key, _)| *key);

        // Get the inverse mapping
        let mut new_ids_by_old_id = vec![0; old_ids_by_new_id.len()];
        for (id, (_, old_id)) in old_ids_by_new_id.iter().enumerate() {
            *new_ids_by_old_id.at_mut(*old_id, "state")? = id as u32;
        }

        // Reorder the parse states and update their references to reflect
        // the new ordering.
        self.parse_table.states = old_ids_by_new_id
            .iter()
            .map(|(_, old_id)| {
                let mut state = mem::take(self.parse_table.states.at_mut(*old_id, "state")?);
                state.update_nonterminal_references(|id, _| {
                    new_ids_by_old_id.at(id, "state").copied()
                })?;
                Ok(state)
            })
            .collect::<InternalResult<_>>()?;
        self.parse_table
            .remap_terminal_references(|id| new_ids_by_old_id.at(id, "state").copied())
    }
}

/// Go through two lists that are sorted by key. Keys in both of them come once.
fn merge<'a, K: Ord + Copy, V: Copy>(
    left: &'a [(K, V)],
    right: &'a [(K, V)],
) -> impl Iterator<Item = (K, Option<V>, Option<V>)> + 'a {
    let mut left = left.iter().copied().peekable();
    let mut right = right.iter().copied().peekable();
    std::iter::from_fn(move || {
        let order = match (left.peek(), right.peek()) {
            (Some((a, _)), Some((b, _))) => a.cmp(b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => return None,
        };
        let a = if order.is_le() { left.next() } else { None };
        let b = if order.is_ge() { right.next() } else { None };
        let (key, _) = a.or(b)?;
        Some((key, a.map(|(_, v)| v), b.map(|(_, v)| v)))
    })
}
