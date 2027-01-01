//! Parsers that wait for the next text of their language.
//!
//! A parser learns from each text: which rows of the parse table are in use,
//! and which token begins with which characters. A new one starts from nothing,
//! and for a text of a few kilobytes that is a good part of the work.

use crate::generated::Generated;
use crate::parser::{TSParser, ts_parser_delete, ts_parser_new, ts_parser_reset};
use std::ptr::NonNull;
use std::sync::{Mutex, PoisonError};

/// So many wait at most. Each of them can hold a few megabytes.
const MAX_WAITING: usize = 8;

static WAITING: Mutex<Vec<Parser>> = Mutex::new(Vec::new());

/// A parser with its language, which it keeps.
pub(super) struct Parser {
    parser: NonNull<TSParser>,
    language: usize,
}

// SAFETY: a parser has no ties to the thread that made it, and its scanner is
// gone between two texts.
unsafe impl Send for Parser {}

impl Parser {
    /// One for this language. `None` if the engine does not know its version.
    pub(super) fn of(language: Generated) -> Option<Self> {
        let address = std::ptr::from_ref(language.language()).addr();
        let waiting = {
            let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
            let found = waiting.iter().rposition(|one| one.language == address);
            found.map(|index| waiting.remove(index))
        };
        waiting.or_else(|| {
            let mut new = Self {
                parser: NonNull::new(ts_parser_new())?,
                language: address,
            };
            // SAFETY: the parser is valid, and whoever made the value vouches
            // for the language.
            let did_set =
                unsafe { (new.parser.as_mut()).set_generated_language(language.language()) };
            did_set.then_some(new)
        })
    }

    pub(super) fn as_ptr(&self) -> *mut TSParser {
        self.parser.as_ptr()
    }

    /// Let the parser wait for its next text. The one that waited longest goes
    /// if there are too many.
    pub(super) fn wait(self) {
        // SAFETY: the parser is valid.
        unsafe { ts_parser_reset(self.as_ptr()) };
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.push(self);
        let oldest = (waiting.len() > MAX_WAITING).then(|| waiting.remove(0));
        drop(waiting);
        drop(oldest);
    }
}

impl Drop for Parser {
    fn drop(&mut self) {
        // SAFETY: the parser comes from `ts_parser_new`, and nobody uses it
        // again.
        unsafe { ts_parser_delete(self.as_ptr()) };
    }
}
