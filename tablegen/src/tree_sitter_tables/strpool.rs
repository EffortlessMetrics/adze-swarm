//! Names as small numbers.

use std::num::NonZeroU32;

use indexmap::IndexSet;
use rustc_hash::FxBuildHasher;

/// The number of an interned string, counted from 1 in the order of interning.
#[derive(Clone, Copy, PartialEq, PartialOrd, Ord, Hash, Debug, Eq)]
pub(crate) struct StrId(NonZeroU32);

impl StrId {
    /// The position in the pool, counted from 0.
    pub(crate) const fn index(self) -> usize {
        self.0.get() as usize - 1
    }

    /// The number itself, for packed encodings where 0 means "none".
    pub(crate) const fn raw(self) -> u32 {
        self.0.get()
    }

    /// Inverse of [`Self::raw`]. Zero gives the empty string.
    pub(crate) const fn from_raw(raw: u32) -> Self {
        Self(match NonZeroU32::new(raw) {
            Some(raw) => raw,
            None => NonZeroU32::MIN,
        })
    }
}

impl Default for StrId {
    fn default() -> Self {
        StrPool::EMPTY_STR_ID
    }
}

/// All strings of a grammar, each of them once.
#[derive(Clone, Debug)]
pub(crate) struct StrPool {
    strings: IndexSet<Box<str>, FxBuildHasher>,
}

impl Default for StrPool {
    fn default() -> Self {
        let mut pool = Self {
            strings: IndexSet::default(),
        };
        let empty_id = pool.intern("");
        debug_assert_eq!(empty_id, Self::EMPTY_STR_ID);
        let end_id = pool.intern("end");
        debug_assert_eq!(end_id, Self::END_NAME_ID);
        pool
    }
}

impl StrPool {
    pub(crate) const EMPTY_STR_ID: StrId = StrId::from_raw(1);
    pub(crate) const END_NAME_ID: StrId = StrId::from_raw(2);

    pub(crate) fn intern(&mut self, s: &str) -> StrId {
        let index = match self.strings.get_index_of(s) {
            Some(index) => index,
            None => self.strings.insert_full(s.into()).0,
        };
        StrId::from_raw(index as u32 + 1)
    }

    pub(crate) fn resolve(&self, id: StrId) -> &str {
        self.strings.get_index(id.index()).map_or("", |s| s)
    }
}
