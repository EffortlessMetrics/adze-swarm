//! What scans that read far have found.
//!
//! Error repair asks for the same place again and again. A scanner that looks
//! for the end of a long string then reads the rest of the text each time.

use super::generated::{ScannedToken, Slots};
use std::collections::HashMap;

/// Bytes that a scan must read to be worth remembering.
pub(crate) const LONG_SCAN: usize = 128;
/// Most scans that are remembered at once.
const MAX_LONG_SCANS: usize = 4096;

/// A token and the scanner's state behind it.
type Found = Option<(ScannedToken, Vec<u8>)>;

/// Long scans of one text, by position.
///
/// As in Tree-sitter, a scanner's answer depends on nothing but the text, the
/// slots and the state that it saves.
#[derive(Debug, Default)]
pub(crate) struct LongScans {
    by_position: HashMap<usize, Vec<LongScan>>,
    count: usize,
}

#[derive(Debug)]
struct LongScan {
    before: Vec<u8>,
    valid: Slots,
    found: Found,
}

impl LongScans {
    /// What the scanner found at `position` in the state `before`, if known.
    pub(crate) fn get(&self, position: usize, before: &[u8], valid: &[bool]) -> Option<&Found> {
        let here = self.by_position.get(&position)?;
        here.iter()
            .find(|scan| scan.before == before && scan.valid.as_slice() == valid)
            .map(|scan| &scan.found)
    }

    pub(crate) fn insert(&mut self, position: usize, before: &[u8], valid: &[bool], found: Found) {
        if self.count >= MAX_LONG_SCANS {
            *self = Self::default();
        }
        self.by_position
            .entry(position)
            .or_default()
            .push(LongScan {
                before: before.to_vec(),
                valid: Slots::from_slice(valid),
                found,
            });
        self.count += 1;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.count
    }
}
