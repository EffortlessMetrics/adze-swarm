//! Stop a parse that takes too long or that nobody needs any more.
//!
//! By default a generated parser runs until it has read all of its input.
//! [`with_time_limit`] sets a deadline, and [`with_stop_flag`] lets another
//! thread end the parse, for example because the text has changed. Both hold for
//! the generated `parse` and `parse_document`, for
//! [`AdzeDocument::reparse`](crate::document::AdzeDocument::reparse), and for the
//! search for mistakes in all of them. A document that was parsed without a
//! limit looks for its mistakes when
//! [`diagnostics`](crate::document::AdzeDocument::diagnostics) is first called.
//! Then the limits around that call count.
//!
//! A parse that stops returns one error, with the reason
//! [`Stopped`](crate::errors::ParseErrorReason::Stopped). There is no document or
//! value for the part that was read, because the parser cannot tell whether the
//! text is valid. Nothing is kept, so the same text can be parsed again.
//!
//! The parser looks at the limits between small steps. It does not interrupt the
//! work that prepares a language before its first parse, a call of an external
//! scanner, or a token while it is read. Building the finished document takes a
//! last moment as well. So a parse can end a little later than its deadline, by
//! more for large input. Limit the length of text that you do not trust, too.
//!
//! The parsers that you drive by hand, such as
//! [`pure_parser::Parser`](crate::pure_parser::Parser), have settings of their own
//! and ignore these.

use crate::errors::{ParseError, ParseErrorReason};
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What ended a parse.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopCause {
    /// The time from [`with_time_limit`] was over.
    TimeLimit,
    /// A flag from [`with_stop_flag`] was set.
    StopFlag,
}

impl std::fmt::Display for StopCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TimeLimit => "parsing stopped at its time limit",
            Self::StopFlag => "parsing stopped because its stop flag was set",
        })
    }
}

#[derive(Clone, Copy)]
enum Deadline {
    At(Instant),
    /// The target has no clock. A parse with a limit must not run without one.
    NoClock,
}

/// A parse that looks at the limits.
#[derive(Clone, Copy)]
struct Watch {
    asked: u32,
    cause: Option<StopCause>,
}

impl Watch {
    const NEW: Self = Self {
        asked: 0,
        cause: None,
    };
}

/// A look at the clock costs about as much as a small parse step, so most
/// questions only look at the flags.
const QUESTIONS_PER_LOOK: u32 = 16;

thread_local! {
    static DEADLINE: Cell<Option<Deadline>> = const { Cell::new(None) };
    static FLAGS: RefCell<Vec<Arc<AtomicBool>>> = const { RefCell::new(Vec::new()) };
    /// Whether a parse with a limit runs. This is apart from the rest because
    /// every parse asks for it at each small step.
    static WATCHED: Cell<bool> = const { Cell::new(false) };
    static WATCH: Cell<Watch> = const { Cell::new(Watch::NEW) };
}

/// Run `body`, and stop each parse in it that is not done after `limit`.
///
/// The time starts with this call, so all parses in `body` share it. Once it is
/// over, every further parse in `body` stops at once. `body` itself runs on.
///
/// The limit holds on this thread only, and ends with `body`, also if that
/// panics. Of two limits inside each other, the one that ends first counts. Zero
/// stops every parse. On `wasm32-unknown-unknown` Rust has no clock, so there
/// every limit does.
///
/// ```
/// use adze::parse_stop::with_time_limit;
/// use std::time::Duration;
///
/// # mod grammar { pub fn parse(source: &str) -> Result<usize, ()> { Ok(source.len()) } }
/// let result = with_time_limit(Duration::from_millis(200), || grammar::parse("1 + 2"));
/// assert!(result.is_ok());
/// ```
pub fn with_time_limit<R>(limit: Duration, body: impl FnOnce() -> R) -> R {
    struct Restore(Option<Deadline>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DEADLINE.set(self.0);
        }
    }
    let outer = DEADLINE.get();
    let own = if cfg!(all(target_family = "wasm", target_os = "unknown")) {
        Some(Deadline::NoClock)
    } else {
        // A time that the clock cannot reach is no limit.
        Instant::now().checked_add(limit).map(Deadline::At)
    };
    let _restore = Restore(outer);
    DEADLINE.set(match (outer, own) {
        (Some(Deadline::At(outer)), Some(Deadline::At(own))) => Some(Deadline::At(outer.min(own))),
        (outer, own) => own.or(outer),
    });
    body()
}

/// Run `body`, and stop each parse in it once `flag` is `true`.
///
/// Keep a clone of the flag to set it from another thread. Parses do not reset
/// it: while it is `true`, each one in `body` stops at once.
///
/// The flag counts on this thread only, and until `body` ends or panics. Flags
/// and time limits can be used together, and each of them stops a parse.
///
/// ```
/// use adze::parse_stop::with_stop_flag;
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicBool, Ordering};
///
/// # mod grammar { pub fn parse(source: &str) -> Result<usize, ()> { Ok(source.len()) } }
/// let stop = Arc::new(AtomicBool::new(false));
/// let parsing = {
///     let stop = Arc::clone(&stop);
///     std::thread::spawn(move || with_stop_flag(&stop, || grammar::parse("1 + 2")))
/// };
/// // The text has changed, so the result is of no use.
/// stop.store(true, Ordering::Relaxed);
/// let _ = parsing.join();
/// ```
pub fn with_stop_flag<R>(flag: &Arc<AtomicBool>, body: impl FnOnce() -> R) -> R {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            FLAGS.with_borrow_mut(|flags| flags.truncate(self.0));
        }
    }
    let _restore = FLAGS.with_borrow_mut(|flags| {
        let restore = Restore(flags.len());
        flags.push(Arc::clone(flag));
        restore
    });
    body()
}

#[cfg(feature = "runtime-e2e")]
thread_local! {
    /// Questions until a parse is told to stop, for tests of every such place.
    static STOP_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(feature = "runtime-e2e")]
const STOPPED: usize = usize::MAX;

/// Run `body`, and stop its first parse at question number `questions`. Also returns
/// whether it got there. A test can reach every place that asks this way.
#[cfg(feature = "runtime-e2e")]
#[doc(hidden)]
pub fn stop_after<R>(questions: usize, body: impl FnOnce() -> R) -> (R, bool) {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            STOP_AFTER.set(self.0);
        }
    }
    let _restore = Restore(STOP_AFTER.replace(Some(questions)));
    let result = body();
    (result, STOP_AFTER.take() == Some(STOPPED))
}

fn reached(look_at_clock: bool) -> Option<StopCause> {
    #[cfg(feature = "runtime-e2e")]
    match STOP_AFTER.get() {
        None | Some(STOPPED) => {}
        Some(0) => {
            STOP_AFTER.set(Some(STOPPED));
            return Some(StopCause::StopFlag);
        }
        Some(left) => STOP_AFTER.set(Some(left - 1)),
    }
    let set = |flag: &Arc<AtomicBool>| flag.load(Ordering::Relaxed);
    if FLAGS.with_borrow(|flags| flags.iter().any(set)) {
        return Some(StopCause::StopFlag);
    }
    let over = match DEADLINE.get() {
        None => false,
        Some(Deadline::NoClock) => true,
        Some(Deadline::At(end)) => look_at_clock && Instant::now() >= end,
    };
    over.then_some(StopCause::TimeLimit)
}

/// Whether the parse on this thread has to stop. Every engine asks this between
/// its steps and then ends in any way it likes. Once the answer is yes, it stays
/// so until the parse has ended, and [`watched`] drops whatever comes out.
#[inline(always)]
pub(crate) fn requested() -> bool {
    WATCHED.get() && ask()
}

/// Kept out of the parsers' loops, which mostly run without a limit.
#[cold]
#[inline(never)]
fn ask() -> bool {
    let mut watch = WATCH.get();
    if watch.cause.is_none() {
        watch.cause = reached(watch.asked.is_multiple_of(QUESTIONS_PER_LOOK));
        watch.asked = watch.asked.wrapping_add(1);
        WATCH.set(watch);
    }
    watch.cause.is_some()
}

/// Whether the caller has set any limit on this thread.
pub(crate) fn is_limited() -> bool {
    let limited = DEADLINE.get().is_some() || !FLAGS.with_borrow(Vec::is_empty);
    #[cfg(feature = "runtime-e2e")]
    let limited = limited || STOP_AFTER.get().is_some();
    limited
}

/// Run one parse under the limits of this thread. `Err` if it was stopped,
/// whatever it returned: some engine may have taken the stop for a mistake.
pub(crate) fn watched<R>(parse: impl FnOnce() -> R) -> Result<R, StopCause> {
    struct Restore(bool, Watch);
    impl Drop for Restore {
        fn drop(&mut self) {
            WATCHED.set(self.0);
            WATCH.set(self.1);
        }
    }
    if !is_limited() {
        return Ok(parse());
    }
    // A conversion in a grammar can call another parser.
    let _restore = Restore(WATCHED.replace(true), WATCH.replace(Watch::NEW));
    let parsed = (!requested()).then(parse);
    match (WATCH.get().cause, parsed) {
        (None, Some(parsed)) => Ok(parsed),
        (cause, _) => Err(cause.unwrap_or(StopCause::TimeLimit)),
    }
}

/// As [`watched`], for the generated entry points.
pub(crate) fn watched_parse<R>(
    parse: impl FnOnce() -> Result<R, Vec<ParseError>>,
) -> Result<R, Vec<ParseError>> {
    watched(parse).unwrap_or_else(|cause| Err(vec![stopped(cause)]))
}

/// The error for a construction of typed values that has to stop.
pub(crate) fn requested_error() -> Option<ParseError> {
    requested().then(|| stopped(WATCH.get().cause.unwrap_or(StopCause::TimeLimit)))
}

pub(crate) fn stopped(cause: StopCause) -> ParseError {
    ParseError {
        reason: ParseErrorReason::Stopped(cause),
        start: 0,
        end: 0,
        expected: Vec::new(),
    }
}
