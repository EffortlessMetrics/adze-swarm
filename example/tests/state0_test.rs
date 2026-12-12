/// Test that verifies state 0 has token actions after desugaring
/// This test ensures the "state 0 bug" is fixed where pattern wrappers
/// prevented the parser from accepting any input.
#[cfg(feature = "pure-rust")]
#[test]
fn test_state0_has_token_actions() {
    // Import the symbols from the arithmetic module
    use adze_example::arithmetic::{LANGUAGE, SMALL_PARSE_TABLE, SMALL_PARSE_TABLE_MAP};

    // Access the language structure and tables directly
    let lang = &LANGUAGE;
    let parse_table_data = SMALL_PARSE_TABLE;
    let parse_table_map = SMALL_PARSE_TABLE_MAP;

    // State 0 starts at index 0 in the map
    let state0_start = parse_table_map[0] as usize;
    let state0_end = parse_table_map[1] as usize;

    // Extract state 0's entries
    let state0_entries = &parse_table_data[state0_start..state0_end];

    // State 0 entries are pairs: (symbol_index, action)
    assert!(
        state0_entries.len() >= 2,
        "State 0 should have at least one entry"
    );
    assert!(
        state0_entries.len().is_multiple_of(2),
        "State 0 entries should be pairs"
    );

    // Check if any entry is a token (symbol_index < token_count)
    let mut has_token_action = false;
    for entry in state0_entries.chunks_exact(2) {
        let symbol_index = entry[0];
        let action = entry[1];

        // Tokens have indices less than token_count
        if symbol_index < lang.token_count as u16 {
            has_token_action = true;

            // Verify it's a shift action (action < 0x8000 means shift)
            assert!(
                action < 0x8000 && u32::from(action) < lang.state_count,
                "Token {} in state 0 should have a shift action, got {:04x}",
                symbol_index,
                action
            );
        }
    }

    assert!(
        has_token_action,
        "State 0 must have at least one token action to accept input. \
         This indicates the pattern wrapper desugaring didn't work."
    );
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_parse_arithmetic_expression() {
    use adze_example::arithmetic::{
        LANGUAGE, SMALL_PARSE_TABLE,
        grammar::{self, Expression::*},
    };

    assert!(LANGUAGE.token_count > 0);
    assert!(LANGUAGE.state_count > 0);
    assert!(LANGUAGE.symbol_count > 0);
    assert!(!SMALL_PARSE_TABLE.is_empty());

    let input = "1 - 2 * 3";
    let document = grammar::parse_document(input).unwrap();
    assert!(document.diagnostics().is_empty());
    let product = Mul(Box::new(Number(2)), (), Box::new(Number(3)));
    let expected = Sub(Box::new(Number(1)), (), Box::new(product));
    assert_eq!(document.ast::<grammar::Expression>().unwrap(), expected);
    assert_eq!(grammar::parse(input).unwrap(), expected);
}
