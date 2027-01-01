//! A lower limit for ambiguous input.
//!
//! With the `glr` feature a parser keeps every reading of ambiguous input, so
//! its time and memory can grow much faster than the input. Every parse stops
//! at `adze_glr_core::Driver::MAX_SHARED_LINKS`, about a million extra stack
//! links and readings, or 1,024 for each token of an input over 1,024 tokens.
//! That can still take several seconds and more than a gigabyte. For text that
//! you do not trust, set a lower limit with [`with_ambiguity_limit`].
//!
//! The parser of a grammar imported from Tree-sitter usually keeps 6 readings at
//! most. It keeps all of them, up to the limit, if you set one, if the text has a
//! mistake, or in the rare case that the first way does not get to the end.
//! So does the search that `document.ambiguities()` starts.

use std::cell::Cell;

thread_local! {
    static LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// The limit for a parse that starts now on this thread.
pub(crate) fn ambiguity_limit() -> usize {
    LIMIT.get()
}

/// Run `body` with a lower limit on the ambiguity that one parse may keep.
///
/// `limit` counts the stack links and readings beyond the first of each kind.
/// Zero refuses all input for which the parser must keep a second one, even if
/// later tokens would settle the choice. A grammar without conflicts never
/// uses any. The built-in limit still applies, so a higher value has no effect.
///
/// A parse that needs more stops. `parse` returns
/// [`GlrStackLimit`](crate::errors::ParseErrorReason::GlrStackLimit) with the
/// limit, and `parse_document` returns a failed document with that diagnostic.
/// Input that stays within the limit gives the same result as without it. In text
/// with a mistake, the parser passes over a repair that would need more, so a low
/// limit can lead to another repair or to none. Text for a grammar imported from
/// Tree-sitter can be another exception: without a limit its parser follows only
/// the readings that Tree-sitter keeps, and in rare cases Tree-sitter drops the
/// one with the highest score.
///
/// The limit holds for every parse that `body` starts on this thread, and the
/// earlier limit returns when `body` ends or panics. It does not reach threads
/// that `body` starts. A second limit inside `body` can only lower the first.
/// The limit does not replace a check of the input's length, because
/// unambiguous text also takes time and memory.
///
/// ```
/// use adze::ambiguity_budget::with_ambiguity_limit;
///
/// # mod grammar { pub fn parse(source: &str) -> Result<usize, ()> { Ok(source.len()) } }
/// let result = with_ambiguity_limit(50_000, || grammar::parse("1 + 2"));
/// assert!(result.is_ok());
/// ```
pub fn with_ambiguity_limit<R>(limit: usize, body: impl FnOnce() -> R) -> R {
    replace_limit(limit.min(ambiguity_limit()), body)
}

/// Run `body` with only the built-in limit, whatever the caller has set.
pub(crate) fn without_ambiguity_limit<R>(body: impl FnOnce() -> R) -> R {
    replace_limit(usize::MAX, body)
}

fn replace_limit<R>(limit: usize, body: impl FnOnce() -> R) -> R {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMIT.set(self.0);
        }
    }
    let _restore = Restore(LIMIT.replace(limit));
    body()
}
