//! Check the extracted end-of-input and start-symbol mappings.
#![cfg(feature = "json-parity")]

#[path = "support/json_table.rs"]
mod json_table;
use json_table::{load, symbol};

use adze_glr_core::Action;

#[test]
fn test_json_empty_object_debug() {
    let table = load();
    let end = symbol(&table, "end");
    let eof = table.eof();
    assert_ne!(end, eof);
    for state in 0..table.state_count {
        let state = adze_ir::StateId(state as u16);
        assert_eq!(
            table.actions(state, end),
            table.actions(state, eof),
            "EOF actions differ in {state:?}"
        );
    }
    let accepted = table
        .goto(table.initial_state, table.start_symbol())
        .expect("initial goto for the document");
    assert_eq!(table.actions(accepted, eof), &[Action::Accept]);
}
