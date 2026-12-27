//! Opt-in instrumentation for generated parser integration tests.
//! A scope sees only synchronous invocations on its calling thread.

use super::EngineDispatch;
use std::cell::Cell;

/// Cumulative (index constructions, source bytes visited) on this thread.
/// Take differences around one synchronous generated document call.
pub fn document_index_counts() -> (usize, usize) {
    crate::document::index_build_stats()
}

/// Engine selection and physical execution are distinct observations.
/// A second execution (including a diagnostic reparse) is a second event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The decoded-table policy returned this decision.
    Selected(EngineDispatch),
    /// The deterministic parser received bytes.
    LrInput,
    /// The generated adapter submitted input to the streaming driver.
    StreamingInput,
    /// The adapter submitted a fully lexed synthetic input to the common driver.
    TokenInput,
    /// The legacy GLR parser was instantiated.
    LegacyCreated,
    /// `parser_v4` received input. No generated entry point does this.
    TableParserInput,
}

thread_local! {
    static EVENTS: Cell<Option<Vec<Event>>> = const { Cell::new(None) };
}

pub(crate) fn record(event: Event) {
    EVENTS.with(|slot| {
        if let Some(mut events) = slot.take() {
            events.push(event);
            slot.set(Some(events));
        }
    });
}

/// Collect events for `run`, restoring the outer scope even on unwind.
/// Outside an active scope no trace vector is allocated.
pub fn observe<T>(run: impl FnOnce() -> T) -> (T, Vec<Event>) {
    struct Restore(Option<Vec<Event>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            EVENTS.set(self.0.take());
        }
    }

    let _outer = Restore(EVENTS.replace(Some(Vec::new())));
    let result = run();
    (result, EVENTS.take().unwrap_or_default())
}
