//! Runs the same C functions of two libraries: Tree-sitter's own, and
//! `adze-engine`. The modules [`c`] and [`engine`] hold the same code, which
//! `calls.rs` has, and differ only in the functions that it calls.

mod texts;

// Tables from Adze's generator. Tree-sitter reads them as its own, and a test of
// adze-tool keeps them current.
#[path = "../../../tool/tests/engine_language/blocks.rs"]
#[expect(unused_imports, reason = "the lexer of this grammar has no long lists")]
mod blocks;
#[path = "../../../tool/tests/engine_language/forked_blocks.rs"]
#[expect(unused_imports, reason = "the lexer of this grammar has no long lists")]
mod forked_blocks;

pub use texts::{Change, Random, document};

/// Tree-sitter's C library, by way of the `tree-sitter` crate.
pub mod c {
    use tree_sitter::ffi::*;

    /// C has no other way.
    unsafe fn exact_reuse(_parser: *mut TSParser) {}

    include!("calls.rs");
}

/// The engine of this repository.
pub mod engine {
    use adze_engine::abi::*;
    use adze_engine::cursor::*;
    use adze_engine::language_api::*;
    use adze_engine::node::*;
    use adze_engine::parser::*;
    use adze_engine::query::*;
    use adze_engine::tree::*;

    /// Take C's own steps after an edit.
    unsafe fn exact_reuse(parser: *mut TSParser) {
        // SAFETY: the caller has a valid parser.
        unsafe { ts_parser_set_exact_reuse(parser, true) }
    }

    include!("calls.rs");
}

/// A grammar of the import test of `adze-tool`, with its scanner in C. Its blocks
/// are made by indentation, and its lines end only outside of brackets.
#[derive(Clone, Copy, Debug)]
pub enum Grammar {
    /// `blocks.js`.
    Blocks,
    /// The same with one more rule, so that a name and a bracket can be two
    /// things.
    ForkedBlocks,
}

impl Grammar {
    fn language(self) -> *const adze_engine::abi::TSLanguage {
        match self {
            Self::Blocks => blocks::language(),
            Self::ForkedBlocks => forked_blocks::language(),
        }
    }
}

/// A row and a column.
pub type Place = (u32, u32);

/// What the C functions say about a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Steps to the root.
    pub depth: u32,
    /// The names of the symbol and of the one in the grammar.
    pub kinds: [String; 2],
    /// The field in the parent.
    pub field: Option<String>,
    /// Where the node begins and ends.
    pub bytes: [u32; 2],
    /// The same in rows and columns.
    pub places: [Place; 2],
    /// The parse states of the node and behind it.
    pub states: [u16; 2],
    /// Named, extra, missing, mistake, with a mistake inside, changed.
    pub flags: [bool; 6],
    /// Children, named children, all nodes below.
    pub counts: [u32; 3],
}

/// A match of a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The number of the match.
    pub id: u32,
    /// The number of the pattern.
    pub pattern: u16,
    /// The index, the kind and the bytes of each capture.
    pub captures: Vec<(u32, String, [u32; 2])>,
}

/// What a query gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The query has a mistake at this byte and of this type.
    Mistake(u32, u32),
    /// All matches, the same by capture with the index of the capture, and
    /// whether there were too many.
    Found(Vec<Found>, Vec<(Found, u32)>, bool),
}

/// The limits of a query.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    /// Matches have to touch these bytes.
    pub bytes: Option<(u32, u32)>,
    /// Matches have to lie in these bytes.
    pub inside: Option<(u32, u32)>,
    /// How many matches can be open at the same time.
    pub matches: Option<u32>,
    /// How deep patterns can begin.
    pub depth: Option<u32>,
}

/// When the progress callback of a parser says that it shall stop.
#[derive(Clone, Copy, Debug)]
pub enum Stop {
    /// Only in this call, the first of which is 1.
    At(u32),
    /// In each call.
    Always,
}

/// How a parser gets its text.
#[derive(Clone, Copy, Debug)]
pub enum Input {
    /// UTF-8 in one piece.
    Whole,
    /// UTF-8 in pieces of so many bytes.
    Pieces(usize),
    /// UTF-16 with the low byte first, in one piece.
    Utf16,
}
