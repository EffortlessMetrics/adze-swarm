//! Source point and point-range primitives for native document views.

use std::ops::Range;

/// A zero-based source point in a native parse document.
///
/// Only LF starts a new row. Columns are byte offsets within a row,
/// matching Tree-sitter's point model.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DocumentPoint {
    /// Zero-based row number.
    pub row: u32,
    /// Zero-based byte column within the row.
    pub column: u32,
}

impl DocumentPoint {
    /// Compute a document point from a byte offset.
    ///
    /// Out-of-range byte offsets are clamped to the end of `source`.
    #[must_use]
    pub fn from_byte_offset(source: &str, byte: usize) -> Self {
        let (row, column) = crate::linecol::document_point_at(source.as_bytes(), byte);
        Self {
            row: saturating_position(row),
            column: saturating_position(column),
        }
    }
}

/// A zero-based source point range in a native parse document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PointRange {
    /// Inclusive start point.
    pub start: DocumentPoint,
    /// Exclusive end point.
    pub end: DocumentPoint,
}

impl PointRange {
    /// Compute a point range from a byte range.
    #[must_use]
    pub fn from_byte_range(source: &str, range: Range<usize>) -> Self {
        Self {
            start: DocumentPoint::from_byte_offset(source, range.start),
            end: DocumentPoint::from_byte_offset(source, range.end),
        }
    }
}

/// Source-position lookup for a single immutable source snapshot.
///
/// Only LF starts a new row, as in `DocumentPoint::from_byte_offset`. Store
/// byte positions immediately after LF; the first row starts implicitly at 0.
/// Construction scans the source once. Queries do not retain or read source
/// bytes and take logarithmic work in the number of line breaks.
///
/// Shared by document construction and document-backed compatibility
/// projections so each tree scans positions once.
#[derive(Clone, Debug)]
pub(crate) struct SourceLineIndex {
    source_len: usize,
    line_starts: Vec<usize>,
}

/// One borrowed input and its byte-to-point index for a document build.
/// Diagnostic producers and the flat builder share this value. The final
/// document retains only the source and the computed points.
pub(crate) struct IndexedSource<'a> {
    text: &'a str,
    positions: SourceLineIndex,
}

impl<'a> IndexedSource<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            positions: SourceLineIndex::new(text),
        }
    }

    pub(crate) fn text(&self) -> &'a str {
        self.text
    }

    pub(crate) fn positions(&self) -> &SourceLineIndex {
        &self.positions
    }
}

#[cfg(any(test, all(feature = "runtime-e2e", feature = "pure-rust")))]
std::thread_local! {
    static INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INDEXED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, all(feature = "runtime-e2e", feature = "pure-rust")))]
pub(crate) fn index_build_stats() -> (usize, usize) {
    (
        INDEX_BUILDS.with(|n| n.get()),
        INDEXED_BYTES.with(|n| n.get()),
    )
}

impl SourceLineIndex {
    pub(crate) fn new(source: &str) -> Self {
        #[cfg(any(test, all(feature = "runtime-e2e", feature = "pure-rust")))]
        INDEX_BUILDS.with(|n| n.set(n.get().saturating_add(1)));

        let bytes = source.bytes().enumerate();
        #[cfg(any(test, all(feature = "runtime-e2e", feature = "pure-rust")))]
        let bytes = bytes.inspect(|_| {
            INDEXED_BYTES.with(|n| n.set(n.get().saturating_add(1)));
        });
        let line_starts = bytes
            .filter(|&(_, value)| value == b'\n')
            .map(|(byte, _)| byte + 1)
            .collect();
        Self {
            source_len: source.len(),
            line_starts,
        }
    }

    pub(crate) fn point(&self, byte: usize) -> DocumentPoint {
        let end = byte.min(self.source_len);
        self.point_in_row(end, self.row(end))
    }

    fn row(&self, end: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= end)
    }

    /// The same as `row`, but first tries the row in `near` and the next one.
    fn row_near(&self, end: usize, near: usize) -> usize {
        let holds = |row: usize| {
            row.checked_sub(1)
                .is_none_or(|previous| self.line_starts.get(previous).is_some_and(|s| *s <= end))
                && self.line_starts.get(row).is_none_or(|next| *next > end)
        };
        [near, near.saturating_add(1)]
            .into_iter()
            .find(|&row| holds(row))
            .unwrap_or_else(|| self.row(end))
    }

    fn point_in_row(&self, end: usize, row: usize) -> DocumentPoint {
        let line_start = row
            .checked_sub(1)
            .and_then(|previous| self.line_starts.get(previous))
            .copied()
            .unwrap_or(0);
        DocumentPoint {
            row: saturating_position(row),
            column: saturating_position(end - line_start),
        }
    }

    /// The same as `point_range`, for ranges visited roughly in source order.
    /// `near` is any row to try first and becomes the row of the range's start.
    pub(crate) fn point_range_near(&self, range: Range<usize>, near: &mut usize) -> PointRange {
        let start = range.start.min(self.source_len);
        let end = range.end.min(self.source_len);
        *near = self.row_near(start, *near);
        PointRange {
            start: self.point_in_row(start, *near),
            end: self.point_in_row(end, self.row_near(end, *near)),
        }
    }

    pub(crate) fn point_range(&self, range: Range<usize>) -> PointRange {
        PointRange {
            start: self.point(range.start),
            end: self.point(range.end),
        }
    }
}

fn saturating_position(value: usize) -> u32 {
    value.min(u32::MAX as usize) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nearby_row_never_changes_a_point() {
        for source in ["", "a", "\n", "ab\n\n\ncd\ne", "a\r\n\u{e9}\n\n"] {
            let index = SourceLineIndex::new(source);
            let bytes = 0..source.len() + 3;
            for start in bytes.clone() {
                for end in bytes.clone() {
                    for near in [0, 1, 2, 3, 4, 5, 6, 7, usize::MAX] {
                        let mut row = near;
                        assert_eq!(
                            index.point_range_near(start..end, &mut row),
                            index.point_range(start..end),
                            "{source:?} {start}..{end} near {near}"
                        );
                        assert_eq!(row, index.point(start).row as usize);
                    }
                }
            }
        }
    }

    #[test]
    fn test_line_index_literal_offsets_preserve_byte_column_contract() {
        // Byte positions 4 and 7..10 include positions inside multibyte text.
        let index = SourceLineIndex::new("a\r\né\t🙂\n");
        let expected = [
            (0, 0),
            (0, 1),
            (0, 2),
            (1, 0),
            (1, 1),
            (1, 2),
            (1, 3),
            (1, 4),
            (1, 5),
            (1, 6),
            (1, 7),
            (2, 0),
        ];
        for (byte, (row, column)) in expected.into_iter().enumerate() {
            assert_eq!(index.point(byte), DocumentPoint { row, column });
        }
        assert_eq!(index.point(usize::MAX), DocumentPoint { row: 2, column: 0 });
    }

    #[test]
    fn test_line_index_empty_cr_nul_and_final_lf_have_literal_points() {
        for (source, expected) in [
            ("", DocumentPoint { row: 0, column: 0 }),
            ("\r", DocumentPoint { row: 0, column: 1 }),
            ("\0\t", DocumentPoint { row: 0, column: 2 }),
            ("\n", DocumentPoint { row: 1, column: 0 }),
            ("\n\n", DocumentPoint { row: 2, column: 0 }),
            ("x\r\ny", DocumentPoint { row: 1, column: 1 }),
        ] {
            let index = SourceLineIndex::new(source);
            assert_eq!(index.point(0), DocumentPoint::default());
            assert_eq!(index.point(source.len()), expected, "{source:?}");
            assert_eq!(index.point(usize::MAX), expected, "{source:?}");
        }
    }

    #[test]
    fn test_line_index_all_short_text_offsets_match_linear_reference() {
        fn check(source: &str) {
            let index = SourceLineIndex::new(source);
            for byte in (0..=source.len() + 1).chain(std::iter::once(usize::MAX)) {
                let expected = index.point(byte);
                assert_eq!(
                    expected,
                    DocumentPoint::from_byte_offset(source, byte),
                    "source={source:?}, byte={byte}"
                );
                let typed =
                    crate::errors::SourcePosition::from_byte_offset(source.as_bytes(), byte);
                assert_eq!(
                    (typed.byte, typed.line, typed.column),
                    (
                        byte.min(source.len()),
                        expected.row as usize + 1,
                        expected.column as usize + 1,
                    ),
                    "source={source:?}, byte={byte}"
                );
            }
            assert_eq!(
                index.line_starts.len(),
                source.bytes().filter(|&byte| byte == b'\n').count()
            );
        }

        let mut texts = vec![String::new()];
        check("");
        for _ in 0..if cfg!(miri) { 2 } else { 4 } {
            let mut next = Vec::new();
            for prefix in &texts {
                for suffix in ["a", "\n", "\r", "\t", "é", "🙂", "\0"] {
                    let text = format!("{prefix}{suffix}");
                    check(&text);
                    next.push(text);
                }
            }
            texts = next;
        }
    }

    #[test]
    fn test_line_index_ranges_preserve_endpoint_clamping() {
        let source = "a\né";
        let index = SourceLineIndex::new(source);
        // Do not normalize an inverted caller range or require UTF-8 boundaries.
        for range in [
            0..0,
            0..4,
            2..3,
            Range { start: 4, end: 2 },
            3..usize::MAX,
            usize::MAX..usize::MAX,
        ] {
            assert_eq!(
                index.point_range(range.clone()),
                PointRange::from_byte_range(source, range)
            );
        }
    }

    #[test]
    fn test_line_index_saturation_preserves_u32_limits() {
        assert_eq!(saturating_position(0), 0);
        let limit = u32::MAX as usize;
        assert_eq!(saturating_position(limit), u32::MAX);
        if let Some(over_limit) = limit.checked_add(1) {
            assert_eq!(saturating_position(over_limit), u32::MAX);
        }
    }
}
