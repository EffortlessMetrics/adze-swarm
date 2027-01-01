//! Parse the next version of a document after an edit.

use super::{AdzeDocument, IncrementalFallbackReason};
use crate::errors::{ParseError, ParseErrorReason};
use adze_engine::abi::{TSInputEdit, TSPoint};

/// The generated `parse_document` that produced a document.
pub(crate) type DocumentParser = fn(&str) -> Result<AdzeDocument, Vec<ParseError>>;

/// One replaced byte range.
///
/// Positions count bytes in the text as it stood before this edit, with every
/// earlier edit of the same list already applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceEdit {
    /// First byte that was replaced.
    pub start_byte: usize,
    /// End of the replaced bytes in the old text.
    pub old_end_byte: usize,
    /// End of the inserted bytes in the new text.
    pub new_end_byte: usize,
}

/// Options for [`AdzeDocument::reparse`]. There are none yet.
#[non_exhaustive]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ParseOptions {}

impl AdzeDocument {
    /// Parse `new_source`, the text of this document after `edits`.
    ///
    /// Experimental. The result always equals `parse_document(new_source)`. For
    /// a grammar imported from Tree-sitter, the parser keeps the parts of this
    /// document that the edits leave as they are, and the new
    /// [`metadata`](Self::metadata) has `incremental_used` set.
    ///
    /// Otherwise this parses the whole text and says why in the metadata's
    /// `fallback_reason`. The reason is
    /// [`UnsupportedEdit`](IncrementalFallbackReason::UnsupportedEdit) when
    /// `edits` do not lead from this text to `new_source`, and
    /// [`FullReparseOnly`](IncrementalFallbackReason::FullReparseOnly) in all
    /// other cases.
    ///
    /// This document does not change. Use
    /// [`changed_ranges`](Self::changed_ranges) to compare the two.
    ///
    /// # Errors
    ///
    /// Returns the errors of `parse_document`. Also returns an error when
    /// this document did not come from a generated `parse_document`, or came
    /// from a parser generated before this method existed.
    pub fn reparse(
        &self,
        new_source: &str,
        edits: &[SourceEdit],
        options: ParseOptions,
    ) -> Result<Self, Vec<ParseError>> {
        let ParseOptions {} = options;
        let Some(parse) = self.parser else {
            return Err(vec![ParseError {
                reason: ParseErrorReason::UnexpectedToken(
                    "this document has no generated parser to parse again with".to_string(),
                ),
                start: 0,
                end: 0,
                expected: Vec::new(),
            }]);
        };
        let kept = kept_pieces(self.source_bytes(), new_source.as_bytes(), edits);
        if let Some(kept) = &kept
            && !has_ambiguity_limit()
            && let Some(document) = self.reparse_engine(
                new_source,
                &engine_edits(self.source_text(), new_source, kept),
            )
        {
            return Ok(document);
        }
        let reason = if kept.is_some() {
            IncrementalFallbackReason::FullReparseOnly
        } else {
            IncrementalFallbackReason::UnsupportedEdit
        };
        Ok(parse(new_source)?.with_full_reparse_fallback_metadata(reason))
    }

    pub(crate) fn bind_parser(&mut self, parser: DocumentParser) {
        self.parser = Some(parser);
    }
}

/// A limit refuses texts by all their readings, and only a parse from the start
/// counts those.
fn has_ambiguity_limit() -> bool {
    #[cfg(feature = "glr")]
    return crate::ambiguity_budget::ambiguity_limit() != usize::MAX;
    #[cfg(not(feature = "glr"))]
    false
}

/// A part of the text that no edit has replaced.
#[derive(Clone, Copy)]
struct Kept {
    /// Where it starts now.
    now: usize,
    /// Where it started in the old text.
    before: usize,
    size: usize,
}

/// The parts that `edits` leave as they are, in the order of the text. `None`
/// if the edits do not account for every byte that differs between the texts.
fn kept_pieces(old: &[u8], new: &[u8], edits: &[SourceEdit]) -> Option<Vec<Kept>> {
    let mut kept = vec![Kept {
        now: 0,
        before: 0,
        size: old.len(),
    }];
    let mut len = old.len();
    for edit in edits {
        let (start, old_end, new_end) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        if start > old_end || start > new_end || old_end > len {
            return None;
        }
        let edited_len = (len - old_end).checked_add(new_end)?;
        let mut next = Vec::with_capacity(kept.len() + 1);
        for Kept { now, before, size } in kept {
            let end = now + size;
            if now < start {
                next.push(Kept {
                    now,
                    before,
                    size: end.min(start) - now,
                });
            }
            if end > old_end {
                let from = now.max(old_end);
                next.push(Kept {
                    now: from - old_end + new_end,
                    before: before + (from - now),
                    size: end - from,
                });
            }
        }
        kept = next;
        len = edited_len;
    }
    let fits = len == new.len()
        && kept.iter().all(|&Kept { now, before, size }| {
            matches!(
                (new.get(now..now + size), old.get(before..before + size)),
                (Some(new), Some(old)) if new == old
            )
        });
    fits.then_some(kept)
}

/// The edits between the kept parts, the last one first. Then an edit does not
/// move those that follow it. Each covers whole characters, since the engine
/// notes only the first byte of a character that it looks at.
fn engine_edits(old: &str, new: &str, kept: &[Kept]) -> Vec<TSInputEdit> {
    let whole = |kept: &Kept| {
        let is_boundary = |at: usize| {
            old.is_char_boundary(kept.before + at) && new.is_char_boundary(kept.now + at)
        };
        let start = (0..=kept.size).find(|at| is_boundary(*at))?;
        let end = (start..=kept.size).rev().find(|at| is_boundary(*at))?;
        Some((kept.before + start, kept.now + start, end - start))
    };
    let (mut edits, mut old_start, mut new_start) = (Vec::new(), 0, 0);
    let mut start = TSPoint { row: 0, column: 0 };
    let end = (old.len(), new.len(), 0);
    for (old_end, new_end, size) in kept.iter().filter_map(whole).chain([end]) {
        let old_point = advance(start, text(old, old_start, old_end));
        if (old_start, new_start) != (old_end, new_end) {
            edits.push(TSInputEdit {
                start_byte: old_start as u32,
                old_end_byte: old_end as u32,
                new_end_byte: (old_start + new_end - new_start) as u32,
                start_point: start,
                old_end_point: old_point,
                new_end_point: advance(start, text(new, new_start, new_end)),
            });
        }
        start = advance(old_point, text(old, old_end, old_end + size));
        (old_start, new_start) = (old_end + size, new_end + size);
    }
    edits.reverse();
    edits
}

fn text(source: &str, start: usize, end: usize) -> &str {
    source.get(start..end).unwrap_or_default()
}

/// The point behind a text that starts at `point`.
fn advance(point: TSPoint, text: &str) -> TSPoint {
    let lines = text.bytes().filter(|byte| *byte == b'\n').count() as u32;
    let last = text
        .rfind('\n')
        .map_or(text.len(), |line| text.len() - line - 1);
    TSPoint {
        row: point.row + lines,
        column: last as u32 + if lines == 0 { point.column } else { 0 },
    }
}
