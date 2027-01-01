//! Checked reading of the generator's own tables.
//!
//! The passes find variables, states and sets by number. If such a number leads
//! nowhere, the generator has a mistake, whatever the grammar says. The caller
//! then gets an error that names the table, and not a panic in a build script.

use std::ops::Range;

use rustc_hash::FxHashMap;
use thiserror::Error;

use super::rules::Symbol;

/// Something that always holds in the generator did not hold.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub(crate) enum InternalError {
    #[error("internal error of the table generator: there is no {what} number {index}")]
    Missing { what: &'static str, index: usize },
    #[error("internal error of the table generator: {0}")]
    Broken(&'static str),
}

pub(crate) type InternalResult<T> = Result<T, InternalError>;

impl InternalError {
    #[cold]
    const fn missing(what: &'static str, index: usize) -> Self {
        Self::Missing { what, index }
    }
}

/// A number that can stand for a place in a table.
pub(crate) trait Number: Copy {
    fn place(self) -> usize;
}

impl Number for usize {
    fn place(self) -> usize {
        self
    }
}

impl Number for u32 {
    fn place(self) -> usize {
        self as usize
    }
}

/// Reading by number, with an error that says `what` is missing.
pub(crate) trait Lookup<T> {
    fn at(&self, index: impl Number, what: &'static str) -> InternalResult<&T>;
    fn at_mut(&mut self, index: impl Number, what: &'static str) -> InternalResult<&mut T>;
    fn part(&self, range: Range<usize>, what: &'static str) -> InternalResult<&[T]>;
    fn part_mut(&mut self, range: Range<usize>, what: &'static str) -> InternalResult<&mut [T]>;
}

impl<T> Lookup<T> for [T] {
    #[inline]
    fn at(&self, index: impl Number, what: &'static str) -> InternalResult<&T> {
        self.get(index.place())
            .ok_or_else(|| InternalError::missing(what, index.place()))
    }

    #[inline]
    fn at_mut(&mut self, index: impl Number, what: &'static str) -> InternalResult<&mut T> {
        self.get_mut(index.place())
            .ok_or_else(|| InternalError::missing(what, index.place()))
    }

    #[inline]
    fn part(&self, range: Range<usize>, what: &'static str) -> InternalResult<&[T]> {
        let end = range.end;
        self.get(range)
            .ok_or_else(|| InternalError::missing(what, end))
    }

    #[inline]
    fn part_mut(&mut self, range: Range<usize>, what: &'static str) -> InternalResult<&mut [T]> {
        let end = range.end;
        self.get_mut(range)
            .ok_or_else(|| InternalError::missing(what, end))
    }
}

/// The value that a map has for each symbol of the grammar.
#[inline]
pub(crate) fn for_symbol<'m, T>(
    map: &'m FxHashMap<Symbol, T>,
    symbol: Symbol,
    what: &'static str,
) -> InternalResult<&'m T> {
    map.get(&symbol)
        .ok_or_else(|| InternalError::missing(what, symbol.index as usize))
}

/// `Iterator::any` for a test that can fail.
#[inline]
pub(crate) fn try_any<T>(
    items: impl IntoIterator<Item = T>,
    mut test: impl FnMut(T) -> InternalResult<bool>,
) -> InternalResult<bool> {
    for item in items {
        if test(item)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `Vec::retain` for a test that can fail. After an error nothing more is removed.
pub(crate) fn try_retain<T>(
    items: &mut Vec<T>,
    mut keep: impl FnMut(&T) -> InternalResult<bool>,
) -> InternalResult<()> {
    let mut result = Ok(());
    items.retain(|item| {
        if result.is_err() {
            return true;
        }
        keep(item).unwrap_or_else(|error| {
            result = Err(error);
            true
        })
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_the_table_and_the_number() {
        let mut states = [1, 2, 3];
        assert_eq!(states.at(2u32, "state"), Ok(&3));
        assert_eq!(states.part(1..3, "state"), Ok(&[2, 3][..]));
        let text = states.at_mut(3usize, "state").unwrap_err().to_string();
        assert_eq!(
            text,
            "internal error of the table generator: there is no state number 3"
        );
        assert!(states.part(2..4, "state").is_err());
    }
}
