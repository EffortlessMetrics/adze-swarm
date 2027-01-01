//! Lengths and positions in bytes, rows and columns.

use crate::abi::TSPoint;

/// A size or position in the text. As a size it can be added to a position.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Length {
    /// Bytes.
    pub bytes: u32,
    /// Rows, and bytes in the last row.
    pub extent: TSPoint,
}

impl TSPoint {
    /// The point `other` behind this one.
    #[inline]
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        if other.row > 0 {
            Self {
                row: self.row.wrapping_add(other.row),
                column: other.column,
            }
        } else {
            Self {
                row: self.row,
                column: self.column.wrapping_add(other.column),
            }
        }
    }

    /// The way from `other` to this point.
    #[inline]
    #[must_use]
    pub fn minus(self, other: Self) -> Self {
        if self.row > other.row {
            Self {
                row: self.row - other.row,
                column: self.column,
            }
        } else {
            Self {
                row: 0,
                column: self.column.saturating_sub(other.column),
            }
        }
    }
}

impl Length {
    /// Nothing.
    pub const ZERO: Self = Self::new(0, 0, 0);
    /// A length that is not known.
    pub const UNDEFINED: Self = Self::new(0, 0, 1);
    /// Behind any text.
    pub const MAX: Self = Self::new(u32::MAX, u32::MAX, u32::MAX);

    /// A length from its parts.
    #[must_use]
    pub const fn new(bytes: u32, row: u32, column: u32) -> Self {
        Self {
            bytes,
            extent: TSPoint { row, column },
        }
    }

    /// Whether this is [`Self::UNDEFINED`].
    #[must_use]
    pub const fn is_undefined(self) -> bool {
        self.bytes == 0 && self.extent.column != 0
    }

    /// `length_add`.
    #[inline]
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.wrapping_add(other.bytes),
            extent: self.extent.plus(other.extent),
        }
    }

    /// `length_sub`.
    #[inline]
    #[must_use]
    pub fn minus(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_sub(other.bytes),
            extent: self.extent.minus(other.extent),
        }
    }

    /// `length_saturating_sub`.
    #[inline]
    #[must_use]
    pub fn saturating_minus(self, other: Self) -> Self {
        if self.bytes > other.bytes {
            self.minus(other)
        } else {
            Self::ZERO
        }
    }
}
