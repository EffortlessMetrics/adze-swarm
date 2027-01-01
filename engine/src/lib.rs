//! A fast incremental parsing engine.
//!
//! It reads the parse tables of a Tree-sitter grammar and takes the same steps
//! as Tree-sitter, to give the same trees, also for text with mistakes. The
//! README says how far that was checked. What differs is the way it keeps its
//! data:
//!
//! - All nodes of a document lie in one arena. A finished document goes
//!   away as a whole, without a walk over its nodes.
//! - While only one reading of the text is open, the parse stack is a flat
//!   array. Linked stack nodes exist only where several readings are open.
//! - The rows of the parse table are unpacked once, when a state is first used.
//!
//! With `--cfg adze_engine_capi` the crate exports Tree-sitter's C functions, and the
//! shared library can stand in for `libtree-sitter`.
//!
//! The algorithms follow Tree-sitter 0.27.3 by Max Brunsfeld and contributors,
//! which has the MIT license. See `LICENSE-TREE-SITTER`.

pub mod abi;
pub mod alloc_c;
pub mod changed_ranges;
pub mod cursor;
pub mod generated;
pub mod language;
pub mod language_api;
pub mod node;
pub mod parser;
pub mod query;
pub mod tree;
pub mod view;

mod arena;
mod differences;
mod flat;
mod length;
mod lexer;
mod list;
mod memo;
mod reuse;
mod sexp;
mod shape;
mod stack;
mod subtree;
mod tables;
mod unicode;

/// Checks the example of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
