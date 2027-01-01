//! Parse table decoding from Tree-sitter language ABI data.
//!
//! This submodule keeps parse-table reconstruction separate from grammar,
//! field, production, symbol, and external-token decoding.

use adze_glr_core::tables::PackedCells;
use adze_glr_core::{Action, LexMode, ParseRule, ParseTable};
use adze_ir::{RuleId, StateId, SymbolId};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::pure_parser::{TSLanguage, TSParseAction};
use crate::ts_format::TSActionTag;

use super::decode_grammar_and_symbols;

fn decode_alias_sequences(
    lang: &TSLanguage,
    index_to_symbol: &[SymbolId],
    syntax: &[ParseRule],
) -> Vec<Vec<Option<SymbolId>>> {
    let production_count = if lang.production_id_count > 0 {
        lang.production_id_count as usize
    } else if lang.production_count > 0 {
        lang.production_count as usize
    } else {
        lang.rule_count as usize
    };
    let stride = lang.max_alias_sequence_length as usize;

    if lang.alias_count == 0
        || production_count == 0
        || stride == 0
        || lang.alias_map.is_null()
        || lang.alias_sequences.is_null()
    {
        return Vec::new();
    }

    // Alias storage in TSLanguage is indexed by the possibly shared or
    // sparse ProductionId. Native ParseTable consumers index it by RuleId.
    // Expand the rows here so both parser paths use the same convention.
    let rules = if lang.rule_count == 0 {
        production_count
    } else {
        usize::from(lang.rule_count)
    };
    // The ABI limits physical storage (productions * stride). Repeating
    // shared padding per syntax rule could be much larger. In that case
    // retain every usable alias, bounded by the u8 widths of TS_RULES.
    let compact = rules.saturating_mul(stride) > 10_000_000;
    if production_count > 100_000
        || production_count.saturating_mul(stride) > 10_000_000
        || (compact && (lang.rules.is_null() || syntax.len() != rules))
    {
        return Vec::new();
    }
    (0..rules)
        .map(|rule| {
            let width = if compact {
                syntax
                    .get(rule)
                    .map_or(0, |row| stride.min(usize::from(row.rhs_len)))
            } else {
                stride
            };
            let slot = if lang.rule_count == 0 || lang.production_id_map.is_null() {
                Some(rule)
            } else {
                lang.production_for_rule(rule).map(usize::from)
            };
            let Some(row) =
                slot.and_then(|id| super::productions::alias_row(lang, id, production_count))
            else {
                return vec![None; width];
            };
            row.iter()
                .take(width)
                .map(|&raw| {
                    // Cells are columns. An invalid column can collide
                    // with a real public ID in a sparse language.
                    if raw == 0 {
                        None
                    } else {
                        index_to_symbol.get(usize::from(raw)).copied()
                    }
                })
                .collect()
        })
        .collect()
}

/// Decode a raw legacy ParseTable.
///
/// A native ABI language has no authoritative start field. This compatibility
/// entrypoint infers the execution start from the accepting GOTO when unique,
/// then falls back to declared nonterminal names. Checked generated entrypoints use
/// `NativeLanguageIdentityV1` and never invoke that inference.
pub fn decode_parse_table(lang: &'static TSLanguage) -> ParseTable {
    decode_parse_table_inner(lang, None)
}

pub(crate) fn decode_parse_table_with_start(
    lang: &'static TSLanguage,
    start: SymbolId,
) -> ParseTable {
    decode_parse_table_inner(lang, Some(start))
}

fn decode_parse_table_inner(
    lang: &'static TSLanguage,
    explicit_start: Option<SymbolId>,
) -> ParseTable {
    let symbol_count = lang.symbol_count as usize;
    let tcols = terminal_column_count(lang);
    let (index_to_symbol, symbol_to_index) = decode_symbol_maps(lang, symbol_count);
    let (grammar, symbol_metadata) =
        decode_grammar_and_symbols(lang, &HashMap::new(), &index_to_symbol);
    let rules = decode_parse_rules(lang, &grammar, &index_to_symbol);
    let rid_by_pair = build_reduce_rule_map(&rules);
    let mut goto_table = empty_goto_table(lang, symbol_count);
    // Legacy dense actions can declare additional extra shifts.
    let mut extras_set = grammar.extras.iter().copied().collect();
    let mut action_table = decode_large_states(
        lang,
        symbol_count,
        tcols,
        &rules,
        &rid_by_pair,
        &index_to_symbol,
        &mut goto_table,
        &mut extras_set,
    );
    decode_small_states(
        lang,
        &symbol_metadata,
        tcols,
        rules.len(),
        &mut goto_table,
        &mut action_table,
    );

    let symbols = Symbols {
        index_to_symbol,
        symbol_to_index,
        symbol_metadata,
        grammar,
        rules,
    };
    let cells = (action_table, goto_table);
    assemble(lang, explicit_start, symbols, extras_set, cells)
}

/// Decode a table and keep its cells apart, in the order of the columns. `None`
/// if the language has parts that only the other form can hold.
pub(crate) fn decode_packed_parse_table(
    lang: &'static TSLanguage,
    start: SymbolId,
) -> Option<(ParseTable, PackedCells)> {
    let symbol_count = lang.symbol_count as usize;
    let tcols = terminal_column_count(lang);
    let (index_to_symbol, symbol_to_index) = decode_symbol_maps(lang, symbol_count);
    if lang.large_state_count != 0
        || lang.small_parse_table.is_null()
        || lang.small_parse_table_map.is_null()
        || lang.public_symbol_map.is_null()
        || lang.lex_modes.is_null()
        || index_to_symbol.len() != symbol_count
    {
        return None;
    }
    let nonterminals = symbol_count.checked_sub(tcols)?;
    let (grammar, symbol_metadata) =
        decode_grammar_and_symbols(lang, &HashMap::new(), &index_to_symbol);
    let rules = decode_parse_rules(lang, &grammar, &index_to_symbol);

    let states = lang.state_count as usize;
    let mut cells = PackedCells::new(tcols, nonterminals, states);
    // The list that a table needs to skip extras with parts.
    let stay = cells.list(&[Action::Shift(StateId(0))])?;
    // The list of each encoded action that a cell has had.
    let mut lists: Vec<Option<u16>> = vec![None; usize::from(u16::MAX) + 1];
    let mut first_gotos = Vec::new();
    let mut gotos = Vec::new();
    for state in 0..states {
        let mut row = vec![0; tcols];
        gotos.clear();
        // SAFETY: map indexes cover all small states and include a sentinel
        // offset, which bounds the pairs of this state.
        let pairs = unsafe {
            let start = *lang.small_parse_table_map.add(state) as usize;
            let end = *lang.small_parse_table_map.add(state + 1) as usize;
            let len = end.checked_sub(start)?;
            std::slice::from_raw_parts(lang.small_parse_table.add(start), len)
        };
        for pair in pairs.chunks_exact(2) {
            let &[symbol, value] = pair else { continue };
            let column = usize::from(symbol);
            let Some(meta) = symbol_metadata.get(column) else {
                continue;
            };
            let Some(cell) = row.get_mut(column) else {
                if value != 0 {
                    gotos.push((u16::try_from(column - tcols).ok()?, StateId(value)));
                }
                continue;
            };
            let list = if value == 0 {
                // See `decode_small_state_pairs`.
                if state != 0 || !meta.is_extra {
                    continue;
                }
                stay
            } else if let Some(known) = lists.get(usize::from(value)).copied().flatten() {
                known
            } else {
                let action = decode_small_action(lang, usize::from(value), rules.len());
                let list = cells.list(action.as_slice())?;
                *lists.get_mut(usize::from(value))? = Some(list);
                list
            };
            *cell = if *cell == 0 {
                list
            } else {
                let both = [cells.actions_of(*cell), cells.actions_of(list)].concat();
                cells.list(&both)?
            };
        }
        if state == 0 {
            first_gotos = vec![StateId(0); symbol_count];
            for &(nonterminal, target) in &gotos {
                *first_gotos.get_mut(tcols + usize::from(nonterminal))? = target;
            }
        }
        cells.push_state(&row, &gotos)?;
    }

    let symbols = Symbols {
        index_to_symbol,
        symbol_to_index,
        symbol_metadata,
        grammar,
        rules,
    };
    let extras = symbols.grammar.extras.iter().copied().collect();
    // The first row tells how GOTO columns are numbered.
    let mut table = assemble(
        lang,
        Some(start),
        symbols,
        extras,
        (Vec::new(), vec![first_gotos]),
    );
    table.goto_table = Vec::new();
    Some((table, cells))
}

struct Symbols {
    index_to_symbol: Vec<SymbolId>,
    symbol_to_index: BTreeMap<SymbolId, usize>,
    symbol_metadata: Vec<adze_glr_core::SymbolMetadata>,
    grammar: adze_ir::Grammar,
    rules: Vec<ParseRule>,
}

fn assemble(
    lang: &'static TSLanguage,
    explicit_start: Option<SymbolId>,
    symbols: Symbols,
    extras_set: BTreeSet<SymbolId>,
    (action_table, goto_table): (Vec<Vec<Vec<Action>>>, Vec<Vec<StateId>>),
) -> ParseTable {
    let Symbols {
        index_to_symbol,
        symbol_to_index,
        symbol_metadata,
        mut grammar,
        rules,
    } = symbols;
    let tcols = terminal_column_count(lang);
    let external_scanner_states = decode_external_scanner_states(lang);
    let nonterminal_to_index = build_nonterminal_to_index(&index_to_symbol, tcols);
    let eof_symbol = decode_eof_symbol(lang, &index_to_symbol);
    let extras: Vec<SymbolId> = extras_set.into_iter().collect();
    let field_map = build_field_map(lang, &grammar);
    let lex_modes = decode_lex_modes(lang);
    let field_names: Vec<String> = grammar.fields.values().cloned().collect();
    grammar.extras = extras.clone();
    let alias_sequences = decode_alias_sequences(lang, &index_to_symbol, &rules);
    let dynamic_prec_by_rule = (0..rules.len())
        .map(|rule| {
            lang.production_for_rule(rule)
                .and_then(|id| super::productions::dynamic_precedence(lang, usize::from(id)))
                .unwrap_or(0)
        })
        .collect();

    let mut table = ParseTable {
        action_table,
        goto_table,
        symbol_metadata,
        state_count: lang.state_count as usize,
        symbol_count: lang.symbol_count as usize,
        symbol_to_index,
        index_to_symbol,
        external_scanner_states,
        nonterminal_to_index,
        goto_indexing: adze_glr_core::GotoIndexing::NonterminalMap,
        eof_symbol,
        start_symbol: explicit_start.unwrap_or(SymbolId(0)),
        rules,
        grammar,
        initial_state: StateId(0),
        token_count: lang.token_count as usize,
        external_token_count: lang.external_token_count as usize,
        lex_modes,
        extras: extras.clone(),
        dynamic_prec_by_rule,
        rule_assoc_by_rule: Vec::new(),
        alias_sequences,
        field_names,
        field_map,
    };

    if explicit_start.is_none() {
        table.start_symbol = infer_legacy_start(&table);
    }
    table.grammar.set_start_symbol(table.start_symbol);
    table.detect_goto_indexing();
    table
}

pub(super) fn terminal_column_count(lang: &TSLanguage) -> usize {
    lang.token_count.saturating_add(lang.external_token_count) as usize
}

fn empty_goto_table(lang: &TSLanguage, symbol_count: usize) -> Vec<Vec<StateId>> {
    vec![vec![StateId(0); symbol_count]; lang.state_count as usize]
}

pub(super) fn decode_symbol_maps(
    lang: &TSLanguage,
    symbol_count: usize,
) -> (Vec<SymbolId>, BTreeMap<SymbolId, usize>) {
    let mut index_to_symbol = dense_index_to_symbol(symbol_count);

    if !lang.public_symbol_map.is_null() {
        let mut saw_symbol = BTreeSet::new();
        let mut public_map_ok = true;
        for (col, slot) in index_to_symbol.iter_mut().enumerate() {
            let public_sym = unsafe { *lang.public_symbol_map.add(col) };
            if !saw_symbol.insert(SymbolId(public_sym)) {
                public_map_ok = false;
                break;
            }
            *slot = SymbolId(public_sym);
        }

        if !public_map_ok {
            index_to_symbol = dense_index_to_symbol(symbol_count);
        }
    }

    let mut symbol_to_index = invert_symbol_map(&index_to_symbol);
    if symbol_to_index.len() != symbol_count {
        index_to_symbol = dense_index_to_symbol(symbol_count);
        symbol_to_index = invert_symbol_map(&index_to_symbol);
    }

    (index_to_symbol, symbol_to_index)
}

fn dense_index_to_symbol(symbol_count: usize) -> Vec<SymbolId> {
    (0..symbol_count).map(|col| SymbolId(col as u16)).collect()
}

fn invert_symbol_map(index_to_symbol: &[SymbolId]) -> BTreeMap<SymbolId, usize> {
    index_to_symbol
        .iter()
        .copied()
        .enumerate()
        .map(|(col, sym)| (sym, col))
        .collect()
}

fn decode_parse_rules(
    lang: &TSLanguage,
    grammar: &adze_ir::Grammar,
    index_to_symbol: &[SymbolId],
) -> Vec<ParseRule> {
    // Syntax metadata is already dense in RuleId order. ProductionId is a
    // field/alias slot and must never select or overwrite a syntax rule.
    let mut rules = if !lang.rules.is_null() {
        // SAFETY: the native ABI advertises rule_count TSRule records.
        unsafe { std::slice::from_raw_parts(lang.rules, lang.rule_count as usize) }
            .iter()
            .map(|rule| ParseRule {
                lhs: SymbolId(rule.lhs),
                rhs_len: rule.rhs_len as u16,
            })
            .collect::<Vec<_>>()
    } else {
        grammar
            .all_rules()
            .map(|rule| ParseRule {
                lhs: rule.lhs,
                rhs_len: rule.rhs.len() as u16,
            })
            .collect::<Vec<_>>()
    };

    // Native TS_RULES store table columns. The grammar fallback has already
    // been translated into public IDs by decode_grammar, so map only once.
    if !lang.rules.is_null() {
        for rule in &mut rules {
            if (rule.lhs.0 as usize) < index_to_symbol.len() {
                rule.lhs = index_to_symbol[rule.lhs.0 as usize];
            }
        }
    }

    rules
}

// A repeated shape cannot identify a syntax rule in an untagged record.
// Keep ambiguity explicit, including after three or more occurrences.
type LegacyShapeMap = HashMap<(u16, u8), Option<u16>>;

fn build_reduce_rule_map(rules: &[ParseRule]) -> LegacyShapeMap {
    let mut rid_by_pair = HashMap::with_capacity(rules.len());
    for (i, r) in rules.iter().enumerate() {
        if let Ok(width) = u8::try_from(r.rhs_len) {
            rid_by_pair
                .entry((r.lhs.0, width))
                .and_modify(|match_id| *match_id = None)
                .or_insert_with(|| u16::try_from(i).ok());
        }
    }
    rid_by_pair
}

#[allow(clippy::too_many_arguments)]
fn decode_large_states(
    lang: &TSLanguage,
    symbol_count: usize,
    tcols: usize,
    rules: &[ParseRule],
    rid_by_pair: &LegacyShapeMap,
    index_to_symbol: &[SymbolId],
    goto_table: &mut [Vec<StateId>],
    extras_set: &mut BTreeSet<SymbolId>,
) -> Vec<Vec<Vec<Action>>> {
    let mut action_table = Vec::new();

    for state in 0..lang.large_state_count as usize {
        let mut state_actions = Vec::with_capacity(tcols.min(symbol_count));
        for symbol in 0..symbol_count {
            let table_offset = state * lang.symbol_count as usize + symbol;
            // SAFETY: `table_offset` is within the large-state parse table shape.
            let table_value = unsafe { *lang.parse_table.add(table_offset) };
            let cell = decode_large_state_cell(
                lang,
                symbol,
                table_value,
                tcols,
                rules,
                rid_by_pair,
                index_to_symbol,
                &mut goto_table[state],
                extras_set,
            );
            // Nonterminals have no actions, so a row ends with the terminals.
            if symbol < tcols {
                state_actions.push(cell);
            }
        }
        action_table.push(state_actions);
    }

    action_table
}

#[allow(clippy::too_many_arguments)]
fn decode_large_state_cell(
    lang: &TSLanguage,
    symbol: usize,
    table_value: u16,
    tcols: usize,
    rules: &[ParseRule],
    rid_by_pair: &LegacyShapeMap,
    index_to_symbol: &[SymbolId],
    state_gotos: &mut [StateId],
    extras_set: &mut BTreeSet<SymbolId>,
) -> Vec<Action> {
    if symbol >= tcols {
        if table_value != 0 {
            state_gotos[symbol] = StateId(table_value);
        }
        return Vec::new();
    }

    if table_value == 0 {
        return Vec::new();
    }

    // Native indexed reductions carry a RuleId. They must never go
    // through the legacy (LHS, arity) shape inference below.
    if let Some(action) = lang.native_dense_action(table_value) {
        return if matches!(action, Action::Error) {
            Vec::new()
        } else {
            vec![action]
        };
    }

    // SAFETY: `table_value` is read from trusted TSLanguage action-table data.
    let action = unsafe {
        let raw = &*lang.parse_actions.add(table_value as usize);
        if raw.extra != 0
            && raw.action_type == TSActionTag::Shift as u8
            && let Some(&sym) = index_to_symbol.get(symbol)
        {
            extras_set.insert(sym);
        }
        decode_action(raw, rules, rid_by_pair)
    };

    if matches!(action, Action::Error) {
        Vec::new()
    } else {
        vec![action]
    }
}

fn decode_small_states(
    lang: &TSLanguage,
    symbols: &[adze_glr_core::SymbolMetadata],
    tcols: usize,
    rules_len: usize,
    goto_table: &mut [Vec<StateId>],
    action_table: &mut Vec<Vec<Vec<Action>>>,
) {
    if lang.small_parse_table_map.is_null() || lang.small_parse_table.is_null() {
        return;
    }

    for state in lang.large_state_count as usize..lang.state_count as usize {
        // Repeating one empty list would clone it for every column.
        let columns = tcols.min(lang.symbol_count as usize);
        let mut state_actions = Vec::with_capacity(columns);
        state_actions.resize_with(columns, Vec::new);
        let map_index = state - lang.large_state_count as usize;
        // SAFETY: map indexes cover all small states and include a sentinel offset.
        let start_offset = unsafe { *lang.small_parse_table_map.add(map_index) } as usize;
        let end_offset = unsafe { *lang.small_parse_table_map.add(map_index + 1) } as usize;
        decode_small_state_pairs(
            lang,
            state,
            start_offset,
            end_offset,
            symbols,
            tcols,
            rules_len,
            goto_table,
            &mut state_actions,
        );
        action_table.push(state_actions);
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_small_state_pairs(
    lang: &TSLanguage,
    state: usize,
    start_offset: usize,
    end_offset: usize,
    symbols: &[adze_glr_core::SymbolMetadata],
    tcols: usize,
    rules_len: usize,
    goto_table: &mut [Vec<StateId>],
    state_actions: &mut [Vec<Action>],
) {
    let mut offset = start_offset;
    while offset + 1 < end_offset {
        // SAFETY: offsets are bounded by the trusted small-table map range.
        let symbol = unsafe { *lang.small_parse_table.add(offset) } as usize;
        let action_index = unsafe { *lang.small_parse_table.add(offset + 1) } as usize;
        offset += 2;

        let Some(meta) = symbols.get(symbol) else {
            continue;
        };
        if action_index == 0 {
            // Only an explicit extra pair in row zero can represent
            // the initial state's self-loop. Other zeros remain absent.
            if state == 0 && symbol < tcols && meta.is_extra {
                push_exact(&mut state_actions[symbol], Action::Shift(StateId(0)));
            }
            continue;
        }

        if symbol >= tcols {
            goto_table[state][symbol] = StateId(action_index as u16);
        } else if let Some(action) = decode_small_action(lang, action_index, rules_len) {
            push_exact(&mut state_actions[symbol], action);
        }
    }
}

/// A large language has over a million cells, nearly all with one action, and
/// `push` alone makes room for four.
fn push_exact(cell: &mut Vec<Action>, action: Action) {
    cell.reserve_exact(1);
    cell.push(action);
}

fn decode_small_action(lang: &TSLanguage, action_index: usize, rules_len: usize) -> Option<Action> {
    let action = if action_index == 0xFFFF {
        Action::Accept
    } else if action_index == 0xFFFE || action_index == 0 {
        return None;
    } else if action_index == 0xFFFD {
        Action::Recover
    } else if let Some(state) = lang.wide_shift(action_index) {
        Action::Shift(StateId(state))
    } else if action_index & 0x8000 != 0 {
        let encoded_rule_id = (action_index & 0x7FFF).checked_sub(1)?;
        // The production map holds one entry per rule (`rule_count`), so the
        // access is bounded by the map length, not `production_id_count`:
        // sparse tables (`production_id_count > rule_count`) admit no ids here.
        if encoded_rule_id >= rules_len || encoded_rule_id >= lang.rule_count as usize {
            return None;
        }
        // Validate the relation, but retain syntax identity in reductions.
        lang.production_for_rule(encoded_rule_id)?;
        Action::Reduce(RuleId(encoded_rule_id as u16))
    } else {
        Action::Shift(StateId(action_index as u16))
    };

    (!matches!(action, Action::Error)).then_some(action)
}

fn decode_external_scanner_states(lang: &TSLanguage) -> Vec<Vec<bool>> {
    if lang.external_token_count == 0 || lang.external_scanner.states.is_null() {
        return vec![vec![]; lang.state_count as usize];
    }

    let mut states = Vec::with_capacity(lang.state_count as usize);
    let external_count = lang.external_token_count as usize;

    // SAFETY: external scanner states are a flat state_count * external_count bool table.
    unsafe {
        let states_ptr = lang.external_scanner.states as *const bool;
        for state_idx in 0..lang.state_count as usize {
            let mut state_externals = Vec::with_capacity(external_count);
            for external_idx in 0..external_count {
                let idx = state_idx * external_count + external_idx;
                state_externals.push(*states_ptr.add(idx));
            }
            states.push(state_externals);
        }
    }

    states
}

fn build_nonterminal_to_index(
    index_to_symbol: &[SymbolId],
    tcols: usize,
) -> BTreeMap<SymbolId, usize> {
    let mut nonterminal_to_index = BTreeMap::new();
    for (col, sym) in index_to_symbol.iter().enumerate() {
        if col >= tcols {
            nonterminal_to_index.insert(*sym, col);
        }
    }
    nonterminal_to_index
}

fn decode_eof_symbol(lang: &TSLanguage, index_to_symbol: &[SymbolId]) -> SymbolId {
    index_to_symbol
        .get(lang.eof_symbol as usize)
        .copied()
        .unwrap_or(SymbolId(0))
}

fn build_field_map(lang: &TSLanguage, grammar: &adze_ir::Grammar) -> BTreeMap<(RuleId, u16), u16> {
    let mut field_map = BTreeMap::new();
    // Grammar reconstruction groups rules by LHS and can omit an invalid
    // production. Neither operation may renumber a later syntax rule.
    if !lang.rules.is_null() && lang.rule_count > 0 {
        for index in 0..lang.rule_count {
            let Some(slot) = lang.production_for_rule(usize::from(index)) else {
                continue;
            };
            for (field, position) in super::fields::decode_rule_fields(lang, usize::from(slot)) {
                if let Ok(child) = u16::try_from(position) {
                    field_map.insert((RuleId(index), child), field.0);
                }
            }
        }
        return field_map;
    }
    for (rule_index, rule) in grammar.all_rules().enumerate() {
        for (fid, pos) in &rule.fields {
            field_map.insert((RuleId(rule_index as u16), *pos as u16), fid.0);
        }
    }
    field_map
}

fn decode_lex_modes(lang: &TSLanguage) -> Vec<LexMode> {
    if lang.lex_modes.is_null() || lang.state_count == 0 {
        return vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            };
            lang.state_count as usize
        ];
    }

    let state_count = lang.state_count as usize;
    // SAFETY: `lang.lex_modes` is non-null and contains one entry per state.
    let lex_modes_slice = unsafe { std::slice::from_raw_parts(lang.lex_modes, state_count) };
    lex_modes_slice
        .iter()
        .map(|&m| LexMode {
            lex_state: m.lex_state,
            external_lex_state: m.external_lex_state,
        })
        .collect()
}

/// Only a bare ABI table lacks the producer's explicit start identity.
/// Its GOTO rows are still dense here, with zero encoding an absent entry.
/// Rule LHSs, metadata IDs and the returned start are all public symbols.
fn infer_legacy_start(table: &ParseTable) -> SymbolId {
    let initial = table.goto_table.get(usize::from(table.initial_state.0));
    let mut accepting = table
        .symbol_metadata
        .iter()
        .enumerate()
        .filter_map(|(column, meta)| {
            if meta.is_terminal {
                return None;
            }
            let &target = initial?.get(column)?;
            (target.0 != 0
                && table
                    .actions(target, table.eof_symbol)
                    .contains(&Action::Accept))
            .then_some(meta.symbol_id)
        });
    if let Some(start) = accepting.next()
        && accepting.next().is_none()
    {
        return start;
    }

    // Some legacy tables expose only fragments of the automaton. Preserve
    // their name-based fallback, looking up names by column exactly once.
    let lhs: BTreeSet<_> = table.rules.iter().map(|rule| rule.lhs).collect();
    let mut meaningful = None;
    let mut fallback = None;
    for meta in &table.symbol_metadata {
        if meta.is_terminal || !lhs.contains(&meta.symbol_id) {
            continue;
        }
        if meta.name == "source_file" {
            return meta.symbol_id;
        }
        if !meta.name.starts_with('_') && !meta.name.contains("repeat") {
            meaningful.get_or_insert(meta.symbol_id);
        }
        fallback = Some(meta.symbol_id);
    }
    meaningful
        .or(fallback)
        .or_else(|| {
            table
                .symbol_metadata
                .iter()
                .find(|meta| !meta.is_terminal)
                .map(|meta| meta.symbol_id)
        })
        .unwrap_or(SymbolId(0))
}

/// Decode a TSParseAction into our Action enum
pub(super) fn decode_action(
    action: &TSParseAction,
    rules: &[ParseRule],
    rid_by_pair: &LegacyShapeMap,
) -> Action {
    // Based on Tree-sitter's encoding, action_type determines the action
    // The TSParseAction struct contains different data depending on action type

    // Tree-sitter action types using shared constants
    match action.action_type {
        x if x == TSActionTag::Shift as u8 => {
            // Shift action: move to a new state
            // The symbol field contains the state to shift to
            // extra field indicates if this is an "extra" token (whitespace, etc.)
            Action::Shift(StateId(action.symbol))
        }
        x if x == TSActionTag::Reduce as u8 => {
            // An explicit positional index takes precedence over legacy
            // shape inference. A missing or ambiguous legacy shape is
            // unusable in both debug and release builds.
            let id = if rules
                .get(usize::from(action.symbol))
                .is_some_and(|rule| rule.rhs_len == u16::from(action.child_count))
            {
                Some(action.symbol)
            } else {
                rid_by_pair
                    .get(&(action.symbol, action.child_count))
                    .copied()
                    .flatten()
            };
            match id {
                Some(rule) if rule != u16::MAX && usize::from(rule) < rules.len() => {
                    Action::Reduce(RuleId(rule))
                }
                _ => Action::Error,
            }
        }
        x if x == TSActionTag::Accept as u8 => {
            // Accept action: parsing complete
            Action::Accept
        }
        x if x == TSActionTag::Recover as u8 => {
            // Recover action: error recovery
            Action::Recover
        }
        x if x == TSActionTag::Error as u8 => {
            // Error action
            Action::Error
        }
        _ => {
            // Unknown action type // Expected: V for Recover
            Action::Error
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pure_parser::{ExternalScanner, TREE_SITTER_LANGUAGE_VERSION, TSRule};
    use adze_ir::ProductionId;

    #[test]
    fn padded_alias_storage_is_expanded_by_rule_width_when_shared() {
        let mut language = *sparse_language();
        let mut row = vec![0u16; usize::from(u16::MAX)];
        row[0] = 2;
        let rules = [TSRule {
            lhs: 2,
            rhs_len: 1,
            _pad: 0,
        }; 153];
        let map = [0u16; 153];
        let offsets = [0u16];
        language.production_count = 1;
        language.production_id_count = 1;
        language.max_alias_sequence_length = u16::MAX;
        language.alias_count = 1;
        language.alias_sequences = row.as_ptr();
        language.alias_map = offsets.as_ptr();
        language.production_id_map = map.as_ptr();
        language.rule_count = rules.len() as u16;
        language.rules = rules.as_ptr();
        let symbols = [SymbolId(0), SymbolId(11), SymbolId(77)];
        let syntax =
            decode_parse_rules(&language, &adze_ir::Grammar::new("padded".into()), &symbols);
        let aliases = decode_alias_sequences(&language, &symbols, &syntax);
        assert_eq!(aliases.len(), 153);
        assert!(aliases.iter().all(|row| *row == [Some(SymbolId(77))]));
    }

    #[test]
    fn legacy_reductions_require_a_unique_shape_or_explicit_rule() {
        let action = |symbol| TSParseAction {
            action_type: TSActionTag::Reduce as u8,
            extra: 0,
            child_count: 1,
            dynamic_precedence: 0,
            symbol,
        };
        let row = || ParseRule {
            lhs: SymbolId(17),
            rhs_len: 1,
        };
        let run = |rules: &[ParseRule], symbol| {
            decode_action(&action(symbol), rules, &build_reduce_rule_map(rules))
        };
        assert_eq!(run(&[row()], 17), Action::Reduce(RuleId(0)));
        assert_eq!(run(&[row(), row()], 0), Action::Reduce(RuleId(0)));
        assert_eq!(run(&[row(), row()], 1), Action::Reduce(RuleId(1)));
        assert_eq!(run(&[row(), row()], 17), Action::Error);
        assert_eq!(run(&[row(), row(), row()], 17), Action::Error);
        assert_eq!(run(&[row()], 18), Action::Error);
    }

    /// Sparse-production fixture: FEWER rules than production slots
    /// (`production_id_count = 5 > rule_count = 2`). The map stays
    /// rule-count sized (RuleId -> ProductionId); slot VALUES may exceed
    /// the rule count. Mirrors the tablegen truncation-direction pin
    /// (#1060): encode sizes by rule count, so decode must bound by it too.
    static SPARSE_PRODUCTION_ID_MAP: [u16; 2] = [4, 0];
    static SPARSE_RULES: [TSRule; 2] = [
        TSRule {
            lhs: 2,
            rhs_len: 1,
            _pad: 0,
        },
        TSRule {
            lhs: 2,
            rhs_len: 1,
            _pad: 0,
        },
    ];
    static SPARSE_SMALL_TABLE: [u16; 2] = [1, 0x8001];
    static SPARSE_SMALL_TABLE_MAP: [u32; 2] = [0, 2];
    static SPARSE_NAME_ERROR: &[u8] = b"end\0";
    static SPARSE_NAME_TOKEN: &[u8] = b"token\0";
    static SPARSE_NAME_NODE: &[u8] = b"node\0";

    /// Conflicts, states with equal GOTO rows, and public symbol IDs that are
    /// not the columns.
    #[cfg(feature = "glr")]
    #[test]
    fn packed_cells_answer_as_the_lists_do() {
        use crate::__private::align_true_glr_parse_table_to_language_symbols as align;
        use adze_glr_core::tables::Tables;

        let mut language = *sparse_language();
        // Columns 0 and 1 are terminals, and 2 is a nonterminal.
        let pairs = [
            1u16, 2, 1, 0x8001, 2, 1, 0, 0xFFFF, 1, 0x8002, 2, 1, 0, 0xFFFE,
        ];
        let offsets = [0u32, 6, 12, 14];
        let public = [0u16, 77, 11];
        let mode = crate::pure_parser::TSLexState {
            lex_state: 0,
            external_lex_state: 0,
        };
        let modes = [mode; 3];
        language.state_count = 3;
        language.small_parse_table = pairs.as_ptr();
        language.small_parse_table_map = offsets.as_ptr();
        language.public_symbol_map = public.as_ptr();
        language.lex_modes = modes.as_ptr();
        // The language borrows from this test, which outlives its use.
        // SAFETY: neither the language nor its tables leave this function.
        let language: &'static TSLanguage = unsafe { &*std::ptr::from_ref(&language) };

        let mut whole = decode_parse_table_with_start(language, SymbolId(11));
        align(language, &mut whole);
        let (mut rest, mut cells) = decode_packed_parse_table(language, SymbolId(11)).unwrap();
        align(language, &mut rest);
        cells.finish();
        let packed = Tables::packed(&rest, &cells);
        assert!(rest.action_table.is_empty());
        assert!(cells.lists().any(|list| list.len() == 2));
        assert_eq!(
            packed.actions(StateId(0), SymbolId(1)),
            [Action::Shift(StateId(2)), Action::Reduce(RuleId(0))]
        );
        assert_eq!(packed.goto(StateId(1), SymbolId(2)), Some(StateId(1)));
        for state in (0..5).map(StateId) {
            for symbol in (0..5).map(SymbolId) {
                assert_eq!(packed.actions(state, symbol), whole.actions(state, symbol));
                assert_eq!(packed.goto(state, symbol), whole.goto(state, symbol));
            }
            let row = |tables: Tables<'_>| {
                let cells = tables.cells(state)?;
                Some(cells.map(<[Action]>::to_vec).collect::<Vec<_>>())
            };
            assert_eq!(row(packed), row((&whole).into()));
        }
        assert_eq!(rest.goto_indexing, whole.goto_indexing);
        whole.action_table.clear();
        whole.goto_table.clear();
        assert_eq!(format!("{rest:?}"), format!("{whole:?}"));
    }

    /// Large languages have over ten million cells, so empty room counts.
    #[test]
    fn decoded_actions_take_no_spare_room() {
        let language = sparse_language();
        let table = decode_parse_table(language);
        assert!(
            table
                .action_table
                .iter()
                .flatten()
                .any(|cell| !cell.is_empty())
        );
        for row in &table.action_table {
            assert_eq!(row.len(), terminal_column_count(language));
            assert_eq!(row.capacity(), row.len());
            assert!(row.iter().all(|cell| cell.capacity() == cell.len()));
        }
    }

    fn sparse_language() -> &'static TSLanguage {
        let symbol_names = Box::leak(Box::new([
            SPARSE_NAME_ERROR.as_ptr(),
            SPARSE_NAME_TOKEN.as_ptr(),
            SPARSE_NAME_NODE.as_ptr(),
        ]));
        Box::leak(Box::new(TSLanguage {
            version: TREE_SITTER_LANGUAGE_VERSION,
            symbol_count: 3,
            alias_count: 0,
            token_count: 2,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 0,
            production_id_count: 5,
            field_count: 0,
            max_alias_sequence_length: 0,
            production_id_map: SPARSE_PRODUCTION_ID_MAP.as_ptr(),
            parse_table: std::ptr::null(),
            small_parse_table: SPARSE_SMALL_TABLE.as_ptr(),
            small_parse_table_map: SPARSE_SMALL_TABLE_MAP.as_ptr(),
            parse_actions: std::ptr::null(),
            symbol_names: symbol_names.as_ptr(),
            field_names: std::ptr::null(),
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: std::ptr::null(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: std::ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
            production_lhs_index: std::ptr::null(),
            production_count: 5,
            eof_symbol: 0,
            rules: SPARSE_RULES.as_ptr(),
            rule_count: 2,
        }))
    }

    #[test]
    fn test_legacy_partial_table_falls_back_to_the_public_rule_id() {
        // One reduction, no accepting transition, and a nonterminal ID
        // numerically below the terminal count.
        static IDS: [u16; 3] = [0, 93, 1];
        let language = Box::leak(Box::new(TSLanguage {
            public_symbol_map: IDS.as_ptr(),
            ..*sparse_language()
        }));
        let table = decode_parse_table(language);
        assert_eq!(table.start_symbol, SymbolId(1));
        assert_eq!(table.grammar.explicit_start_symbol(), Some(SymbolId(1)));
        assert_eq!(table.rules[0].lhs, table.start_symbol);
    }

    #[test]
    fn test_sparse_production_table_decodes_with_syntax_rule_identity() {
        let table = decode_parse_table(sparse_language());

        assert_eq!(table.rules.len(), 2);
        assert_eq!(
            table.grammar.production_ids.get(&RuleId(0)),
            Some(&ProductionId(4))
        );
        assert_eq!(
            table.grammar.production_ids.get(&RuleId(1)),
            Some(&ProductionId(0))
        );
        // Slot 4 names metadata, never syntax: the reduce keeps RuleId(0).
        match table.action_table[0][1][0] {
            Action::Reduce(RuleId(rule_id)) => assert_eq!(rule_id, 0),
            ref action => panic!("expected mapped reduce action, got {action:?}"),
        }
    }

    #[test]
    fn test_sparse_production_bound_rejects_ids_at_or_above_rule_count() {
        let lang = sparse_language();
        let reduce = |rule_id: u16| decode_small_action(lang, 0x8000 | (rule_id as usize + 1), 2);

        // Valid rule ids decode with syntax identity, however sparse the slots.
        assert!(matches!(reduce(0), Some(Action::Reduce(RuleId(0)))));
        assert!(matches!(reduce(1), Some(Action::Reduce(RuleId(1)))));
        // Rule ids inside `production_id_count` but at/above `rule_count` are
        // rejected: the old production-count bound admitted them and read
        // past the rule-count-sized map.
        assert_eq!(reduce(2), None);
        assert_eq!(reduce(4), None);
        assert_eq!(reduce(5), None);
        // Underflowing encode (rule "minus one") and Accept arm are unaffected.
        assert_eq!(decode_small_action(lang, 0x8000, 2), None);
        assert_eq!(decode_small_action(lang, 0, 2), None);
        assert_eq!(decode_small_action(lang, 0xFFFD, 2), Some(Action::Recover));
        assert_eq!(decode_small_action(lang, 0xFFFE, 2), None);
        assert_eq!(decode_small_action(lang, 0xFFFF, 2), Some(Action::Accept));
        assert_eq!(decode_small_action(lang, 0xFFFF, 2), Some(Action::Accept));

        // Executable form of the map-sizing contract: the old
        // `id < production_id_count` bound and the current
        // `id < rule_count` bound agree on every valid rule id and differ
        // exactly on the sparse window `[rule_count, production_id_count)`.
        let (rule_count, production_id_count) =
            (lang.rule_count as usize, lang.production_id_count as usize);
        assert!(
            rule_count < production_id_count,
            "fixture must be sparse: production_id_count > rule_count"
        );
        for id in 0..=production_id_count {
            let old_admits = id < production_id_count;
            let new_admits = id < rule_count;
            if id < rule_count {
                assert!(
                    old_admits && new_admits,
                    "valid rule id {id} admitted by both"
                );
            } else if id < production_id_count {
                assert!(
                    old_admits && !new_admits,
                    "sparse-window id {id}: old bound admits, rule-count bound rejects"
                );
            } else {
                assert!(!old_admits && !new_admits, "id {id} beyond both bounds");
            }
        }
    }
}
