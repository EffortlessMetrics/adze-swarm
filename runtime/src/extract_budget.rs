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

/// Maximum depth below a generated root, inclusive.
pub const TYPED_EXTRACTION_DEPTH_LIMIT: usize = 1024;
