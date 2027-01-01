use rustc_hash::{FxHashMap, FxHashSet};

use super::item::{ItemKeyMap, ParseItem, ParseItemSet, ParseItemSetEntry};
use crate::tree_sitter_tables::{
    build_tables::item::{LookaheadSetId, LookaheadSetPool},
    grammars::{InlinedProductionMap, LexicalGrammar, ReservedWordSetId, SyntaxGrammar},
    lookup::{InternalResult, Lookup, for_symbol},
    rules::{Symbol, TokenSet},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TransitiveClosureAddition<'a> {
    item: ParseItem<'a>,
    info: AdditionInfo,
}

/// [`FollowSetInfo`] with an interned lookahead set and word-token membership precomputed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AdditionInfo {
    lookaheads: LookaheadSetId,
    reserved_lookaheads: ReservedWordSetId,
    propagates_lookaheads: bool,
    contains_word: bool,
}

/// the mutable accumulator for a non-terminal's follow set. `lookaheads` is a
/// working `TokenSet` that can be unioned incrementally during traversal, to be
/// interned into [`AdditionInfo`] once complete.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FollowSetInfo {
    lookaheads: TokenSet,
    reserved_lookaheads: ReservedWordSetId,
    propagates_lookaheads: bool,
}

pub(crate) struct ParseItemSetBuilder<'a> {
    syntax_grammar: &'a SyntaxGrammar,
    first_sets: FxHashMap<Symbol, TokenSet>,
    /// Each FIRST set interned, for closure propagation by id
    first_set_ids: FxHashMap<Symbol, LookaheadSetId>,
    reserved_first_sets: FxHashMap<Symbol, ReservedWordSetId>,
    last_sets: FxHashMap<Symbol, TokenSet>,
    inlines: &'a InlinedProductionMap,
    pub(crate) key_map: &'a ItemKeyMap,
    pub(crate) lookaheads: LookaheadSetPool,
    transitive_closure_additions: Vec<Vec<TransitiveClosureAddition<'a>>>,
}

// What is missing if a symbol has no such set.
const FIRST_SET: &str = "set of first tokens for symbol";
const RESERVED_SET: &str = "set of reserved words for symbol";

fn find_or_push<T: Eq>(vector: &mut Vec<T>, value: T) {
    if !vector.contains(&value) {
        vector.push(value);
    }
}

impl<'a> ParseItemSetBuilder<'a> {
    pub(crate) fn new(
        syntax_grammar: &'a SyntaxGrammar,
        lexical_grammar: &'a LexicalGrammar,
        inlines: &'a InlinedProductionMap,
        key_map: &'a ItemKeyMap,
    ) -> InternalResult<Self> {
        let mut result = Self {
            syntax_grammar,
            first_sets: FxHashMap::default(),
            first_set_ids: FxHashMap::default(),
            reserved_first_sets: FxHashMap::default(),
            last_sets: FxHashMap::default(),
            inlines,
            key_map,
            lookaheads: LookaheadSetPool::new(),
            transitive_closure_additions: vec![Vec::new(); syntax_grammar.variables.len()],
        };

        // For each grammar symbol, populate the FIRST and LAST sets: the set of
        // terminals that appear at the beginning and end that symbol's productions,
        // respectively.
        // For a terminal symbol, the FIRST and LAST sets just consist of the
        // terminal itself.
        let n_terminals = lexical_grammar.variables.len();
        let n_externals = syntax_grammar.external_tokens.len();

        for i in 0..n_terminals {
            let symbol = Symbol::terminal(i);
            let mut set = TokenSet::with_capacity(n_terminals, n_externals);
            set.insert(symbol)?;
            result.first_sets.insert(symbol, set.clone());
            result.last_sets.insert(symbol, set);
            result
                .reserved_first_sets
                .insert(symbol, ReservedWordSetId::default());
        }

        for i in 0..n_externals {
            let symbol = Symbol::external(i);
            let mut set = TokenSet::with_capacity(n_terminals, n_externals);
            set.insert(symbol)?;
            result.first_sets.insert(symbol, set.clone());
            result.last_sets.insert(symbol, set);
            result
                .reserved_first_sets
                .insert(symbol, ReservedWordSetId::default());
        }

        // The FIRST set of a non-terminal `i` is the union of the FIRST sets
        // of all the symbols that appear at the beginnings of i's productions. Some
        // of these symbols may themselves be non-terminals, so this is a recursive
        // definition.
        //
        // Rather than computing these sets using recursion, we use an explicit stack
        // called `symbols_to_process`.
        let mut symbols_to_process = Vec::new();
        let mut processed_non_terminals = FxHashSet::default();
        for i in 0..syntax_grammar.variables.len() {
            let symbol = Symbol::non_terminal(i);
            let first_set = result.first_sets.entry(symbol).or_default();
            let reserved_first_set = result.reserved_first_sets.entry(symbol).or_default();

            processed_non_terminals.clear();
            symbols_to_process.clear();
            symbols_to_process.push(symbol);
            while let Some(sym) = symbols_to_process.pop() {
                for prod_id in syntax_grammar.variable_prod_ids(sym.index as usize)? {
                    if let Some(step) = syntax_grammar.production(prod_id)?.steps.first() {
                        let symbol = step.symbol();
                        if symbol.is_terminal() || symbol.is_external() {
                            first_set.insert(symbol)?;
                        } else if processed_non_terminals.insert(symbol) {
                            symbols_to_process.push(symbol);
                        }
                        *reserved_first_set =
                            (*reserved_first_set).max(ReservedWordSetId(u32::from(step.reserved)));
                    }
                }
            }

            // The LAST set is defined in a similar way to the FIRST set.
            let last_set = result.last_sets.entry(symbol).or_default();
            processed_non_terminals.clear();
            symbols_to_process.clear();
            symbols_to_process.push(symbol);
            while let Some(sym) = symbols_to_process.pop() {
                for prod_id in syntax_grammar.variable_prod_ids(sym.index as usize)? {
                    if let Some(step) = syntax_grammar.production(prod_id)?.steps.last() {
                        let symbol = step.symbol();
                        if symbol.is_terminal() || symbol.is_external() {
                            last_set.insert(symbol)?;
                        } else if processed_non_terminals.insert(symbol) {
                            symbols_to_process.push(symbol);
                        }
                    }
                }
            }
        }

        // Intern each FIRST set so closure propagation can union by id.
        for (symbol, set) in &result.first_sets {
            result
                .first_set_ids
                .insert(*symbol, result.lookaheads.intern_ref(set));
        }

        // To compute an item set's transitive closure, we find each item in the set
        // whose next symbol is a non-terminal, and we add new items to the set for
        // each of that symbol's productions. These productions might themselves begin
        // with non-terminals, so the process continues recursively. In this process,
        // the total set of entries that get added depends only on two things:
        //
        //   * the non-terminal symbol that occurs next in each item
        //
        //   * the set of terminals that can follow that non-terminal symbol in the item
        //
        // So we can avoid a lot of duplicated recursive work by precomputing, for each
        // non-terminal symbol `i`, a final list of *additions* that must be made to an
        // item set when symbol `i` occurs as the next symbol in one if its core items.
        // The structure of a precomputed *addition* is as follows:
        //
        //   * `item` - the new item that must be added as part of the expansion of the symbol `i`.
        //
        //   * `lookaheads` - the set of possible lookahead tokens that can always come after `item`
        //     in an expansion of symbol `i`.
        //
        //   * `reserved_lookaheads` - the set of reserved lookahead tokens that can always come
        //     after `item` in the expansion of symbol `i`.
        //
        //   * `propagates_lookaheads` - a boolean indicating whether or not `item` can occur at the
        //     *end* of the expansion of symbol `i`, so that i's own current lookahead tokens can
        //     occur after `item`.
        //
        // Rather than computing these additions recursively, we use an explicit stack.
        let empty_lookaheads = TokenSet::new();
        let mut eof_lookaheads = TokenSet::new();
        eof_lookaheads.insert(Symbol::end())?;
        let mut stack = Vec::new();
        let mut follow_set_info_by_non_terminal = FxHashMap::<usize, FollowSetInfo>::default();
        for i in 0..syntax_grammar.variables.len() {
            // First, build up a map whose keys are all of the non-terminals that can
            // appear at the beginning of non-terminal `i`, and whose values store
            // information about the tokens that can follow those non-terminals.
            stack.clear();
            stack.push((i, &empty_lookaheads, ReservedWordSetId::default(), true));
            follow_set_info_by_non_terminal.clear();
            while let Some((sym_ix, lookaheads, reserved_word_set_id, propagates_lookaheads)) =
                stack.pop()
            {
                let mut did_add = false;
                let info = follow_set_info_by_non_terminal.entry(sym_ix).or_default();
                did_add |= info.lookaheads.insert_all(lookaheads);
                if reserved_word_set_id > info.reserved_lookaheads {
                    info.reserved_lookaheads = reserved_word_set_id;
                    did_add = true;
                }
                did_add |= propagates_lookaheads && !info.propagates_lookaheads;
                info.propagates_lookaheads |= propagates_lookaheads;
                if !did_add {
                    continue;
                }

                for prod_id in syntax_grammar.variable_prod_ids(sym_ix)? {
                    let production = syntax_grammar.production(prod_id)?;
                    if let Some(symbol) = production.first_symbol()
                        && symbol.is_non_terminal()
                    {
                        if let Some(next_step) = production.steps.get(1) {
                            let next = next_step.symbol();
                            stack.push((
                                symbol.index as usize,
                                for_symbol(&result.first_sets, next, FIRST_SET)?,
                                *for_symbol(&result.reserved_first_sets, next, RESERVED_SET)?,
                                false,
                            ));
                        } else if production.requires_eof_lookahead {
                            stack.push((
                                symbol.index as usize,
                                &eof_lookaheads,
                                ReservedWordSetId::default(),
                                false,
                            ));
                        } else {
                            stack.push((
                                symbol.index as usize,
                                lookaheads,
                                reserved_word_set_id,
                                propagates_lookaheads,
                            ));
                        }
                    }
                }
            }

            // Store all of those non-terminals' productions, along with their associated
            // lookahead info, as *additions* associated with non-terminal `i`.
            for (&variable_index, follow_set_info) in &follow_set_info_by_non_terminal {
                let non_terminal = Symbol::non_terminal(variable_index);
                if syntax_grammar.variables_to_inline.contains(&non_terminal) {
                    continue;
                }
                let info = AdditionInfo {
                    lookaheads: result.lookaheads.intern_ref(&follow_set_info.lookaheads),
                    reserved_lookaheads: follow_set_info.reserved_lookaheads,
                    propagates_lookaheads: follow_set_info.propagates_lookaheads,
                    contains_word: syntax_grammar
                        .word_token
                        .is_some_and(|w| follow_set_info.lookaheads.contains(w)),
                };
                let additions_for_non_terminal =
                    result.transitive_closure_additions.at_mut(i, "rule")?;
                for prod_id in syntax_grammar.variable_prod_ids(variable_index)? {
                    let item = ParseItem {
                        variable_index: variable_index as u32,
                        prod_id,
                        keys: key_map.keys_for(prod_id, 0)?,
                        step_index: 0,
                        has_preceding_inherited_fields: false,
                    };

                    if let Some(ids) = inlines.inlined_prod_ids(item.prod_id, item.step_index) {
                        for &id in ids {
                            let mut item_info = info;
                            if syntax_grammar.production(id)?.requires_eof_lookahead {
                                item_info.lookaheads =
                                    result.lookaheads.intern_ref(&eof_lookaheads);
                                item_info.reserved_lookaheads = ReservedWordSetId::default();
                                item_info.propagates_lookaheads = false;
                                item_info.contains_word = false;
                            }
                            find_or_push(
                                additions_for_non_terminal,
                                TransitiveClosureAddition {
                                    item: item.substitute_production(id, key_map)?,
                                    info: item_info,
                                },
                            );
                        }
                    } else {
                        let mut item_info = info;
                        if syntax_grammar.production(prod_id)?.requires_eof_lookahead {
                            item_info.lookaheads = result.lookaheads.intern_ref(&eof_lookaheads);
                            item_info.reserved_lookaheads = ReservedWordSetId::default();
                            item_info.propagates_lookaheads = false;
                            item_info.contains_word = false;
                        }
                        find_or_push(
                            additions_for_non_terminal,
                            TransitiveClosureAddition {
                                item,
                                info: item_info,
                            },
                        );
                    }
                }
            }
        }

        Ok(result)
    }

    pub(crate) fn transitive_closure(
        &mut self,
        item_set: &ParseItemSet<'a>,
    ) -> InternalResult<ParseItemSet<'a>> {
        let mut result = ParseItemSet::default();
        for entry in &item_set.entries {
            if let Some(ids) = self
                .inlines
                .inlined_prod_ids(entry.item.prod_id, entry.item.step_index)
            {
                for &id in ids {
                    self.add_item(
                        &mut result,
                        &ParseItemSetEntry {
                            item: entry.item.substitute_production(id, self.key_map)?,
                            lookaheads: entry.lookaheads,
                            following_reserved_word_set: entry.following_reserved_word_set,
                        },
                    )?;
                }
            } else {
                self.add_item(&mut result, entry)?;
            }
        }
        Ok(result)
    }

    pub(crate) fn first_set(&self, symbol: Symbol) -> InternalResult<&TokenSet> {
        for_symbol(&self.first_sets, symbol, FIRST_SET)
    }

    pub(crate) fn reserved_first_set(&self, symbol: Symbol) -> InternalResult<Option<&TokenSet>> {
        let sets = &self.syntax_grammar.reserved_word_sets;
        self.reserved_first_sets
            .get(&symbol)
            .map(|id| sets.at(id.0, "set of reserved words"))
            .transpose()
    }

    pub(crate) fn last_set(&self, symbol: Symbol) -> InternalResult<&TokenSet> {
        for_symbol(&self.last_sets, symbol, "set of last tokens for symbol")
    }

    fn add_item(
        &mut self,
        set: &mut ParseItemSet<'a>,
        entry: &ParseItemSetEntry<'a>,
    ) -> InternalResult<()> {
        if let Some(step) = entry.item.step(self.syntax_grammar)?
            && step.symbol().is_non_terminal()
        {
            let next_step = entry.item.successor()?.step(self.syntax_grammar)?;

            // Determine which tokens can follow this non-terminal.
            let (following_tokens, following_reserved_tokens) = if let Some(next_step) = next_step {
                let next = next_step.symbol();
                (
                    *for_symbol(&self.first_set_ids, next, FIRST_SET)?,
                    *for_symbol(&self.reserved_first_sets, next, RESERVED_SET)?,
                )
            } else {
                (entry.lookaheads, entry.following_reserved_word_set)
            };

            // Use the pre-computed *additions* to expand the non-terminal.
            let additions = self
                .transitive_closure_additions
                .at(step.symbol().index, "rule")?;
            for addition in additions {
                let e = set.insert(addition.item)?;
                e.lookaheads = self
                    .lookaheads
                    .union(e.lookaheads, addition.info.lookaheads)?;

                if addition.info.contains_word {
                    e.following_reserved_word_set = e
                        .following_reserved_word_set
                        .max(addition.info.reserved_lookaheads);
                }

                if addition.info.propagates_lookaheads {
                    e.lookaheads = self.lookaheads.union(e.lookaheads, following_tokens)?;

                    if let Some(word_token) = self.syntax_grammar.word_token
                        && self.lookaheads.get(following_tokens)?.contains(word_token)
                    {
                        e.following_reserved_word_set =
                            e.following_reserved_word_set.max(following_reserved_tokens);
                    }
                }
            }
        }

        let e = set.insert(entry.item)?;
        e.lookaheads = self.lookaheads.union(e.lookaheads, entry.lookaheads)?;
        e.following_reserved_word_set = e
            .following_reserved_word_set
            .max(entry.following_reserved_word_set);
        Ok(())
    }
}
