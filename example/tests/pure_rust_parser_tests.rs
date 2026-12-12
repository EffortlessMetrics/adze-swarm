#![cfg(feature = "pure-rust")]

use adze_example::arithmetic::{LANGUAGE, SMALL_PARSE_TABLE, SMALL_PARSE_TABLE_MAP};

#[test]
fn test_state0_has_token_actions() {
    assert_eq!(LANGUAGE.large_state_count, 0);
    assert_eq!(
        SMALL_PARSE_TABLE_MAP.len(),
        LANGUAGE.state_count as usize + 1
    );
    assert_eq!(SMALL_PARSE_TABLE_MAP[0], 0);
    assert_eq!(
        SMALL_PARSE_TABLE_MAP.last().copied().unwrap() as usize,
        SMALL_PARSE_TABLE.len()
    );
    for (state, offsets) in SMALL_PARSE_TABLE_MAP.windows(2).enumerate() {
        let row = SMALL_PARSE_TABLE
            .get(offsets[0] as usize..offsets[1] as usize)
            .expect("compressed row must be inside the table");
        assert!(
            row.len().is_multiple_of(2),
            "incomplete entry in state {state}"
        );
        for entry in row.chunks_exact(2) {
            assert!(u32::from(entry[0]) < LANGUAGE.symbol_count);
        }
    }

    let start = &SMALL_PARSE_TABLE[..SMALL_PARSE_TABLE_MAP[1] as usize];
    assert!(
        start.chunks_exact(2).any(|entry| {
            u32::from(entry[0]) < LANGUAGE.token_count && u32::from(entry[1]) < LANGUAGE.state_count
        }),
        "the initial state must be able to shift a token"
    );
}
