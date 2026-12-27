#![cfg(all(feature = "pure-rust", feature = "glr", feature = "ts-compat"))]

use adze::decoder::{decode_grammar, decode_grammar_with_patterns, decode_parse_table};
use adze::pure_parser::{ExternalScanner, TSLanguage, TSLexState, TSParseAction, TSRule};
use adze_glr_core::Action;
use adze_glr_core::conflict_inspection::{cell_has_conflict, count_conflicts};
use adze_ir::{RuleId, StateId, SymbolId};
use std::ptr;

static SYMBOL_NAME_END: &[u8] = b"end\0";
static SYMBOL_NAME_NUM: &[u8] = b"num\0";
static SYMBOL_NAME_START: &[u8] = b"start\0";
static FIELD_NAME_VALUE: &[u8] = b"value\0";

#[repr(transparent)]
struct SymbolNames([*const u8; 3]);
unsafe impl Sync for SymbolNames {}

static SYMBOL_NAMES: SymbolNames = SymbolNames([
    SYMBOL_NAME_END.as_ptr(),
    SYMBOL_NAME_NUM.as_ptr(),
    SYMBOL_NAME_START.as_ptr(),
]);

#[repr(transparent)]
struct FieldNames([*const u8; 1]);
unsafe impl Sync for FieldNames {}

static FIELD_NAMES: FieldNames = FieldNames([FIELD_NAME_VALUE.as_ptr()]);

static SYMBOL_METADATA: [u8; 3] = [
    0x00, // EOF
    0x03, // num: visible + named terminal
    0x02, // start: named nonterminal
];

// All states use Tree-sitter small-table rows:
// state 0: num shifts to state 1, start goto state 2
// state 1: EOF reduces production 0
// state 2: EOF accepts
static SMALL_PARSE_TABLE: [u16; 8] = [
    1, 1, // symbol 1 => Shift(1)
    2, 2, // symbol 2 => goto StateId(2)
    0, 0x8001, // EOF => Reduce(RuleId(0))
    0, 0xFFFF, // EOF => Accept
];

static SMALL_PARSE_TABLE_MAP: [u32; 4] = [0, 4, 6, 8];
static LEX_MODES: [TSLexState; 3] = [
    TSLexState {
        lex_state: 0,
        external_lex_state: 0,
    },
    TSLexState {
        lex_state: 7,
        external_lex_state: 0,
    },
    TSLexState {
        lex_state: 3,
        external_lex_state: 0,
    },
];
static PUBLIC_SYMBOL_MAP: [u16; 3] = [0, 5, 9];
static PRIMARY_STATE_IDS: [u16; 3] = [0, 1, 2];
static PRODUCTION_ID_MAP: [u16; 1] = [0];
static PRODUCTION_LHS_INDEX: [u16; 1] = [2];
static TS_RULES: [TSRule; 1] = [TSRule {
    lhs: 2,
    rhs_len: 1,
    _pad: 0,
}];
static ALIAS_MAP: [u16; 1] = [0];
static ALIAS_SEQUENCES: [u16; 1] = [1];
static FIELD_MAP_SLICES: [u16; 2] = [0, 1];
static FIELD_MAP_ENTRIES: [u16; 2] = [0, 0];
static PARSE_ACTIONS: [TSParseAction; 1] = [TSParseAction {
    action_type: 3,
    extra: 0,
    child_count: 1,
    dynamic_precedence: 0,
    symbol: 0,
}];

static EXT_SYMBOL_NAME_END: &[u8] = b"end\0";
static EXT_SYMBOL_NAME_NUM: &[u8] = b"num\0";
static EXT_SYMBOL_NAME_INDENT: &[u8] = b"indent\0";
static EXT_SYMBOL_NAME_START: &[u8] = b"start\0";

#[repr(transparent)]
struct ExternalSymbolNames([*const u8; 4]);
unsafe impl Sync for ExternalSymbolNames {}

static EXTERNAL_SYMBOL_NAMES: ExternalSymbolNames = ExternalSymbolNames([
    EXT_SYMBOL_NAME_END.as_ptr(),
    EXT_SYMBOL_NAME_NUM.as_ptr(),
    EXT_SYMBOL_NAME_INDENT.as_ptr(),
    EXT_SYMBOL_NAME_START.as_ptr(),
]);

static EXTERNAL_SYMBOL_METADATA: [u8; 4] = [
    0x00, // EOF
    0x03, // num: visible + named terminal
    0x03, // indent: visible + named external terminal
    0x02, // start: named nonterminal
];
static EXTERNAL_PUBLIC_SYMBOL_MAP: [u16; 4] = [0, 5, 8, 9];
static EXTERNAL_SMALL_PARSE_TABLE: [u16; 1] = [0];
static EXTERNAL_SMALL_PARSE_TABLE_MAP: [u32; 3] = [0, 0, 0];
static EXTERNAL_LEX_MODES: [TSLexState; 2] = [
    TSLexState {
        lex_state: 4,
        external_lex_state: 0,
    },
    TSLexState {
        lex_state: 7,
        external_lex_state: 1,
    },
];
static EXTERNAL_PRIMARY_STATE_IDS: [u16; 2] = [0, 1];
static EXTERNAL_SCANNER_STATES: [bool; 2] = [true, false];
static EXTERNAL_SCANNER_SYMBOL_MAP: [u16; 1] = [2];

// Combined fixture:
// - sparse public symbol IDs
// - one external terminal
// - non-zero lex modes and external scanner state bits
// - alias sequence data
// - field-map data
// - compressed small-table action/goto rows
static COMBINED_SMALL_PARSE_TABLE: [u16; 8] = [
    2, 1, // external indent => Shift(1)
    3, 2, // start => goto StateId(2)
    0, 0x8001, // EOF => Reduce(RuleId(0))
    0, 0xFFFF, // EOF => Accept
];
static COMBINED_SMALL_PARSE_TABLE_MAP: [u32; 4] = [0, 4, 6, 8];
static COMBINED_LEX_MODES: [TSLexState; 3] = [
    TSLexState {
        lex_state: 4,
        external_lex_state: 0,
    },
    TSLexState {
        lex_state: 7,
        external_lex_state: 1,
    },
    TSLexState {
        lex_state: 3,
        external_lex_state: 0,
    },
];
static COMBINED_PRIMARY_STATE_IDS: [u16; 3] = [0, 1, 2];
static COMBINED_PRODUCTION_ID_MAP: [u16; 1] = [0];
static COMBINED_PRODUCTION_LHS_INDEX: [u16; 1] = [3];
static COMBINED_TS_RULES: [TSRule; 1] = [TSRule {
    lhs: 3,
    rhs_len: 1,
    _pad: 0,
}];
static COMBINED_ALIAS_MAP: [u16; 1] = [0];
static COMBINED_ALIAS_SEQUENCES: [u16; 1] = [2];
static COMBINED_FIELD_MAP_SLICES: [u16; 2] = [0, 1];
static COMBINED_FIELD_MAP_ENTRIES: [u16; 2] = [0, 0];
static COMBINED_EXTERNAL_SCANNER_STATES: [bool; 3] = [true, false, true];
static COMBINED_EXTERNAL_SCANNER_SYMBOL_MAP: [u16; 1] = [2];

// Synthetic conflict fixture:
// - state 0 stores two entries for the same terminal symbol;
// - decode must preserve them as one multi-action Shift/Reduce cell;
// - conflict inspection must still see the decoded cell as GLR-relevant.
static CONFLICT_SMALL_PARSE_TABLE: [u16; 6] = [
    1, 1, // num => Shift(1)
    1, 0x8001, // num => Reduce(RuleId(0))
    0, 0xFFFF, // EOF => Accept
];
static CONFLICT_SMALL_PARSE_TABLE_MAP: [u32; 3] = [0, 4, 6];
static CONFLICT_LEX_MODES: [TSLexState; 2] = [
    TSLexState {
        lex_state: 0,
        external_lex_state: 0,
    },
    TSLexState {
        lex_state: 7,
        external_lex_state: 0,
    },
];
static CONFLICT_PRIMARY_STATE_IDS: [u16; 2] = [0, 1];

static LANGUAGE: TSLanguage = TSLanguage {
    version: 15,
    symbol_count: 3,
    alias_count: 1,
    token_count: 2,
    external_token_count: 0,
    state_count: 3,
    large_state_count: 0,
    production_id_count: 1,
    field_count: 1,
    max_alias_sequence_length: 1,
    production_id_map: PRODUCTION_ID_MAP.as_ptr(),
    parse_table: ptr::null(),
    small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
    small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
    parse_actions: PARSE_ACTIONS.as_ptr(),
    symbol_names: SYMBOL_NAMES.0.as_ptr(),
    field_names: FIELD_NAMES.0.as_ptr(),
    field_map_slices: FIELD_MAP_SLICES.as_ptr(),
    field_map_entries: FIELD_MAP_ENTRIES.as_ptr(),
    symbol_metadata: SYMBOL_METADATA.as_ptr(),
    public_symbol_map: PUBLIC_SYMBOL_MAP.as_ptr(),
    alias_map: ALIAS_MAP.as_ptr(),
    alias_sequences: ALIAS_SEQUENCES.as_ptr(),
    lex_modes: LEX_MODES.as_ptr(),
    lex_fn: None,
    keyword_lex_fn: None,
    keyword_capture_token: 0,
    external_scanner: ExternalScanner {
        states: ptr::null(),
        symbol_map: ptr::null(),
        create: None,
        destroy: None,
        scan: None,
        serialize: None,
        deserialize: None,
    },
    primary_state_ids: PRIMARY_STATE_IDS.as_ptr(),
    production_lhs_index: PRODUCTION_LHS_INDEX.as_ptr(),
    production_count: 1,
    eof_symbol: 0,
    rules: TS_RULES.as_ptr(),
    rule_count: 1,
};

static LANGUAGE_WITH_EXTERNAL: TSLanguage = TSLanguage {
    version: 15,
    symbol_count: 4,
    alias_count: 0,
    token_count: 2,
    external_token_count: 1,
    state_count: 2,
    large_state_count: 0,
    production_id_count: 0,
    field_count: 0,
    max_alias_sequence_length: 0,
    production_id_map: ptr::null(),
    parse_table: ptr::null(),
    small_parse_table: EXTERNAL_SMALL_PARSE_TABLE.as_ptr(),
    small_parse_table_map: EXTERNAL_SMALL_PARSE_TABLE_MAP.as_ptr(),
    parse_actions: PARSE_ACTIONS.as_ptr(),
    symbol_names: EXTERNAL_SYMBOL_NAMES.0.as_ptr(),
    field_names: ptr::null(),
    field_map_slices: ptr::null(),
    field_map_entries: ptr::null(),
    symbol_metadata: EXTERNAL_SYMBOL_METADATA.as_ptr(),
    public_symbol_map: EXTERNAL_PUBLIC_SYMBOL_MAP.as_ptr(),
    alias_map: ptr::null(),
    alias_sequences: ptr::null(),
    lex_modes: EXTERNAL_LEX_MODES.as_ptr(),
    lex_fn: None,
    keyword_lex_fn: None,
    keyword_capture_token: 0,
    external_scanner: ExternalScanner {
        states: EXTERNAL_SCANNER_STATES.as_ptr() as *const u8,
        symbol_map: EXTERNAL_SCANNER_SYMBOL_MAP.as_ptr(),
        create: None,
        destroy: None,
        scan: None,
        serialize: None,
        deserialize: None,
    },
    primary_state_ids: EXTERNAL_PRIMARY_STATE_IDS.as_ptr(),
    production_lhs_index: ptr::null(),
    production_count: 0,
    eof_symbol: 0,
    rules: ptr::null(),
    rule_count: 0,
};

static LANGUAGE_COMBINED_ABI: TSLanguage = TSLanguage {
    version: 15,
    symbol_count: 4,
    alias_count: 1,
    token_count: 2,
    external_token_count: 1,
    state_count: 3,
    large_state_count: 0,
    production_id_count: 1,
    field_count: 1,
    max_alias_sequence_length: 1,
    production_id_map: COMBINED_PRODUCTION_ID_MAP.as_ptr(),
    parse_table: ptr::null(),
    small_parse_table: COMBINED_SMALL_PARSE_TABLE.as_ptr(),
    small_parse_table_map: COMBINED_SMALL_PARSE_TABLE_MAP.as_ptr(),
    parse_actions: PARSE_ACTIONS.as_ptr(),
    symbol_names: EXTERNAL_SYMBOL_NAMES.0.as_ptr(),
    field_names: FIELD_NAMES.0.as_ptr(),
    field_map_slices: COMBINED_FIELD_MAP_SLICES.as_ptr(),
    field_map_entries: COMBINED_FIELD_MAP_ENTRIES.as_ptr(),
    symbol_metadata: EXTERNAL_SYMBOL_METADATA.as_ptr(),
    public_symbol_map: EXTERNAL_PUBLIC_SYMBOL_MAP.as_ptr(),
    alias_map: COMBINED_ALIAS_MAP.as_ptr(),
    alias_sequences: COMBINED_ALIAS_SEQUENCES.as_ptr(),
    lex_modes: COMBINED_LEX_MODES.as_ptr(),
    lex_fn: None,
    keyword_lex_fn: None,
    keyword_capture_token: 0,
    external_scanner: ExternalScanner {
        states: COMBINED_EXTERNAL_SCANNER_STATES.as_ptr() as *const u8,
        symbol_map: COMBINED_EXTERNAL_SCANNER_SYMBOL_MAP.as_ptr(),
        create: None,
        destroy: None,
        scan: None,
        serialize: None,
        deserialize: None,
    },
    primary_state_ids: COMBINED_PRIMARY_STATE_IDS.as_ptr(),
    production_lhs_index: COMBINED_PRODUCTION_LHS_INDEX.as_ptr(),
    production_count: 1,
    eof_symbol: 0,
    rules: COMBINED_TS_RULES.as_ptr(),
    rule_count: 1,
};

static LANGUAGE_WITH_CONFLICT_CELL: TSLanguage = TSLanguage {
    version: 15,
    symbol_count: 3,
    alias_count: 0,
    token_count: 2,
    external_token_count: 0,
    state_count: 2,
    large_state_count: 0,
    production_id_count: 1,
    field_count: 0,
    max_alias_sequence_length: 0,
    production_id_map: PRODUCTION_ID_MAP.as_ptr(),
    parse_table: ptr::null(),
    small_parse_table: CONFLICT_SMALL_PARSE_TABLE.as_ptr(),
    small_parse_table_map: CONFLICT_SMALL_PARSE_TABLE_MAP.as_ptr(),
    parse_actions: PARSE_ACTIONS.as_ptr(),
    symbol_names: SYMBOL_NAMES.0.as_ptr(),
    field_names: ptr::null(),
    field_map_slices: ptr::null(),
    field_map_entries: ptr::null(),
    symbol_metadata: SYMBOL_METADATA.as_ptr(),
    public_symbol_map: PUBLIC_SYMBOL_MAP.as_ptr(),
    alias_map: ptr::null(),
    alias_sequences: ptr::null(),
    lex_modes: CONFLICT_LEX_MODES.as_ptr(),
    lex_fn: None,
    keyword_lex_fn: None,
    keyword_capture_token: 0,
    external_scanner: ExternalScanner {
        states: ptr::null(),
        symbol_map: ptr::null(),
        create: None,
        destroy: None,
        scan: None,
        serialize: None,
        deserialize: None,
    },
    primary_state_ids: CONFLICT_PRIMARY_STATE_IDS.as_ptr(),
    production_lhs_index: PRODUCTION_LHS_INDEX.as_ptr(),
    production_count: 1,
    eof_symbol: 0,
    rules: TS_RULES.as_ptr(),
    rule_count: 1,
};

#[test]
fn compressed_tslanguage_decode_preserves_metadata_actions_and_fields() {
    let decoded = decode_parse_table(&LANGUAGE);

    assert_eq!(decoded.symbol_count, LANGUAGE.symbol_count as usize);
    assert_eq!(decoded.token_count, LANGUAGE.token_count as usize);
    assert_eq!(
        decoded.external_token_count,
        LANGUAGE.external_token_count as usize
    );
    assert_eq!(decoded.state_count, LANGUAGE.state_count as usize);
    assert_eq!(decoded.eof_symbol, SymbolId(0));
    assert_eq!(
        decoded.index_to_symbol,
        vec![SymbolId(0), SymbolId(5), SymbolId(9)]
    );
    assert_eq!(decoded.symbol_to_index.get(&SymbolId(9)), Some(&2));

    assert_eq!(decoded.goto_table[0][2], StateId(2));
    assert_eq!(decoded.action_table[0][1], vec![Action::Shift(StateId(1))]);
    assert_eq!(decoded.action_table[1][0], vec![Action::Reduce(RuleId(0))]);
    assert_eq!(decoded.action_table[2][0], vec![Action::Accept]);

    assert_eq!(decoded.rules.len(), 1);
    assert_eq!(decoded.rules[0].lhs, SymbolId(9));
    assert_eq!(decoded.rules[0].rhs_len, 1);
    assert_eq!(decoded.start_symbol, SymbolId(9));
    assert_eq!(decoded.grammar.explicit_start_symbol(), Some(SymbolId(9)));
    assert_eq!(decoded.field_names, vec!["value".to_string()]);
    assert_eq!(decoded.field_map.get(&(RuleId(0), 0)), Some(&0));
}

#[test]
fn compressed_tslanguage_decode_preserves_multi_action_conflict_cell() {
    let decoded = decode_parse_table(&LANGUAGE_WITH_CONFLICT_CELL);

    assert_eq!(decoded.state_count, 2);
    assert_eq!(
        decoded.action_table[0][1],
        vec![Action::Shift(StateId(1)), Action::Reduce(RuleId(0))],
        "duplicate small-table entries for the same symbol should decode as one multi-action cell"
    );
    assert!(
        cell_has_conflict(&decoded.action_table[0][1]),
        "decoded multi-action cell should be visible to GLR conflict inspection"
    );

    let summary = count_conflicts(&decoded);
    assert_eq!(summary.shift_reduce, 1);
    assert_eq!(summary.reduce_reduce, 0);
    assert_eq!(summary.states_with_conflicts, vec![StateId(0)]);
}

#[test]
fn metadata_flags_follow_public_symbols_in_both_decoders() {
    // Auxiliary marks an immediate token, whereas a supertype is bit 4.
    static FLAGS: [u8; 4] = [0, 0x0b, 0x04, 0x13];
    let language = Box::leak(Box::new(TSLanguage {
        symbol_metadata: FLAGS.as_ptr(),
        ..LANGUAGE_WITH_EXTERNAL
    }));
    let standalone = decode_grammar(language);
    let patterned = decode_grammar_with_patterns(language, &Default::default());
    let table = decode_parse_table(language);
    assert_eq!(table.extras, [SymbolId(8)]);
    for grammar in [&standalone, &patterned, &table.grammar] {
        assert_eq!(grammar.extras, [SymbolId(8)]);
        assert_eq!(grammar.supertypes, [SymbolId(9)]);
        assert!(grammar.lexical_metadata_for(SymbolId(5)).immediate);
        assert!(!grammar.lexical_metadata_for(SymbolId(1)).immediate);
        assert!(!grammar.tokens.contains_key(&SymbolId(9)));
    }
    assert!(!table.symbol_metadata[1].is_supertype);
    assert!(table.symbol_metadata[2].is_extra);
    assert!(table.symbol_metadata[3].is_supertype);
}

#[test]
fn legacy_external_declarations_use_the_validated_column_map() {
    // A duplicate makes the compatibility decoder keep dense IDs. An
    // external declaration must not independently consume the rejected map.
    static DUPLICATE: [u16; 4] = [0, 7, 8, 7];
    let language = Box::leak(Box::new(TSLanguage {
        public_symbol_map: DUPLICATE.as_ptr(),
        ..LANGUAGE_WITH_EXTERNAL
    }));
    let standalone = decode_grammar(language);
    let table = decode_parse_table(language);
    assert_eq!(table.index_to_symbol[2], SymbolId(2));
    for grammar in [&standalone, &table.grammar] {
        assert_eq!(grammar.externals[0].name, "indent");
        assert_eq!(grammar.externals[0].symbol_id, table.index_to_symbol[2]);
    }
}

unsafe extern "C" fn scan_external_one(
    _: *mut std::ffi::c_void,
    lexer: *mut std::ffi::c_void,
    valid: *const bool,
) -> bool {
    // SAFETY: the scanner adapter provides one live TsLexer and the
    // reserved slot plus one valid-symbol entry for this language.
    unsafe {
        if !*valid.add(1) {
            return false;
        }
        (*lexer.cast::<adze::lex::TsLexer>()).result_symbol = 1;
    }
    true
}

#[test]
fn callback_scanner_without_map_uses_identity_columns() {
    let language = Box::leak(Box::new(TSLanguage {
        token_count: 1,
        external_token_count: 1,
        external_scanner: ExternalScanner {
            symbol_map: ptr::null(),
            scan: Some(scan_external_one),
            ..LANGUAGE.external_scanner
        },
        ..LANGUAGE
    }));
    let table = decode_parse_table(language);
    let standalone = decode_grammar(language);
    let patterned = decode_grammar_with_patterns(language, &Default::default());
    for grammar in [&standalone, &patterned, &table.grammar] {
        assert_eq!(grammar.externals.len(), 1);
        assert_eq!(grammar.externals[0].name, "num");
        assert_eq!(grammar.externals[0].symbol_id, SymbolId(5));
        grammar.validate().unwrap();
    }

    let regular = Box::leak(Box::new(TSLanguage {
        external_scanner: language.external_scanner,
        ..LANGUAGE_WITH_EXTERNAL
    }));
    let table = decode_parse_table(regular);
    let standalone = decode_grammar(regular);
    for grammar in [&standalone, &table.grammar] {
        assert!(grammar.externals.is_empty());
        assert!(grammar.tokens.contains_key(&SymbolId(5)));
    }
}

#[test]
fn scanner_declarations_preserve_mask_slots_or_reject_the_whole_map() {
    static MASKS: [bool; 4] = [false, true, true, false];
    static PACKED: [u16; 2] = [2, 1];
    static PADDED: [u16; 3] = [0, 2, 1];
    static EOF: [u16; 2] = [0, 1];
    static ORDINARY: [u16; 3] = [0, 1, 2];
    static NONTERMINAL: [u16; 2] = [3, 2];
    static INVALID: [u16; 3] = [0, u16::MAX, 2];
    for (tokens, callback, map, expected) in [
        (1, false, PACKED.as_ptr(), vec![SymbolId(8), SymbolId(5)]),
        (1, true, PADDED.as_ptr(), vec![SymbolId(8), SymbolId(5)]),
        (1, true, ptr::null(), vec![SymbolId(5), SymbolId(8)]),
        (2, true, ptr::null(), vec![]),
        (2, true, ORDINARY.as_ptr(), vec![]),
        (1, false, EOF.as_ptr(), vec![]),
        (1, false, NONTERMINAL.as_ptr(), vec![]),
        (1, true, INVALID.as_ptr(), vec![]),
    ] {
        let language = Box::leak(Box::new(TSLanguage {
            token_count: tokens,
            external_token_count: 2,
            external_scanner: ExternalScanner {
                symbol_map: map,
                states: MASKS.as_ptr().cast(),
                scan: if callback {
                    Some(scan_external_one)
                } else {
                    None
                },
                ..LANGUAGE_WITH_EXTERNAL.external_scanner
            },
            ..LANGUAGE_WITH_EXTERNAL
        }));
        let table = decode_parse_table(language);
        let standalone = decode_grammar(language);
        let patterned = decode_grammar_with_patterns(language, &Default::default());
        assert_eq!(
            table.external_scanner_states,
            [vec![false, true], vec![true, false]]
        );
        for grammar in [&standalone, &patterned, &table.grammar] {
            let actual: Vec<_> = grammar
                .externals
                .iter()
                .map(|token| token.symbol_id)
                .collect();
            assert_eq!(
                actual, expected,
                "token_count={tokens}, callback={callback}"
            );
        }
    }
}

#[test]
fn callback_scanner_declarations_skip_the_reserved_slot() {
    static CALLBACK_MAP: [u16; 2] = [0, 2];
    let language = Box::leak(Box::new(TSLanguage {
        external_scanner: ExternalScanner {
            symbol_map: CALLBACK_MAP.as_ptr(),
            scan: Some(scan_external_one),
            ..LANGUAGE_WITH_EXTERNAL.external_scanner
        },
        ..LANGUAGE_WITH_EXTERNAL
    }));
    let table = decode_parse_table(language);
    let standalone = decode_grammar(language);
    for grammar in [&standalone, &table.grammar] {
        assert_eq!(grammar.externals.len(), 1);
        assert_eq!(grammar.externals[0].name, "indent");
        assert_eq!(grammar.externals[0].symbol_id, SymbolId(8));
    }
}

#[test]
fn compressed_tslanguage_decode_preserves_public_symbol_map() {
    let decoded = decode_parse_table(&LANGUAGE);

    assert_eq!(
        decoded.index_to_symbol,
        vec![SymbolId(0), SymbolId(5), SymbolId(9)]
    );
    assert_eq!(decoded.symbol_to_index.get(&SymbolId(0)), Some(&0));
    assert_eq!(decoded.symbol_to_index.get(&SymbolId(5)), Some(&1));
    assert_eq!(decoded.symbol_to_index.get(&SymbolId(9)), Some(&2));
    assert_eq!(decoded.symbol_metadata[1].symbol_id, SymbolId(5));
    assert_eq!(decoded.symbol_metadata[2].symbol_id, SymbolId(9));
    assert_eq!(decoded.nonterminal_to_index.get(&SymbolId(9)), Some(&2));
}

#[test]
fn compressed_tslanguage_decode_preserves_alias_sequences() {
    let decoded = decode_parse_table(&LANGUAGE);

    assert_eq!(decoded.alias_sequences, vec![vec![Some(SymbolId(5))]]);
}

#[test]
fn compressed_tslanguage_decode_preserves_lex_modes() {
    let decoded = decode_parse_table(&LANGUAGE);

    assert_eq!(decoded.lex_modes.len(), 3);
    assert_eq!(decoded.lex_modes[0].lex_state, 0);
    assert_eq!(decoded.lex_modes[1].lex_state, 7);
    assert_eq!(decoded.lex_modes[2].lex_state, 3);
    assert_eq!(decoded.lex_modes[1].external_lex_state, 0);
}

#[test]
fn compressed_tslanguage_decode_preserves_external_token_metadata() {
    let decoded = decode_parse_table(&LANGUAGE_WITH_EXTERNAL);

    assert_eq!(decoded.token_count, 2);
    assert_eq!(decoded.external_token_count, 1);
    assert_eq!(
        decoded.index_to_symbol,
        vec![SymbolId(0), SymbolId(5), SymbolId(8), SymbolId(9)]
    );
    assert_eq!(decoded.symbol_metadata[2].name, "indent");
    assert_eq!(decoded.symbol_metadata[2].symbol_id, SymbolId(8));
    assert!(decoded.symbol_metadata[2].is_terminal);
    assert_eq!(
        decoded.external_scanner_states,
        vec![vec![true], vec![false]]
    );
    assert_eq!(decoded.grammar.externals.len(), 1);
    assert_eq!(decoded.grammar.externals[0].name, "indent");
    assert_eq!(decoded.grammar.externals[0].symbol_id, SymbolId(8));
    assert_eq!(decoded.lex_modes.len(), 2);
    assert_eq!(decoded.lex_modes[0].lex_state, 4);
    assert_eq!(decoded.lex_modes[1].lex_state, 7);
    assert_eq!(decoded.lex_modes[1].external_lex_state, 1);
}

#[test]
fn combined_tslanguage_decode_preserves_metadata_fields_aliases_externals_and_lex_modes() {
    let decoded = decode_parse_table(&LANGUAGE_COMBINED_ABI);
    let standalone = decode_grammar(&LANGUAGE_COMBINED_ABI);
    for grammar in [&standalone, &decoded.grammar] {
        assert_eq!(
            grammar.rule_by_id(RuleId(0)).unwrap().rhs,
            [adze_ir::Symbol::External(SymbolId(8))]
        );
        grammar.validate().expect("every alias target resolves");
    }

    assert_eq!(decoded.symbol_count, 4);
    assert_eq!(decoded.token_count, 2);
    assert_eq!(decoded.external_token_count, 1);
    assert_eq!(decoded.state_count, 3);
    assert_eq!(
        decoded.index_to_symbol,
        vec![SymbolId(0), SymbolId(5), SymbolId(8), SymbolId(9)]
    );
    assert_eq!(decoded.symbol_to_index.get(&SymbolId(8)), Some(&2));
    assert_eq!(decoded.nonterminal_to_index.get(&SymbolId(9)), Some(&3));

    assert_eq!(decoded.action_table[0][2], vec![Action::Shift(StateId(1))]);
    assert_eq!(decoded.goto_table[0][3], StateId(2));
    assert_eq!(decoded.action_table[1][0], vec![Action::Reduce(RuleId(0))]);
    assert_eq!(decoded.action_table[2][0], vec![Action::Accept]);

    assert_eq!(decoded.rules.len(), 1);
    assert_eq!(decoded.rules[0].lhs, SymbolId(9));
    assert_eq!(decoded.rules[0].rhs_len, 1);
    assert_eq!(decoded.field_names, vec!["value".to_string()]);
    assert_eq!(decoded.field_map.get(&(RuleId(0), 0)), Some(&0));
    assert_eq!(decoded.alias_sequences, vec![vec![Some(SymbolId(8))]]);

    assert_eq!(decoded.symbol_metadata[2].name, "indent");
    assert_eq!(decoded.symbol_metadata[2].symbol_id, SymbolId(8));
    assert!(decoded.symbol_metadata[2].is_terminal);
    assert_eq!(decoded.grammar.externals.len(), 1);
    assert_eq!(decoded.grammar.externals[0].name, "indent");
    assert_eq!(decoded.grammar.externals[0].symbol_id, SymbolId(8));
    assert_eq!(
        decoded.external_scanner_states,
        vec![vec![true], vec![false], vec![true]]
    );

    assert_eq!(decoded.lex_modes.len(), 3);
    assert_eq!(decoded.lex_modes[0].lex_state, 4);
    assert_eq!(decoded.lex_modes[1].lex_state, 7);
    assert_eq!(decoded.lex_modes[1].external_lex_state, 1);
    assert_eq!(decoded.lex_modes[2].lex_state, 3);
}

/// Generated grammar path: build-time tablegen ABI must preserve GLR conflict cells
/// after runtime decode (closes #929 PR3 roundtrip receipt).
#[test]
fn generated_ambiguous_expr_decode_preserves_glr_conflict_cells() {
    use adze_example::ambiguous_expr::grammar;

    let lang = grammar::language();
    assert!(
        !lang.small_parse_table.is_null(),
        "generated ambiguous_expr must expose compressed small parse-table rows"
    );

    let decoded = decode_parse_table(lang);
    let summary = count_conflicts(&decoded);

    assert!(
        summary.shift_reduce > 0,
        "generated ambiguous_expr decode must preserve shift/reduce conflicts, got {summary:?}"
    );

    let mut direct_multi_action_cells = 0usize;
    let mut shift_reduce_cells = 0usize;
    for state_actions in &decoded.action_table {
        for cell in state_actions {
            if cell.len() > 1 {
                direct_multi_action_cells += 1;
            }
            if cell_has_conflict(cell)
                && cell.iter().any(|a| matches!(a, Action::Shift(_)))
                && cell.iter().any(|a| matches!(a, Action::Reduce(_)))
            {
                shift_reduce_cells += 1;
            }
        }
    }

    assert!(
        direct_multi_action_cells > 0,
        "decoded table must retain duplicate symbol entries as multi-action cells, not first-action fallback"
    );
    assert!(
        shift_reduce_cells > 0,
        "decoded ambiguous_expr table must preserve at least one shift/reduce conflict cell"
    );
}

// Three syntax rules share metadata slot 0; slot 5 is sparse. The syntax
// lengths must survive independently of production metadata and map allocation.
#[test]
fn test_shared_sparse_production_decode_preserves_rule_identity() {
    static MAP: [u16; 3] = [5, 0, 0];
    static RULES: [TSRule; 3] = [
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
        TSRule {
            lhs: 2,
            rhs_len: 0,
            _pad: 0,
        },
    ];
    static ROWS: [u16; 6] = [0, 0x8001, 0, 0x8002, 0, 0x8003];
    static OFFSETS: [u32; 4] = [0, 2, 4, 6];
    let language = TSLanguage {
        production_id_count: 6,
        production_count: 6,
        production_id_map: MAP.as_ptr(),
        rules: RULES.as_ptr(),
        rule_count: 3,
        small_parse_table: ROWS.as_ptr(),
        small_parse_table_map: OFFSETS.as_ptr(),
        public_symbol_map: ptr::null(),
        field_count: 0,
        field_map_slices: ptr::null(),
        field_map_entries: ptr::null(),
        alias_count: 0,
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        parse_actions: ptr::null(),
        ..LANGUAGE
    };
    let decoded = decode_parse_table(Box::leak(Box::new(language)));
    assert_eq!(
        decoded.rules.iter().map(|r| r.rhs_len).collect::<Vec<_>>(),
        vec![1, 1, 0]
    );
    for i in 0..3 {
        assert_eq!(
            decoded.action_table[i][0],
            vec![Action::Reduce(RuleId(i as u16))]
        );
    }
    assert_eq!(
        decoded
            .grammar
            .production_ids
            .values()
            .map(|p| p.0)
            .collect::<Vec<_>>(),
        vec![5, 0, 0]
    );
}

#[test]
fn test_native_tablegen_and_runtime_rule_metadata_layouts_match() {
    use adze_tablegen::abi as generated;
    use std::mem::{align_of, offset_of, size_of};
    assert_eq!(size_of::<TSLanguage>(), size_of::<generated::TSLanguage>());
    assert_eq!(
        align_of::<TSLanguage>(),
        align_of::<generated::TSLanguage>()
    );
    assert_eq!(
        offset_of!(TSLanguage, rules),
        offset_of!(generated::TSLanguage, rules)
    );
    assert_eq!(
        offset_of!(TSLanguage, rule_count),
        offset_of!(generated::TSLanguage, rule_count)
    );
    assert_eq!(size_of::<TSRule>(), size_of::<generated::TSRule>());
}

#[test]
fn test_shared_production_fields_use_metadata_slots_and_rule_keys() {
    static MAP: [u16; 3] = [2, 0, 0];
    static RULES: [TSRule; 3] = [TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    }; 3];
    static SLICES: [u16; 6] = [0, 1, 0, 0, 1, 1];
    static ENTRIES: [u16; 4] = [0, 0, 1, 0];
    let language = TSLanguage {
        production_id_count: 3,
        production_count: 3,
        production_id_map: MAP.as_ptr(),
        rules: RULES.as_ptr(),
        rule_count: 3,
        field_count: 2,
        field_names: ptr::null(),
        field_map_slices: SLICES.as_ptr(),
        field_map_entries: ENTRIES.as_ptr(),
        alias_count: 0,
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        parse_actions: ptr::null(),
        small_parse_table: ptr::null(),
        public_symbol_map: ptr::null(),
        ..LANGUAGE
    };
    let decoded = decode_parse_table(Box::leak(Box::new(language)));
    assert_eq!(decoded.field_map.get(&(RuleId(0), 0)), Some(&1));
    assert_eq!(decoded.field_map.get(&(RuleId(1), 0)), Some(&0));
    assert_eq!(decoded.field_map.get(&(RuleId(2), 0)), Some(&0));
    assert_eq!(decoded.field_map.len(), 3);
}

#[test]
fn test_shared_production_rule_count_can_exceed_metadata_count_and_invalid_rules_reject() {
    // Extra allocated backing prevents the pre-repair implementation from
    // invoking UB if it uses metadata count or an invalid rule index.
    static MAP: [u16; 6] = [0; 6];
    static RULES: [TSRule; 3] = [TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    }; 3];
    static ROWS: [u16; 8] = [0, 0x8003, 0, 0x8004, 0, 0x8000, 0, 0x8007];
    static OFFSETS: [u32; 4] = [0, 2, 4, 8];
    let language = TSLanguage {
        production_id_count: 1,
        production_count: 1,
        production_id_map: MAP.as_ptr(),
        rules: RULES.as_ptr(),
        rule_count: 3,
        small_parse_table: ROWS.as_ptr(),
        small_parse_table_map: OFFSETS.as_ptr(),
        alias_count: 0,
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        parse_actions: ptr::null(),
        public_symbol_map: ptr::null(),
        field_count: 0,
        ..LANGUAGE
    };
    let decoded = decode_parse_table(Box::leak(Box::new(language)));
    assert_eq!(decoded.action_table[0][0], vec![Action::Reduce(RuleId(2))]);
    assert!(decoded.action_table[1][0].is_empty());
    assert!(decoded.action_table[2][0].is_empty());
    assert_eq!(
        decoded
            .grammar
            .production_ids
            .values()
            .map(|p| p.0)
            .collect::<Vec<_>>(),
        vec![0, 0, 0]
    );
}

#[test]
fn test_pure_parser_accepts_empty_alternative_with_shared_metadata() {
    static MAP: [u16; 3] = [0, 0, 0];
    static RULES: [TSRule; 3] = [
        TSRule {
            lhs: 2,
            rhs_len: 1,
            _pad: 0,
        },
        TSRule {
            lhs: 2,
            rhs_len: 2,
            _pad: 0,
        },
        TSRule {
            lhs: 2,
            rhs_len: 0,
            _pad: 0,
        },
    ];
    static ROWS: [u16; 6] = [0, 0x8003, 2, 1, 0, 0xFFFF];
    static OFFSETS: [u32; 3] = [0, 4, 6];
    let language = TSLanguage {
        state_count: 2,
        production_id_count: 1,
        production_count: 1,
        production_id_map: MAP.as_ptr(),
        rules: RULES.as_ptr(),
        rule_count: 3,
        small_parse_table: ROWS.as_ptr(),
        small_parse_table_map: OFFSETS.as_ptr(),
        parse_actions: ptr::null(),
        public_symbol_map: ptr::null(),
        alias_count: 0,
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        field_count: 0,
        ..LANGUAGE
    };
    let mut parser = adze::pure_parser::Parser::new();
    parser.set_language(Box::leak(Box::new(language))).unwrap();
    let parsed = parser.parse_string("");
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let root = parsed
        .root
        .expect("empty alternative must produce its node");
    assert_eq!(root.symbol, 2);
    assert_eq!(root.start_byte, 0);
    assert_eq!(root.end_byte, 0);
    assert!(root.children.is_empty());
}

// Backing storage deliberately includes guards after the advertised two cells.
// The pre-repair decoder can read them safely, producing a semantic red witness
// rather than intentionally invoking UB by constructing an oversized raw slice.
#[test]
fn test_shared_production_alias_reads_stay_within_advertised_row() {
    static MAP: [u16; 3] = [0, 0, 1];
    static RULES: [TSRule; 3] = [
        TSRule {
            lhs: 2,
            rhs_len: 5,
            _pad: 0,
        },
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
    static ALIAS_OFFSETS: [u16; 2] = [0, 1];
    static ALIAS_CELLS_WITH_GUARDS: [u16; 8] = [0, 1, 2, 2, 2, 2, 2, 2];
    let language = TSLanguage {
        production_id_count: 2,
        production_count: 2,
        production_id_map: MAP.as_ptr(),
        rules: RULES.as_ptr(),
        rule_count: 3,
        max_alias_sequence_length: 1,
        alias_map: ALIAS_OFFSETS.as_ptr(),
        alias_sequences: ALIAS_CELLS_WITH_GUARDS.as_ptr(),
        parse_actions: ptr::null(),
        field_count: 0,
        field_map_slices: ptr::null(),
        field_map_entries: ptr::null(),
        ..LANGUAGE
    };
    let grammar = adze::decoder::decode_grammar(Box::leak(Box::new(language)));
    let long = grammar
        .rule_by_id(RuleId(0))
        .expect("long syntax alternative");
    assert_eq!(long.rhs.len(), 5);
    assert_eq!(
        long.rhs[0],
        adze_ir::Symbol::NonTerminal(SymbolId(0)),
        "a zero alias cell does not target EOF"
    );
    for symbol in &long.rhs[1..] {
        assert_eq!(
            *symbol,
            adze_ir::Symbol::NonTerminal(SymbolId(0)),
            "syntax positions outside one metadata row must not read another row or guard storage"
        );
    }
    // Offset zero denotes the first row, not absence of alias data.
    let other = grammar.rule_by_id(RuleId(2)).expect("aliased production");
    // LANGUAGE maps ABI column 1 to public symbol 5. The bounded alias read
    // must retain that terminal while the grammar exposes public identities.
    assert_eq!(other.rhs, vec![adze_ir::Symbol::Terminal(SymbolId(5))]);
}

#[test]
fn test_alias_offsets_outside_advertised_cells_refuse_guard_storage() {
    static MAP: [u16; 1] = [0];
    static RULES: [TSRule; 1] = [TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    }];
    static ALIAS_OFFSETS: [u16; 1] = [1];
    static ALIAS_CELLS_WITH_GUARDS: [u16; 2] = [0, 2];
    let language = TSLanguage {
        production_id_count: 1,
        production_count: 1,
        production_id_map: MAP.as_ptr(),
        rules: RULES.as_ptr(),
        rule_count: 1,
        max_alias_sequence_length: 1,
        alias_map: ALIAS_OFFSETS.as_ptr(),
        alias_sequences: ALIAS_CELLS_WITH_GUARDS.as_ptr(),
        parse_actions: ptr::null(),
        field_count: 0,
        field_map_slices: ptr::null(),
        field_map_entries: ptr::null(),
        ..LANGUAGE
    };
    let grammar = adze::decoder::decode_grammar(Box::leak(Box::new(language)));
    assert_eq!(
        grammar.rule_by_id(RuleId(0)).unwrap().rhs,
        vec![adze_ir::Symbol::NonTerminal(SymbolId(0))]
    );
}
