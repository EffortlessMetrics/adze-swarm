#![cfg(feature = "with-grammars")]

use std::collections::HashMap;
use ts_bridge::{
    extract_language,
    ffi::{TsbAction, TsbActionKind},
    json_language,
    schema::Action,
};

#[test]
fn parity_actions_and_gotos_json() {
    // 1) Load language + extract tables
    let lang = json_language().expect("linked grammar");
    let data = extract_language(&lang).expect("extract language");

    let (symc, stc, tokc, extc, _lstc) = lang.counts();

    let term_boundary = tokc;
    assert_eq!(data.token_count + data.external_token_count, term_boundary);
    assert_eq!(data.external_token_count, extc);

    // Sanity: counts agree with extractor
    // Note: data.symbol_count includes 1 extra for our synthetic EOF sentinel
    assert_eq!(data.symbol_count, symc + 1, "symbol_count mismatch");
    assert_eq!(data.state_count, stc, "state_count mismatch");

    // 2) Index extracted tables for O(1) lookup
    //    actions: key = (state, symbol) -> Vec<Action>
    let mut act_map: HashMap<(u16, u16), &Vec<Action>> = HashMap::new();
    for cell in &data.actions {
        act_map.insert((cell.state, cell.symbol), &cell.actions);
    }
    //    gotos: key = (state, symbol) -> next_state (if any)
    let mut goto_map: HashMap<(u16, u16), u16> = HashMap::new();
    for cell in &data.gotos {
        if let Some(next) = cell.next_state {
            goto_map.insert((cell.state, cell.symbol), next);
        }
    }

    // Exhaust all coordinates, including absent cells, in the linked grammar.
    for s in 0..stc as u16 {
        for x in 0..symc as u16 {
            if (x as u32) < term_boundary {
                // Terminal cell: compare actions
                if let Some(entry) = lang.entry(s as u32, x as u32) {
                    let hdr = entry.header();
                    let mut buf = vec![TsbAction::default(); hdr.count as usize];
                    let n = entry.unpack(&mut buf);
                    assert_eq!(n, hdr.count as usize, "unpack count mismatch at ({s},{x})");

                    let got = act_map.get(&(s, x)).map(|v| v.as_slice()).unwrap_or(&[]);
                    assert_eq!(
                        got.len(),
                        n,
                        "action count diff at ({s},{x}): expected {}, got {}",
                        n,
                        got.len()
                    );

                    for (i, a) in buf.iter().enumerate() {
                        let ea = &got[i];
                        match (a.kind, ea) {
                            (TsbActionKind::Shift, Action::Shift { state, extra, rep }) => {
                                assert_eq!((*extra, *rep), (a.extra, a.repetition));
                                assert_eq!(*state, a.state, "shift state diff at ({s},{x})");
                            }
                            (TsbActionKind::Reduce, Action::Reduce { rule, dyn_prec }) => {
                                assert_eq!(
                                    *dyn_prec, a.dynamic_precedence,
                                    "dyn_prec diff at ({s},{x})"
                                );
                                // We can't compare rule numbers directly (they're assigned),
                                // but we can check (lhs, rhs_len, production_id) matches the rule metadata.
                                let r = &data.rules[*rule as usize];
                                assert_eq!(r.lhs, a.lhs, "lhs diff at ({s},{x})");
                                assert_eq!(r.rhs_len, a.rhs_len, "rhs_len diff at ({s},{x})");
                                assert_eq!(
                                    r.production_id, a.production_id,
                                    "prod_id diff at ({s},{x})"
                                );
                            }
                            (TsbActionKind::Accept, Action::Accept) => {}
                            (TsbActionKind::Recover, Action::Recover) => {}
                            // All other cases are mismatches
                            _ => panic!(
                                "action kind mismatch at ({s},{x}): runtime {:?}, extracted {:?}",
                                a.kind, ea
                            ),
                        }
                    }
                } else {
                    // No actions expected
                    let got = act_map.get(&(s, x)).map(|v| v.len()).unwrap_or(0);
                    assert_eq!(got, 0, "unexpected actions at ({s},{x})");
                }
            } else {
                // Nonterminal cell: compare goto (next state)
                let next_rt = lang.next_state(s as u32, x as u32);
                match goto_map.get(&(s, x)).copied() {
                    Some(nxt) => assert_eq!(
                        nxt as u32, next_rt,
                        "goto diff at ({s},{x}): expected {}, got {}",
                        nxt, next_rt
                    ),
                    None => assert_eq!(
                        next_rt, 0,
                        "unexpected goto at ({s},{x}): runtime returned {}",
                        next_rt
                    ),
                }
            }
        }
    }
    // 4) Start symbol check
    let rt_start = lang.detect_start_symbol();
    assert_eq!(
        data.start_symbol as u32, rt_start,
        "start symbol mismatch: extracted {}, runtime {}",
        data.start_symbol, rt_start
    );

    println!("✅ Parity test passed for JSON grammar!");
    println!("   - {} states, {} symbols", stc, symc);
    println!("   - {} checked cells", stc * symc);
    println!(
        "   - {} action cells, {} goto cells",
        data.actions.len(),
        data.gotos.len()
    );
    println!("   - {} rules", data.rules.len());
}

#[test]
fn parity_metadata_json() {
    // Test symbol names
    let lang = json_language().expect("linked grammar");
    let data = extract_language(&lang).expect("extract language");

    // Verify symbol names
    for (i, sym) in data.symbols.iter().enumerate() {
        let name = lang.symbol_name(i as u32);
        assert_eq!(
            sym.name, name,
            "symbol name mismatch at {}: extracted '{}', runtime '{}'",
            i, sym.name, name
        );
    }

    println!("✅ Metadata parity test passed for JSON grammar!");
}
