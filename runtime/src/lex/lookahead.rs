//! How far a generated lexer looked before it settled on a token.
//!
//! A token can depend on bytes after its own end: `12` before `.5` and an
//! unclosed quote both read ahead. Incremental parsing may keep a token only
//! when an edit lies beyond everything its lexer read.
//!
//! The report travels beside the callback rather than through the lexer's
//! backing storage, whose layout other adapters also supply.

use std::cell::Cell;

/// A lexer that never reported its reads may have looked anywhere.
const UNREPORTED: usize = usize::MAX;

thread_local! {
    static FURTHEST: Cell<usize> = const { Cell::new(UNREPORTED) };
}

/// Called by a generated lexer when it returns: one past the furthest index
/// it asked for. Asking at the end of the input counts, whether the lexer
/// read there or only compared lengths.
#[doc(hidden)]
#[inline]
pub fn report_lookahead(furthest: usize) {
    FURTHEST.set(furthest);
}

/// Forget the previous token before calling a lexer.
pub(crate) fn reset() {
    FURTHEST.set(UNREPORTED);
}

/// One past the last byte that decided a token ending at `end`, or
/// `usize::MAX` when the lexer did not say.
///
/// Every token counts as having seen the byte after it. A lexer that reached
/// the last byte counts as having seen the end of the input, because the
/// length check that stopped it reads no byte.
pub(crate) fn settled(end: usize, source_len: usize) -> usize {
    match FURTHEST.get() {
        UNREPORTED => UNREPORTED,
        furthest => {
            let read = furthest.max(end.saturating_add(1));
            if read >= source_len {
                source_len.saturating_add(1)
            } else {
                read
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lookahead_is_unknown_until_a_lexer_reports_it() {
        reset();
        assert_eq!(settled(1, 10), usize::MAX);
        report_lookahead(0);
        assert_eq!(settled(1, 10), 2);
        report_lookahead(6);
        assert_eq!(settled(1, 10), 6);
        reset();
        assert_eq!(settled(1, 10), usize::MAX);
    }

    #[test]
    fn test_reaching_the_last_byte_counts_as_seeing_the_end() {
        reset();
        report_lookahead(9);
        assert_eq!(settled(1, 10), 9);
        report_lookahead(10);
        assert_eq!(settled(1, 10), 11);
    }
}
