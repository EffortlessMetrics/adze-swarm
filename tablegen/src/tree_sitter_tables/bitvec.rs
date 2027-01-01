//! A set of bits that is combined a word at a time.

use std::hash::{Hash, Hasher};

use super::lookup::{InternalResult, Lookup};

/// A set of small numbers, one bit for each.
#[derive(Clone, Debug, Default)]
pub(crate) struct BitVec {
    words: Vec<u64>,
}

impl BitVec {
    pub(crate) const fn new() -> Self {
        Self { words: Vec::new() }
    }

    pub(crate) fn with_capacity(n_bits: usize) -> Self {
        Self {
            words: Vec::with_capacity(n_bits.div_ceil(64)),
        }
    }

    pub(crate) fn as_slice(&self) -> &[u64] {
        &self.words
    }

    pub(crate) fn contains(&self, index: usize) -> bool {
        self.words
            .get(index / 64)
            .is_some_and(|word| word >> (index % 64) & 1 != 0)
    }

    pub(crate) fn insert(&mut self, index: usize) {
        if index / 64 >= self.words.len() {
            self.words.resize(index / 64 + 1, 0);
        }
        if let Some(word) = self.words.get_mut(index / 64) {
            *word |= 1 << (index % 64);
        }
    }

    /// Returns whether the bit was set.
    pub(crate) fn remove(&mut self, index: usize) -> bool {
        let found = self.contains(index);
        if let Some(word) = self.words.get_mut(index / 64) {
            *word &= !(1 << (index % 64));
        }
        found
    }

    pub(crate) fn count(&self) -> usize {
        self.words
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.words.iter().all(|&word| word == 0)
    }

    /// Add all bits of `other`. Returns whether any of them is new.
    #[inline]
    pub(crate) fn insert_all(&mut self, other: &Self) -> bool {
        if other.words.len() > self.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        let mut any_new = 0u64;
        for (word, &added) in self.words.iter_mut().zip(&other.words) {
            any_new |= added & !*word;
            *word |= added;
        }
        any_new != 0
    }

    /// The words up to the last one that has a bit.
    fn significant(&self) -> &[u64] {
        let used = self.words.iter().rposition(|&word| word != 0);
        self.words.split_at(used.map_or(0, |last| last + 1)).0
    }
}

impl PartialEq for BitVec {
    fn eq(&self, other: &Self) -> bool {
        self.significant() == other.significant()
    }
}

impl Eq for BitVec {}

impl Hash for BitVec {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.significant().hash(state);
    }
}

impl Ord for BitVec {
    /// The set that has the lowest bit that is not in both is the greater one.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let length = self.words.len().max(other.words.len());
        let word = |set: &Self, i: usize| set.words.get(i).copied().unwrap_or(0);
        (0..length)
            .map(|i| {
                word(self, i)
                    .reverse_bits()
                    .cmp(&word(other, i).reverse_bits())
            })
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    }
}

impl PartialOrd for BitVec {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A table of bits. Each row starts with a new word, so rows can be combined a
/// word at a time.
pub(crate) struct BitMatrix {
    row_words: usize,
    words: Vec<u64>,
}

impl BitMatrix {
    pub(crate) fn new(rows: usize, columns: usize) -> Self {
        let row_words = columns.div_ceil(64);
        Self {
            row_words,
            words: vec![0; rows * row_words],
        }
    }

    #[inline]
    pub(crate) fn row(&self, row: usize) -> InternalResult<&[u64]> {
        let start = row * self.row_words;
        self.words
            .part(start..start + self.row_words, "word of a bit table")
    }

    #[inline]
    pub(crate) fn insert(&mut self, row: usize, column: usize) -> InternalResult<()> {
        self.insert_all(row, &[column])
    }

    /// Set the bits of these columns in one row.
    #[inline]
    pub(crate) fn insert_all(&mut self, row: usize, columns: &[usize]) -> InternalResult<()> {
        let start = row * self.row_words;
        let row = self
            .words
            .part_mut(start..start + self.row_words, "word of a bit table")?;
        for column in columns {
            *row.at_mut(column / 64, "column of a bit table")? |= 1 << (column % 64);
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn contains(&self, row: usize, column: usize) -> InternalResult<bool> {
        let word = self.row(row)?.at(column / 64, "column of a bit table")?;
        Ok(word >> (column % 64) & 1 != 0)
    }
}

/// The indices of the set bits.
pub(crate) struct SetBitsIter<'a> {
    rest: std::iter::Enumerate<std::slice::Iter<'a, u64>>,
    index: usize,
    word: u64,
}

impl<'a> SetBitsIter<'a> {
    #[must_use]
    pub(crate) fn new(data: &'a [u64]) -> Self {
        Self {
            rest: data.iter().enumerate(),
            index: 0,
            word: 0,
        }
    }
}

impl Iterator for SetBitsIter<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        while self.word == 0 {
            let (index, &word) = self.rest.next()?;
            self.index = index;
            self.word = word;
        }
        let bit = self.word.trailing_zeros() as usize;
        self.word &= self.word - 1; // clear the lowest set bit
        Some(self.index * 64 + bit)
    }
}
