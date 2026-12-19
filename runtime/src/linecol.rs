//! Compatibility module re-exporting the extracted line/column microcrate.

pub use adze_linecol_core::*;

/// Zero-based row and byte column at a byte offset, clamped at EOF.
/// Document points and diagnostics count only LF as a row break.
/// The scanner's `LineCol` also treats a lone CR as a line ending.
pub(crate) fn document_point_at(source: &[u8], offset: usize) -> (usize, usize) {
    let mut row = 0;
    let mut column = 0;
    for &byte in source.iter().take(offset) {
        if byte == b'\n' {
            row += 1;
            column = 0;
        } else {
            column += 1;
        }
    }
    (row, column)
}
