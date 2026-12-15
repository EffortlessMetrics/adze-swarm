//! Compatibility module re-exporting the extracted line/column microcrate.

pub use adze_linecol_core::*;

/// Zero-based row and byte column at the end of a source prefix.
/// Document points and diagnostics count only LF as a row break.
/// The scanner's `LineCol` also treats a lone CR as a line ending.
pub(crate) fn document_point_after(prefix: &[u8]) -> (usize, usize) {
    let mut row = 0;
    let mut line_start = 0;
    for (index, &byte) in prefix.iter().enumerate() {
        if byte == b'\n' {
            row += 1;
            line_start = index + 1;
        }
    }
    (row, prefix.len() - line_start)
}
