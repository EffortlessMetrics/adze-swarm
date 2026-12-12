//! Exercise the C callback table at each byte, including line boundaries.
use adze::external_scanner_ffi::RustLexerAdapter;

fn check_columns(input: &[u8], position: usize, skip: usize, expected: &[u32]) {
    let mut adapter = RustLexerAdapter::new(input, position);
    assert_eq!(adapter.get_column(), expected[0]);
    let mut lexer = adapter.as_ts_lexer();
    // SAFETY: The adapter stays in place and is accessed exclusively through
    // its matching callback table until the last call in this block.
    unsafe {
        for (step, &column) in expected.iter().enumerate() {
            assert_eq!((lexer.get_column)(&mut lexer), column, "step {step}");
            if step + 1 < expected.len() {
                assert!(!(lexer.eof)(&lexer));
                (lexer.advance)(&mut lexer, step < skip);
            }
        }
    }
}

#[test]
fn test_column_tracking_basic() {
    check_columns(b"hello world", 0, 0, &[0, 1, 2, 3, 4, 5]);
}

#[test]
fn test_column_tracking_with_newlines() {
    check_columns(
        b"hello\nworld\ntest",
        0,
        0,
        &[0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 4],
    );
}

#[test]
fn test_column_tracking_with_crlf() {
    check_columns(
        b"hello\r\nworld",
        0,
        0,
        &[0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5],
    );
    check_columns(b"a\rb", 0, 0, &[0, 1, 0, 1]);
}

#[test]
fn test_column_tracking_with_skip() {
    check_columns(b"  hello", 0, 2, &[0, 1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn test_initial_position_calculation() {
    let input = b"line1\nline2\nline3";
    check_columns(input, 6, 0, &[0, 1, 2, 3, 4, 5, 0]);
    check_columns(input, 8, 0, &[2, 3, 4, 5, 0]);
}

#[test]
fn test_column_tracking_with_utf8() {
    check_columns(
        "café test".as_bytes(),
        0,
        0,
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
    );
}

#[test]
fn test_column_with_tabs() {
    check_columns(b"a\tb\tc", 0, 0, &[0, 1, 2, 3, 4, 5]);
}
