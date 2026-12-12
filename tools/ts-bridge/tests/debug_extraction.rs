#![cfg(feature = "with-grammars")]

use ts_bridge::ffi::{TsbAction, TsbActionKind};

#[test]
fn debug_extraction_state_0() {
    let lang = ts_bridge::json_language().expect("linked grammar");
    let (symbols, states, tokens, _, _) = lang.counts();
    assert_eq!(lang.symbol_name(1), "{");
    let mut actions = [TsbAction::default(); 2];
    let recovery = lang.entry(0, 1).expect("recovery on opening brace");
    assert_eq!(recovery.unpack(&mut actions), 1);
    assert_eq!(actions[0].kind, TsbActionKind::Recover);

    // Only the action count reported by the cell can be read, even when
    // handed a larger output slice. No read is needed for an empty slice.
    let opening = lang.entry(1, 1).expect("opening brace");
    assert_eq!(opening.unpack(&mut []), 0);
    assert_eq!(opening.unpack(&mut actions), 1);
    assert_eq!(actions[0].kind, TsbActionKind::Shift);
    let closing = lang
        .entry(u32::from(actions[0].state), 3)
        .expect("closing brace");
    assert_eq!(closing.unpack(&mut actions), 1);
    assert_eq!(actions[0].kind, TsbActionKind::Shift);

    assert!(lang.entry(states, 0).is_none());
    assert!(lang.entry(1, tokens).is_none());
    assert_eq!(lang.next_state(1, symbols), 0);
    assert_eq!(lang.next_state(states, 0), 0);
    assert_eq!(lang.symbol_name(1 << 16), "");
    assert!(!lang.symbol_metadata(symbols).visible);
}
