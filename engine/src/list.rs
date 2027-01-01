//! A list that gives a spare item for a place that it does not have.

use std::ops::{Deref, DerefMut};

/// A vector for which the code knows that an index is valid, but the compiler
/// does not. A wrong index would give the spare item in place of a panic, as
/// this library must not stop a program in C.
pub(crate) struct List<T> {
    items: Vec<T>,
    spare: T,
}

impl<T> List<T> {
    pub(crate) fn new(spare: T) -> Self {
        Self {
            items: Vec::new(),
            spare,
        }
    }

    #[inline]
    pub(crate) fn at(&self, index: usize) -> &T {
        self.items.get(index).unwrap_or(&self.spare)
    }

    #[inline]
    pub(crate) fn at_mut(&mut self, index: usize) -> &mut T {
        self.items.get_mut(index).unwrap_or(&mut self.spare)
    }
}

impl<T> Deref for List<T> {
    type Target = Vec<T>;

    #[inline]
    fn deref(&self) -> &Vec<T> {
        &self.items
    }
}

impl<T> DerefMut for List<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.items
    }
}
