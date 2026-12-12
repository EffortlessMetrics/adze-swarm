#[cfg(feature = "with-grammars")]
#[test]
fn test_json_empty_object_path() {
    use ts_bridge::Action;

    let grammar = ts_bridge::json_language().expect("linked grammar");
    let data = ts_bridge::extract_language(&grammar).expect("extract the linked grammar");
    let symbol = |name: &str| {
        data.symbols
            .iter()
            .position(|s| s.name == name)
            .expect("JSON grammar symbol") as u16
    };
    let actions = |state, symbol| {
        data.actions
            .iter()
            .find(|a| a.state == state && a.symbol == symbol)
            .expect("expected action cell")
            .actions
            .as_slice()
    };

    // The initial Tree-sitter state is 1. Follow the two shifts instead of
    // relying on generated state numbers for the empty object production.
    let mut state = 1;
    for token in ["{", "}"] {
        let [
            Action::Shift {
                state: next,
                extra: false,
                ..
            },
        ] = actions(state, symbol(token))
        else {
            panic!("expected a shift for {token}");
        };
        state = *next;
    }
    let [Action::Reduce { rule, .. }] = actions(state, data.eof_symbol) else {
        panic!("expected a reduction at EOF");
    };
    let object = &data.rules[usize::from(*rule)];
    assert_eq!(object.lhs, symbol("object"));
    assert_eq!(object.rhs_len, 2);
    assert!(
        data.gotos
            .iter()
            .any(|g| { g.state == 1 && g.symbol == object.lhs && g.next_state.is_some() })
    );
}
