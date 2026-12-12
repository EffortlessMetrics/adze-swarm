use crate::ffi::{SafeLang, TsbActionKind};
use crate::schema::*;
use std::collections::{BTreeMap, HashSet};

/// Read the parse tables of a compiled Tree-sitter grammar.
///
/// # Safety
/// The function must be a trusted Tree-sitter language entry point. Its
/// result must be null or a valid, immutable language for the entire call.
pub unsafe fn extract(
    language_fn: unsafe extern "C" fn() -> *const crate::ffi::TSLanguage,
) -> anyhow::Result<ParseTableData> {
    // SAFETY: The caller supplies a valid entry point and keeps its library
    // loaded until all table data has been copied into the result.
    let lang = unsafe { SafeLang::from_raw(language_fn()) }?;
    extract_language(&lang)
}

/// Copy the tables of an already checked language.
pub fn extract_language(lang: &SafeLang<'_>) -> anyhow::Result<ParseTableData> {
    let (symc, stc, tokc, extc, _) = lang.counts();

    // IDs, including our synthetic EOF (symc), must fit in the wire format.
    anyhow::ensure!(
        (1..=u16::MAX as u32).contains(&symc),
        "invalid symbol count {symc}"
    );
    anyhow::ensure!(
        (1..=u16::MAX as u32).contains(&stc),
        "invalid state count {stc}"
    );
    // The terminal domain includes Tree-sitter's built-in end symbol.
    anyhow::ensure!(extc < tokc && tokc <= symc, "invalid token counts");
    // Upstream includes scanner tokens in token_count. The bridge schema
    // splits them out so their sum is the first nonterminal column.
    let term_boundary = tokc;

    // Symbol metadata (names, visibility, etc.)
    let mut symbols = Vec::with_capacity(symc as usize);
    for s in 0..symc {
        let meta = lang.symbol_metadata(s);
        symbols.push(Symbol {
            name: lang.symbol_name(s),
            visible: meta.visible,
            named: meta.named,
        });
    }

    // collect actions and rules
    let mut actions = Vec::<ActionCell>::new();
    let mut gotos = Vec::<GotoCell>::new();

    // (lhs,rhs_len,prod_id) -> rule_id
    let mut rule_ids: BTreeMap<(u16, u16, u16), u16> = BTreeMap::new();

    // Reuse the allocation, growing to fit the full conflict set in a cell.
    let mut buf = Vec::new();

    for state in 0..stc {
        for sym in 0..term_boundary {
            if let Some(entry) = lang.entry(state, sym) {
                let count = usize::from(entry.header().count);
                if buf.len() < count {
                    buf.resize(count, crate::ffi::TsbAction::default());
                }
                let n = entry.unpack(&mut buf);
                anyhow::ensure!(
                    n == count,
                    "incomplete actions for state {state}, symbol {sym}"
                );

                let mut seq = Vec::with_capacity(n);
                for a in &buf[..n] {
                    match a.kind {
                        TsbActionKind::Shift => {
                            seq.push(Action::Shift {
                                state: a.state,
                                extra: a.extra,
                                rep: a.repetition,
                            });
                        }
                        TsbActionKind::Reduce => {
                            let key = (a.lhs, a.rhs_len, a.production_id);
                            let next_id = rule_ids.len();
                            let rid = match rule_ids.entry(key) {
                                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                                std::collections::btree_map::Entry::Vacant(entry) => {
                                    *entry.insert(u16::try_from(next_id)?)
                                }
                            };
                            seq.push(Action::Reduce {
                                rule: rid,
                                dyn_prec: a.dynamic_precedence,
                            });
                        }
                        TsbActionKind::Accept => seq.push(Action::Accept),
                        TsbActionKind::Recover => seq.push(Action::Recover),
                    }
                }
                actions.push(ActionCell {
                    state: state as u16,
                    symbol: sym as u16,
                    actions: seq,
                });
            }
        }

        // Gotos for nonterminals
        for a in term_boundary..symc {
            let ns = lang.next_state(state, a);
            if ns != 0 {
                gotos.push(GotoCell {
                    state: state as u16,
                    symbol: a as u16,
                    next_state: Some(ns as u16),
                });
            }
        }
    }

    // finalize stable rules in index order
    let mut rules = vec![
        Rule {
            lhs: 0,
            rhs_len: 0,
            production_id: 0
        };
        rule_ids.len()
    ];
    for (k, v) in rule_ids {
        rules[v as usize] = Rule {
            lhs: k.0,
            rhs_len: k.1,
            production_id: k.2,
        };
    }

    // In Tree-sitter: ts_builtin_sym_end = 0, ts_builtin_sym_error = -1
    // Allocate a new symbol ID just past Tree-sitter's symbol space for EOF
    let eof_symbol: u16 = symc as u16;

    // The total symbol count now includes our synthetic EOF sentinel
    let symbol_count = eof_symbol as u32 + 1;

    // Copy Tree-sitter's symbol 0 (ts_builtin_sym_end) actions to our EOF sentinel
    // This ensures the driver's EOF phase sees the right accept/reduce actions
    let ts_end_sym = 0u16; // Tree-sitter's builtin end-of-input symbol
    if eof_symbol != ts_end_sym {
        // Find all action cells for symbol 0 and duplicate them for our EOF
        let mut eof_actions = Vec::new();
        for cell in &actions {
            if cell.symbol == ts_end_sym {
                eof_actions.push(ActionCell {
                    state: cell.state,
                    symbol: eof_symbol,
                    actions: cell.actions.clone(),
                });
            }
        }
        actions.extend(eof_actions);

        // Ensure EOF column exists in every state (defensive check)
        #[cfg(debug_assertions)]
        {
            let states_with_eof: HashSet<u16> = actions
                .iter()
                .filter(|c| c.symbol == eof_symbol)
                .map(|c| c.state)
                .collect();
            let states_with_ts_end: HashSet<u16> = actions
                .iter()
                .filter(|c| c.symbol == ts_end_sym)
                .map(|c| c.state)
                .collect();
            debug_assert_eq!(
                states_with_eof, states_with_ts_end,
                "EOF column must exist in exactly the same states as TS end column"
            );
        }
    }

    // Derive the start symbol from a nonterminal whose next state accepts EOF.
    let accept_states: HashSet<u16> = actions
        .iter()
        .filter(|c| c.symbol == eof_symbol && c.actions.iter().any(|a| matches!(a, Action::Accept)))
        .map(|c| c.state)
        .collect();

    // Tree-sitter starts at state 1. Prefer that row over the error state
    // and other rows that can also have a transition to an accepting state.
    let start_symbol = gotos
        .iter()
        .filter(|edge| {
            edge.next_state
                .is_some_and(|to| accept_states.contains(&to))
        })
        .min_by_key(|edge| (edge.state != 1, edge.state))
        .map(|edge| edge.symbol)
        .ok_or_else(|| anyhow::anyhow!("no accepting start transition"))?;

    Ok(ParseTableData {
        version: 1,
        ts_language_version: lang.version(),
        symbol_count,
        state_count: stc,
        token_count: tokc - extc,
        external_token_count: extc,
        eof_symbol,
        start_symbol,
        symbols,
        rules,
        actions,
        gotos,
    })
}
