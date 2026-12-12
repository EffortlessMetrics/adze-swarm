#![cfg(feature = "external_scanners")]

/// Black-box tests for external scanner functionality
/// These tests verify the external scanner API behavior from a user perspective
use adze::external_scanner_ffi::RustLexerAdapter;
use adze::linecol::LineCol;

#[test]
fn test_line_col_tracking_simple() {
    let input = b"hello\nworld";
    let tracker = LineCol::at_position(input, 0);
    assert_eq!(tracker.line, 0);
    assert_eq!(tracker.line_start, 0);

    let tracker = LineCol::at_position(input, 6); // After '\n'
    assert_eq!(tracker.line, 1);
    assert_eq!(tracker.line_start, 6);
}

#[test]
fn test_line_col_with_crlf() {
    let input = b"line1\r\nline2\rline3\nline4";

    // At start
    let tracker = LineCol::at_position(input, 0);
    assert_eq!(tracker.line, 0);
    assert_eq!(tracker.line_start, 0);

    // After first CRLF
    let tracker = LineCol::at_position(input, 7); // After '\r\n'
    assert_eq!(tracker.line, 1);
    assert_eq!(tracker.line_start, 7);

    // After lone CR
    let tracker = LineCol::at_position(input, 13); // After '\r'
    assert_eq!(tracker.line, 2);
    assert_eq!(tracker.line_start, 13);

    // After LF
    let tracker = LineCol::at_position(input, 19); // After '\n'
    assert_eq!(tracker.line, 3);
    assert_eq!(tracker.line_start, 19);
}

#[test]
fn test_line_col_empty_lines() {
    let input = b"\n\n\ntext";

    let tracker = LineCol::at_position(input, 0);
    assert_eq!(tracker.line, 0);

    let tracker = LineCol::at_position(input, 1);
    assert_eq!(tracker.line, 1);

    let tracker = LineCol::at_position(input, 2);
    assert_eq!(tracker.line, 2);

    let tracker = LineCol::at_position(input, 3);
    assert_eq!(tracker.line, 3);
    assert_eq!(tracker.line_start, 3);
}

#[test]
fn test_external_scanner_api_handles_eof_and_crlf_at_a_nonzero_offset() {
    let mut adapter = RustLexerAdapter::new(b"a\r\nx", 1);
    let mut lexer = adapter.as_ts_lexer();
    // SAFETY: The local adapter stays live and exclusively used by this table.
    unsafe {
        assert_eq!((lexer.lookahead)(&mut lexer), u32::from(b'\r'));
        (lexer.advance)(&mut lexer, false);
        assert_eq!((lexer.get_column)(&mut lexer), 0);
        assert_eq!((lexer.lookahead)(&mut lexer), u32::from(b'x'));
        (lexer.advance)(&mut lexer, false);
        (lexer.mark_end)(&mut lexer);
        assert!((lexer.eof)(&lexer));
        assert_eq!((lexer.lookahead)(&mut lexer), 0);
        (lexer.advance)(&mut lexer, false);
    }
    assert_eq!(adapter.token_length(), 3);
}

/// Test the column calculation for various line ending scenarios
#[test]
fn test_column_calculation() {
    let input = b"abc\ndef\r\nghi\rjkl";

    // Test column at various positions
    struct TestCase {
        position: usize,
        expected_column: usize,
        description: &'static str,
    }

    let test_cases = vec![
        TestCase {
            position: 0,
            expected_column: 0,
            description: "Start of file",
        },
        TestCase {
            position: 2,
            expected_column: 2,
            description: "Middle of first line",
        },
        TestCase {
            position: 3,
            expected_column: 3,
            description: "Before LF",
        },
        TestCase {
            position: 4,
            expected_column: 0,
            description: "After LF",
        },
        TestCase {
            position: 7,
            expected_column: 3,
            description: "Before CR in CRLF",
        },
        TestCase {
            position: 9,
            expected_column: 0,
            description: "After CRLF",
        },
        TestCase {
            position: 12,
            expected_column: 3,
            description: "Before lone CR",
        },
        TestCase {
            position: 13,
            expected_column: 0,
            description: "After lone CR",
        },
    ];

    for test_case in test_cases {
        let tracker = LineCol::at_position(input, test_case.position);
        let column = test_case.position - tracker.line_start;
        assert_eq!(
            column, test_case.expected_column,
            "Failed at {}: expected column {}, got {}",
            test_case.description, test_case.expected_column, column
        );
    }
}

#[test]
fn test_adapter_token_length_excludes_skips_and_speculative_lookahead() {
    let mut adapter = RustLexerAdapter::new(b"hi  abc!", 2);
    let mut lexer = adapter.as_ts_lexer();
    // SAFETY: The local adapter stays live and exclusively used by this table.
    unsafe {
        for _ in 0..2 {
            (lexer.advance)(&mut lexer, true);
        }
        assert_eq!((lexer.lookahead)(&mut lexer), u32::from(b'a'));
        for _ in 0..3 {
            (lexer.advance)(&mut lexer, false);
        }
        (lexer.mark_end)(&mut lexer);
        (lexer.advance)(&mut lexer, false);
        assert!((lexer.eof)(&lexer));
    }
    assert_eq!(adapter.token_length(), 3);
}

/// Test edge cases in line/column handling
#[test]
fn test_edge_cases() {
    // Empty input
    let tracker = LineCol::at_position(b"", 0);
    assert_eq!(tracker.line, 0);
    assert_eq!(tracker.line_start, 0);

    // Position beyond input
    let input = b"test";
    let tracker = LineCol::at_position(input, 100);
    assert_eq!(tracker.line, 0);
    assert_eq!(tracker.line_start, 0);

    // Input ending with newline
    let input = b"test\n";
    let tracker = LineCol::at_position(input, 5);
    assert_eq!(tracker.line, 1);
    assert_eq!(tracker.line_start, 5);
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_registered_c_scanner_reads_real_bytes_and_commits_only_a_valid_mark() {
    use adze::external_scanner::{Lexer, adapter::TSLexerAdapter};
    use adze::external_scanner_ffi::{TSExternalScannerData, TSLexer};
    use adze::scanner_registry::ScannerRegistry;
    use adze_ir::SymbolId;
    use std::ffi::c_void;
    use std::ptr;

    extern "C" fn create() -> *mut c_void {
        ptr::dangling_mut::<u8>().cast()
    }

    extern "C" fn scan(_: *mut c_void, lexer: *mut TSLexer, _: *const bool) -> bool {
        // SAFETY: The registry supplies a live TSLexer for this callback.
        let lexer = unsafe { &mut *lexer };
        // SAFETY: Calls are serial on the same live table from the registry.
        unsafe {
            if (lexer.get_column)(lexer) != 1 || (lexer.lookahead)(lexer) != u32::from(b'x') {
                return false;
            }
            (lexer.advance)(lexer, false);
            (lexer.mark_end)(lexer);
            if (lexer.lookahead)(lexer) != u32::from(b'!') {
                return false;
            }
            (lexer.advance)(lexer, false);
        }
        lexer.result_symbol = 1;
        true
    }

    let mut registry = ScannerRegistry::new();
    registry.register_c_scanner(
        "test",
        TSExternalScannerData {
            states: ptr::null(),
            symbol_map: ptr::null(),
            create: Some(create),
            destroy: None,
            scan: Some(scan),
            serialize: None,
            deserialize: None,
        },
        vec![SymbolId(7), SymbolId(91)],
    );
    let mut scanner = registry.create_scanner("test").unwrap();
    let input = b"ax!";
    let mut lexer = TSLexerAdapter::new(input, 1, &[0], std::iter::once(0..input.len()).collect());
    assert!(scanner.scan(&mut lexer, &[true]).is_none());
    assert!(scanner.scan(&mut lexer, &[true, false]).is_none());
    assert_eq!(lexer.lookahead(), Some(b'x'));
    let token = scanner.scan(&mut lexer, &[false, true]).unwrap();
    assert_eq!((token.symbol, token.length), (91, 1));
    assert_eq!(lexer.lookahead(), Some(b'!'));
    assert_eq!(lexer.column(), 2);
    assert_eq!(lexer.get_marked_length(), 1);
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_registered_c_scanner_reports_range_start_byte_columns_and_local_end() {
    use adze::external_scanner::{Lexer, adapter::TSLexerAdapter};
    use adze::external_scanner_ffi::{TSExternalScannerData, TSLexer};
    use adze::scanner_registry::ScannerRegistry;
    use adze_ir::SymbolId;
    use std::ffi::c_void;
    use std::ptr;

    extern "C" fn create() -> *mut c_void {
        ptr::dangling_mut::<u8>().cast()
    }

    extern "C" fn scan(_: *mut c_void, lexer: *mut TSLexer, _: *const bool) -> bool {
        // SAFETY: The registry supplies this table and its exclusive context
        // for these serial calls. No pointer escapes the scan.
        unsafe {
            let lexer = &mut *lexer;
            if !(lexer.is_at_included_range_start)(lexer)
                || (lexer.get_column)(lexer) != 2
                || (lexer.lookahead)(lexer) != u32::from(b'x')
            {
                return false;
            }
            (lexer.advance)(lexer, false);
            (lexer.mark_end)(lexer);
            lexer.result_symbol = 0;
            !(lexer.is_at_included_range_start)(lexer)
                && (lexer.eof)(lexer)
                && (lexer.get_column)(lexer) == 3
        }
    }

    let mut registry = ScannerRegistry::new();
    registry.register_c_scanner(
        "range",
        TSExternalScannerData {
            states: ptr::null(),
            symbol_map: ptr::null(),
            create: Some(create),
            destroy: None,
            scan: Some(scan),
            serialize: None,
            deserialize: None,
        },
        vec![SymbolId(21)],
    );
    let mut scanner = registry.create_scanner("range").unwrap();
    let mut lexer = TSLexerAdapter::new("éx__\néx".as_bytes(), 0, &[0, 6], vec![2..3, 8..9]);
    for _ in 0..2 {
        assert_eq!(lexer.column(), 1);
        assert_eq!(lexer.lookahead(), Some(b'x'));
        assert!(lexer.is_at_included_range_start());
        let token = scanner.scan(&mut lexer, &[true]).unwrap();
        assert_eq!((token.symbol, token.length), (21, 1));
        assert_eq!(lexer.get_marked_length(), 1);
    }
    assert!(lexer.is_eof());
}
