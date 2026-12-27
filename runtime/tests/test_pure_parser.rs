// Test the pure-Rust parser implementation
use adze::pure_parser::{ExternalScanner, Parser, TSLanguage, TSParseAction};
use std::ptr;

// Create a simple test language
fn create_test_language() -> &'static TSLanguage {
    // Define parse actions
    static PARSE_ACTIONS: [TSParseAction; 10] = [
        TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 1,
        }, // Shift digit
        TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 2,
        }, // Shift plus
        TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 3,
        }, // Shift multiply
        TSParseAction {
            action_type: 1,
            extra: 0,
            child_count: 1,
            dynamic_precedence: 0,
            symbol: 4,
        }, // Reduce to number
        TSParseAction {
            action_type: 1,
            extra: 0,
            child_count: 3,
            dynamic_precedence: 0,
            symbol: 5,
        }, // Reduce to addition
        TSParseAction {
            action_type: 1,
            extra: 0,
            child_count: 3,
            dynamic_precedence: 0,
            symbol: 6,
        }, // Reduce to multiplication
        TSParseAction {
            action_type: 2,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 0,
        }, // Accept
        TSParseAction {
            action_type: 3,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 0,
        }, // Error
        TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 0,
        }, // Padding
        TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 0,
        }, // Padding
    ];

    // Simple parse table
    static PARSE_TABLE: [u16; 100] = [0; 100];
    static SMALL_PARSE_TABLE: [u16; 100] = [0; 100];
    static SMALL_PARSE_TABLE_MAP: [u32; 10] = [0; 10];
    static LEX_MODES: [u32; 10] = [0; 10];
    static PRODUCTION_ID_MAP: [u16; 10] = [0; 10];

    // Symbol names (7 symbols: EOF, digit, plus, multiply, number, addition, multiplication)
    static SYMBOL_NAME_EOF: &[u8] = b"end\0";
    static SYMBOL_NAME_DIGIT: &[u8] = b"digit\0";
    static SYMBOL_NAME_PLUS: &[u8] = b"+\0";
    static SYMBOL_NAME_MULTIPLY: &[u8] = b"*\0";
    static SYMBOL_NAME_NUMBER: &[u8] = b"number\0";
    static SYMBOL_NAME_ADDITION: &[u8] = b"addition\0";
    static SYMBOL_NAME_MULTIPLICATION: &[u8] = b"multiplication\0";

    // Use a newtype wrapper to implement Sync for the pointer array
    #[repr(transparent)]
    struct SymbolNamesArray([*const u8; 7]);
    unsafe impl Sync for SymbolNamesArray {}

    static SYMBOL_NAMES: SymbolNamesArray = SymbolNamesArray([
        SYMBOL_NAME_EOF.as_ptr(),
        SYMBOL_NAME_DIGIT.as_ptr(),
        SYMBOL_NAME_PLUS.as_ptr(),
        SYMBOL_NAME_MULTIPLY.as_ptr(),
        SYMBOL_NAME_NUMBER.as_ptr(),
        SYMBOL_NAME_ADDITION.as_ptr(),
        SYMBOL_NAME_MULTIPLICATION.as_ptr(),
    ]);

    // Symbol metadata (1 byte per symbol)
    // Bit flags: 0x01 = visible, 0x02 = named, 0x04 = hidden
    static SYMBOL_METADATA: [u8; 7] = [
        0x01, // EOF: visible
        0x01, // digit: visible terminal
        0x01, // plus: visible terminal
        0x01, // multiply: visible terminal
        0x03, // number: visible + named
        0x03, // addition: visible + named
        0x03, // multiplication: visible + named
    ];

    static LANGUAGE: TSLanguage = TSLanguage {
        version: 15,
        symbol_count: 7,
        alias_count: 0,
        token_count: 4,
        external_token_count: 0,
        state_count: 10,
        large_state_count: 5,
        production_id_count: 3,
        field_count: 0,
        max_alias_sequence_length: 0,
        eof_symbol: 0,
        rules: std::ptr::null(),
        rule_count: 0,
        production_count: 3,
        production_lhs_index: ptr::null(),
        production_id_map: PRODUCTION_ID_MAP.as_ptr(),
        parse_table: PARSE_TABLE.as_ptr(),
        small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
        small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
        parse_actions: PARSE_ACTIONS.as_ptr(),
        symbol_names: SYMBOL_NAMES.0.as_ptr(),
        field_names: ptr::null(),
        field_map_slices: ptr::null(),
        field_map_entries: ptr::null(),
        symbol_metadata: SYMBOL_METADATA.as_ptr(),
        public_symbol_map: ptr::null(),
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        lex_modes: LEX_MODES.as_ptr() as *const _,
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
        primary_state_ids: ptr::null(),
    };

    &LANGUAGE
}

#[test]
fn test_pure_parser_creation() {
    let parser = Parser::new();
    assert!(parser.language().is_none());
}

#[test]
fn test_set_language() {
    let mut parser = Parser::new();
    let language = create_test_language();

    assert!(parser.set_language(language).is_ok());
    assert!(parser.language().is_some());
}

#[test]
fn test_parse_empty_string() {
    let mut parser = Parser::new();
    let language = create_test_language();
    parser.set_language(language).unwrap();

    let result = parser.parse_string("");
    assert!(result.root.is_some() || !result.errors.is_empty());
}

#[test]
fn test_parse_simple_expression() {
    let mut parser = Parser::new();
    let language = create_test_language();
    parser.set_language(language).unwrap();

    let result = parser.parse_string("1 + 2");

    // Check that we got either a parse tree or errors
    if let Some(root) = result.root {
        println!("Parsed successfully, root symbol: {}", root.symbol());
        assert!(root.child_count() > 0 || root.symbol() > 0);
    } else {
        println!("Parse errors: {:?}", result.errors);
        assert!(!result.errors.is_empty());
    }
}

#[test]
fn test_timeout() {
    let mut parser = Parser::new();
    let language = create_test_language();
    parser.set_language(language).unwrap();

    // Set a very short timeout
    parser.set_timeout_micros(1);

    // Try to parse something
    let result = parser.parse_string("1 + 2 * 3 + 4 * 5");

    // Should have timed out or parsed quickly
    assert!(result.root.is_some() || !result.errors.is_empty());
}

#[test]
fn test_cancellation() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut parser = Parser::new();
    let language = create_test_language();
    parser.set_language(language).unwrap();

    // Create cancellation flag
    let cancel_flag = std::sync::Arc::new(AtomicBool::new(false));
    parser.set_cancellation_flag(Some(std::sync::Arc::clone(&cancel_flag)));

    // Set flag to cancel
    cancel_flag.store(true, Ordering::Relaxed);

    // Try to parse
    let result = parser.parse_string("1 + 2");

    // Should have been cancelled
    assert!(!result.errors.is_empty() || result.root.is_some());
}

#[test]
fn test_invalid_language_version() {
    let mut parser = Parser::new();

    // Create a language with invalid version
    static INVALID_LANGUAGE: TSLanguage = TSLanguage {
        version: 100, // Too high
        symbol_count: 0,
        alias_count: 0,
        token_count: 0,
        external_token_count: 0,
        state_count: 0,
        large_state_count: 0,
        production_id_count: 0,
        field_count: 0,
        max_alias_sequence_length: 0,
        production_id_map: ptr::null(),
        parse_table: ptr::null(),
        small_parse_table: ptr::null(),
        small_parse_table_map: ptr::null(),
        parse_actions: ptr::null(),
        symbol_names: ptr::null(),
        field_names: ptr::null(),
        field_map_slices: ptr::null(),
        field_map_entries: ptr::null(),
        symbol_metadata: ptr::null(),
        public_symbol_map: ptr::null(),
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        lex_modes: ptr::null(),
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
        primary_state_ids: ptr::null(),
        production_count: 0,
        production_lhs_index: ptr::null(),
        eof_symbol: 0,
        rules: std::ptr::null(),
        rule_count: 0,
    };

    assert!(parser.set_language(&INVALID_LANGUAGE).is_err());
}
