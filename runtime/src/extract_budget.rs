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

/// Maximum depth below a generated root, inclusive.
pub const TYPED_EXTRACTION_DEPTH_LIMIT: usize = 256;
