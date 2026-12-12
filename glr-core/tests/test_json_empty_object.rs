//! The empty object has an ordinary shift and reduction path.
#![cfg(feature = "json-parity")]

#[path = "support/json_table.rs"]
mod json_table;
use json_table::{load, symbol};

use adze_glr_core::Action;

#[test]
fn test_json_empty_object_parses() {
    let table = load();
    let mut state = table.initial_state;
    for token in ["{", "}"] {
        let [Action::Shift(next)] = table.actions(state, symbol(&table, token)) else {
            panic!("expected a single shift for {token} from {state:?}");
        };
        state = *next;
    }
    let [Action::Reduce(rule)] = table.actions(state, table.eof()) else {
        panic!("expected a reduction after the closing brace");
    };
    let object = symbol(&table, "object");
    assert_eq!(table.rule(*rule), (object, 2));
    assert!(table.goto(table.initial_state, object).is_some());
}
