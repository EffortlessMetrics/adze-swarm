//! Limits for constructing generated typed values.
//!
//! A generated root starts at depth zero. Each generated struct or enum
//! inside it adds one. Box, Option, Spanned, individual list slots and
//! hidden syntax wrappers do not add depth. All siblings share a depth.
//!
//! A deeper value returns [`RecursionLimit`](crate::errors::ParseErrorReason::RecursionLimit)
//! through generated `parse`, document projection and `Extract::try_extract`.
//! The document itself remains available for syntax-only work. The legacy
//! `Extract::extract` signature cannot return an error and panics on refusal.
//! With `panic = "abort"`, use a fallible entry point instead.
//!
//! Construction uses a separate stack of suspended constructors. A limit
//! still matters because Rust may recursively drop or format the completed
//! value. Handwritten extractors, user transformations and destructors are
//! responsible for their own stack use.
//!
//! An operator chain such as `1 - 2 - 3` nests one level per operator, so
//! ordinary long expressions need far more depth than nested parentheses.
//! The limit is the largest power of two that keeps two operations safe in
//! an unoptimized build: dropping a value on a 256 KiB thread, and the
//! derived `Debug`, `Clone` and `PartialEq` on a 2 MiB thread, the default
//! size for a spawned thread. Those measured 90 to 170 and up to 1,250
//! bytes of stack per level. A type with very large values can use more.
//!
//! For longer input, such as a generated sum with thousands of terms, raise
//! the limit with [`with_depth_limit`] on a thread that has enough stack.

use std::cell::Cell;

/// Maximum depth below a generated root, inclusive, unless
/// [`with_depth_limit`] sets another one.
pub const TYPED_EXTRACTION_DEPTH_LIMIT: usize = 1024;

thread_local! {
    static LIMIT: Cell<usize> = const { Cell::new(TYPED_EXTRACTION_DEPTH_LIMIT) };
}

/// The limit for values that this thread extracts now.
pub(crate) fn depth_limit() -> usize {
    LIMIT.get()
}

/// Run `body` with another depth limit for typed values.
///
/// The limit holds for every value that `body` extracts on this thread, and
/// the earlier limit returns when `body` ends or panics. It does not reach
/// threads that `body` starts.
///
/// Building the value needs no extra stack. Dropping it does, and so do its
/// derived `Debug`, `Clone` and `PartialEq`, because they visit it
/// recursively. A failed extraction also drops what it has built so far.
/// Overflowing the stack aborts the process, so above
/// [`TYPED_EXTRACTION_DEPTH_LIMIT`] run `body` and use the value on a thread
/// with enough stack. In an unoptimized build, 2 KiB per level was enough for
/// the types that were measured.
///
/// An extraction reads the limit once, when it starts.
///
/// ```
/// use adze::extract_budget::with_depth_limit;
///
/// # mod grammar { pub fn parse(source: &str) -> Result<usize, ()> { Ok(source.len()) } }
/// const DEPTH: usize = 20_000;
/// let source = vec!["1"; 5_000].join(" + ");
/// std::thread::Builder::new()
///     .stack_size(DEPTH * 2048)
///     .spawn(move || {
///         let value = with_depth_limit(DEPTH, || grammar::parse(&source));
///         assert!(value.is_ok());
///     })?
///     .join()
///     .unwrap();
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn with_depth_limit<R>(limit: usize, body: impl FnOnce() -> R) -> R {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMIT.set(self.0);
        }
    }
    let _restore = Restore(LIMIT.replace(limit));
    body()
}
