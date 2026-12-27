//! Lexing utilities for the runtime.

/// Character-based scanner implementation.
pub mod char_scanner;
pub(crate) mod lookahead;
pub(crate) mod native_callback;
/// Token source trait and data types.
pub mod token_source;
/// Adapter for Tree-sitter lexer functions.
pub mod ts_lexfn_adapter;

pub use char_scanner::CharScanner;
#[doc(hidden)]
pub use lookahead::report_lookahead;
pub use token_source::{Token, TokenSource};
pub use ts_lexfn_adapter::{TSLexState, TsLexFnAdapter, TsLexer};

/// Friendly name for [`TSLexState`]; both names denote the same type.
pub use ts_lexfn_adapter::TSLexState as LexState;
