//! Parse the next version of a document after an edit.

use super::{AdzeDocument, IncrementalFallbackReason};
use crate::errors::{ParseError, ParseErrorReason};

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
    /// Experimental. The result always equals `parse_document(new_source)`.
    /// This version parses the whole text each time and says so: the new
    /// [`metadata`](Self::metadata) has `incremental_requested` set and a
    /// `fallback_reason`. The reason is
    /// [`UnsupportedEdit`](IncrementalFallbackReason::UnsupportedEdit) when
    /// `edits` do not lead from this text to `new_source`, and
    /// [`FullReparseOnly`](IncrementalFallbackReason::FullReparseOnly)
    /// otherwise.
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
        let reason = if edits_lead_to(self.source_bytes(), new_source.as_bytes(), edits) {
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

/// Whether `edits` account for every byte that differs between the texts.
fn edits_lead_to(old: &[u8], new: &[u8], edits: &[SourceEdit]) -> bool {
    // Parts of the text that no edit has replaced: where each starts now,
    // where it started in the old text, and its length.
    let mut kept = vec![(0, 0, old.len())];
    let mut len = old.len();
    for edit in edits {
        let (start, old_end, new_end) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        if start > old_end || start > new_end || old_end > len {
            return false;
        }
        let Some(edited_len) = (len - old_end).checked_add(new_end) else {
            return false;
        };
        let mut next = Vec::with_capacity(kept.len() + 1);
        for (now, before, size) in kept {
            let end = now + size;
            if now < start {
                next.push((now, before, end.min(start) - now));
            }
            if end > old_end {
                let from = now.max(old_end);
                next.push((from - old_end + new_end, before + (from - now), end - from));
            }
        }
        kept = next;
        len = edited_len;
    }
    len == new.len()
        && kept.iter().all(|&(now, before, size)| {
            matches!(
                (new.get(now..now + size), old.get(before..before + size)),
                (Some(new), Some(old)) if new == old
            )
        })
}
