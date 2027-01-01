//! What the source of a generated parser refers to.
//!
//! `adze_tablegen::tree_sitter_tables` writes a language as Rust source. Most of
//! it is a [`TSLanguage`] as Tree-sitter's generator writes one in C. The lexers
//! are tables here, in place of C functions. [`LexTable::lex`] runs them through
//! Tree-sitter's lexer protocol, so any program that takes a `TSLanguage` can
//! use them. An engine that has the text in memory can walk the tables itself,
//! without one call for each character. See [`GeneratedLanguage`].

use core::ffi::c_char;

use crate::abi::{TSLanguage, TSLexer, TSStateId, TSSymbol};
use crate::language::Lang;

/// Lets a constant with pointers to other constants be a `static`.
#[derive(Debug)]
#[repr(transparent)]
pub struct Shared<T>(pub T);

// SAFETY: a language is plain data, and nothing writes through its pointers.
unsafe impl Sync for Shared<GeneratedLanguage> {}
// SAFETY: a pointer alone gives no access to what it points to.
unsafe impl<const N: usize> Sync for Shared<[*const c_char; N]> {}

/// A language with the tables of its lexers.
///
/// The `TSLanguage` comes first, so a pointer to one of these is also a pointer
/// to its language. Its `lex_fn` and `keyword_lex_fn` give the same results as
/// the tables.
#[repr(C)]
pub struct GeneratedLanguage {
    /// The language as Tree-sitter knows it.
    pub language: TSLanguage,
    /// The automaton behind `lex_fn`.
    pub lexer: &'static LexTable,
    /// The automaton behind `keyword_lex_fn`.
    pub keyword_lexer: Option<&'static LexTable>,
}

/// A [`GeneratedLanguage`] that is what its type says.
///
/// Anybody can write the fields of such a language. To run it, the engine has to
/// trust all of its pointers and numbers, so whoever makes this value vouches
/// for them.
#[derive(Clone, Copy)]
pub struct Generated(&'static Shared<GeneratedLanguage>);

impl Generated {
    /// Trust a generated language.
    ///
    /// # Safety
    ///
    /// Adze's generator wrote the language with all that it points to, and
    /// nobody changed it. Its scanner, if it has one, is the one of the grammar.
    #[must_use]
    pub const unsafe fn new(language: &'static Shared<GeneratedLanguage>) -> Self {
        Self(language)
    }

    /// The language with its tables.
    #[must_use]
    pub const fn language(self) -> &'static GeneratedLanguage {
        &self.0.0
    }

    /// The language as other functions of the engine take it.
    #[must_use]
    pub const fn lang(self) -> Lang {
        // SAFETY: see `Self::new`. The language lives forever.
        unsafe { Lang::new(&raw const self.0.0.language) }
    }
}

/// What a lexer does with one character: stop, or advance to another state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct LexStep(pub u16);

impl LexStep {
    /// No transition: the lexer returns what it has accepted so far.
    pub const STOP: Self = Self(u16::MAX);

    /// The character belongs to the space before the token.
    #[must_use]
    pub const fn skips(self) -> bool {
        self.0 >> 15 != 0
    }

    /// The next state, if this is not [`LexStep::STOP`].
    #[must_use]
    pub const fn state(self) -> u16 {
        self.0 & 0x7FFF
    }
}

/// The step for the characters `start..=end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexRange {
    /// The first character.
    pub start: i32,
    /// The last character.
    pub end: i32,
    /// What the lexer does with them.
    pub step: LexStep,
}

/// One state of a lexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexState {
    /// The token that ends here, or [`LexState::NO_TOKEN`].
    pub accept: TSSymbol,
    /// The step at the end of the input.
    pub at_end: LexStep,
    /// The step for the value -1, a byte that is not part of a character.
    pub invalid: LexStep,
    /// How many [`LexTable::ranges`] belong to the state.
    pub range_count: u16,
    /// The index of the first of them.
    pub first_range: u32,
}

impl LexState {
    /// The state ends no token.
    pub const NO_TOKEN: TSSymbol = u16::MAX;
}

/// A lexer as a deterministic automaton.
///
/// To read a token, start in the state that the lex mode names. In each state,
/// note its token and the position, if it has one, and then look up the step for
/// the next character. Before the end of the input that is
/// `steps[state * class_count + classes[c]]` for ASCII and [`LexTable::ranges`]
/// for the rest.
#[derive(Debug)]
pub struct LexTable {
    /// The states by number.
    pub states: &'static [LexState],
    /// The column of each ASCII character. Characters that no state tells apart
    /// share one.
    pub classes: [u8; 128],
    /// How many columns [`LexTable::steps`] has.
    pub class_count: u8,
    /// The steps for ASCII characters, one row for each state.
    pub steps: &'static [LexStep],
    /// The steps for other characters. Those of one state are sorted and do not
    /// overlap. Characters between them have no step.
    pub ranges: &'static [LexRange],
}

impl LexTable {
    /// The step for a character that is not the end of the input. The value -1
    /// stands for a byte that is not part of a character.
    #[must_use]
    #[inline]
    pub fn step(&self, state: u16, c: i32) -> LexStep {
        if let Some(class) = usize::try_from(c).ok().and_then(|c| self.classes.get(c)) {
            let row = usize::from(state) * usize::from(self.class_count);
            let step = self.steps.get(row + usize::from(*class));
            return step.copied().unwrap_or(LexStep::STOP);
        }
        let Some(state) = self.states.get(usize::from(state)) else {
            return LexStep::STOP;
        };
        if c < 0 {
            return state.invalid;
        }
        let first = state.first_range as usize;
        let ranges = self
            .ranges
            .get(first..first + usize::from(state.range_count));
        let ranges = ranges.unwrap_or_default();
        let next = ranges.partition_point(|range| range.start <= c);
        match next.checked_sub(1).and_then(|i| ranges.get(i)) {
            Some(range) if c <= range.end => range.step,
            _ => LexStep::STOP,
        }
    }

    /// Read a token through Tree-sitter's lexer protocol, as the C function that
    /// Tree-sitter would generate does.
    ///
    /// # Safety
    ///
    /// `lexer` is valid, and its functions can be called.
    pub unsafe fn lex(&self, lexer: *mut TSLexer, state: TSStateId) -> bool {
        let mut number = state;
        let mut result = false;
        // SAFETY: the caller vouches for the lexer and its functions. No
        // reference to it lives across the calls, which change it.
        unsafe {
            while let Some(state) = self.states.get(usize::from(number)) {
                if state.accept != LexState::NO_TOKEN {
                    result = true;
                    (*lexer).result_symbol = state.accept;
                    ((*lexer).mark_end)(lexer);
                }
                let c = (*lexer).lookahead;
                // Only the value 0 can stand for the end.
                let step = if c == 0 && ((*lexer).eof)(lexer) {
                    state.at_end
                } else {
                    self.step(number, c)
                };
                if step == LexStep::STOP {
                    break;
                }
                ((*lexer).advance)(lexer, step.skips());
                number = step.state();
            }
        }
        result
    }
}
