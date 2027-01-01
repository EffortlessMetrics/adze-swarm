//! Tree nodes, as in Tree-sitter's `subtree.h`.
//!
//! A [`Subtree`] is eight bytes. A small token lies in them entirely. Any other
//! node is a pointer to a [`Header`] in an [`Arena`], with the children right
//! behind it.

use crate::abi::*;
use crate::arena::Arena;
use crate::language::Lang;
use crate::length::Length;
use crate::stack::Entry;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// `TS_TREE_STATE_NONE`.
pub const STATE_NONE: TSStateId = u16::MAX;
/// `ERROR_COST_PER_RECOVERY`.
pub const ERROR_COST_PER_RECOVERY: u32 = 500;
/// `ERROR_COST_PER_MISSING_TREE`.
pub const ERROR_COST_PER_MISSING_TREE: u32 = 110;
/// `ERROR_COST_PER_SKIPPED_TREE`.
pub const ERROR_COST_PER_SKIPPED_TREE: u32 = 100;
/// `ERROR_COST_PER_SKIPPED_LINE`.
pub const ERROR_COST_PER_SKIPPED_LINE: u32 = 30;
/// `ERROR_COST_PER_SKIPPED_CHAR`.
pub const ERROR_COST_PER_SKIPPED_CHAR: u32 = 1;

/// Facts about a node, one bit each. An inline node has the first seven, in
/// bits 1 to 7 of its word.
pub mod flag {
    /// It has a place in the tree that callers see.
    pub const VISIBLE: u16 = 1 << 1;
    /// It has a name in the grammar.
    pub const NAMED: u16 = 1 << 2;
    /// It can be anywhere, such as a comment.
    pub const EXTRA: u16 = 1 << 3;
    /// An edit touched it.
    pub const HAS_CHANGES: u16 = 1 << 4;
    /// Recovery put it in, and it has no text.
    pub const MISSING: u16 = 1 << 5;
    /// It was read as the word token first.
    pub const KEYWORD: u16 = 1 << 6;
    /// The lexer asked for the column.
    pub const DEPENDS_ON_COLUMN: u16 = 1 << 7;
    /// Its left edge depends on more than its first token.
    pub const FRAGILE_LEFT: u16 = 1 << 8;
    /// Its right edge depends on more than the token behind it.
    pub const FRAGILE_RIGHT: u16 = 1 << 9;
    /// The external scanner read it, or a token in it.
    pub const EXTERNAL_TOKENS: u16 = 1 << 10;
    /// The state of the external scanner is another one behind it.
    pub const SCANNER_STATE_CHANGE: u16 = 1 << 11;
    /// This node, or one below it, is a repetition whose left side is deeper
    /// than its right side by two or more.
    pub const UNBALANCED: u16 = 1 << 12;
    /// The children are others than those that the facts are about.
    pub const STALE: u16 = 1 << 13;
    /// A part of a repetition that is fragile for no other reason. Its parse
    /// state is there, which C does not keep.
    pub const LIST: u16 = 1 << 14;
    /// The parser shifted its first token while there were other versions, so
    /// what is fragile in it depends on the text before it.
    pub const RIVAL: u16 = 1 << 15;
}
use flag::*;

const INLINE: u64 = 1;
const INLINE_FLAGS: u64 = 0xfe;

/// A node. As in Tree-sitter, bit 0 tells a token that lies in these eight
/// bytes from a pointer. Zero is no node.
///
/// | Bits | Inline token |
/// | --- | --- |
/// | 0 | 1 |
/// | 1 to 7 | the first seven of [`flag`] |
/// | 8 to 15 | symbol |
/// | 16 to 31 | parse state |
/// | 32 to 39 | columns before it |
/// | 40 to 43 | rows before it |
/// | 44 to 47 | bytes that the lexer looked at behind it |
/// | 48 to 55 | bytes before it |
/// | 56 to 63 | its own bytes |
///
/// # Validity
///
/// Whoever holds a `Subtree` holds a reference to its node or knows that
/// someone else does, so the node stays alive. All safe methods rely on that.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Subtree(u64);

/// What a node with children or a large token has. `children` more words
/// follow.
#[repr(C)]
pub struct Header {
    /// References. Only used under the lock of the arena, so a plain load and a
    /// plain store are enough to change it. It is an atomic number because
    /// other threads can borrow the header at the same time.
    ref_count: AtomicU32,
    /// Number of children. They follow the header.
    pub child_count: u32,
    /// White space before the node.
    pub padding: Length,
    /// The node itself.
    pub size: Length,
    /// Bytes behind the node that a token in it depends on.
    pub lookahead_bytes: u32,
    /// Cost of all mistakes inside.
    pub error_cost: u32,
    /// The symbol.
    pub symbol: TSSymbol,
    /// The state before the node, or [`STATE_NONE`].
    pub parse_state: TSStateId,
    /// See [`flag`].
    pub flags: u16,
    /// The production, for the names of the children.
    pub production_id: u16,
    /// What only some nodes have.
    pub detail: Detail,
}

/// The part of a [`Header`] that depends on the kind of node.
#[repr(C)]
#[derive(Clone, Copy)]
pub union Detail {
    /// With children.
    pub parent: Parent,
    /// Without children, from the external scanner.
    pub scanner: ScannerState,
    /// Without children, an error: the character that does not fit.
    pub lookahead_char: i32,
}

/// Facts about the children.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Parent {
    /// Visible children, also those inside hidden ones.
    pub visible_child_count: u32,
    /// Named children among them.
    pub named_child_count: u32,
    /// All visible nodes below.
    pub visible_descendant_count: u32,
    /// Sum of all dynamic precedences below.
    pub dynamic_precedence: i32,
    /// Depth of the repetition, for balancing.
    pub repeat_depth: u32,
    /// Symbol of the first token.
    pub first_leaf_symbol: TSSymbol,
    /// State before the first token.
    pub first_leaf_state: TSStateId,
}

/// What the external scanner remembers after a token.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScannerState {
    /// Up to 16 bytes, or a pointer to a block of the arena.
    data: [u64; 2],
    /// Length in bytes.
    pub length: u32,
}

const SHORT_STATE: usize = 16;
/// Words of a [`Header`].
pub const HEADER_WORDS: usize = size_of::<Header>() / size_of::<u64>();
const _: () = assert!(HEADER_WORDS == 9 && align_of::<Header>() == 8);

impl ScannerState {
    /// Keep a copy of the bytes.
    pub fn new(arena: &mut Arena, bytes: &[u8]) -> Self {
        let mut data = [0u64; 2];
        let target = if bytes.len() <= SHORT_STATE {
            data.as_mut_ptr()
        } else {
            let block = arena.alloc(bytes.len().div_ceil(8));
            data[0] = block as u64;
            block
        };
        // SAFETY: the target has room for the bytes and is not part of them.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast::<u8>(), bytes.len());
        }
        Self {
            data,
            length: bytes.len() as u32,
        }
    }

    /// The bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        let length = self.length as usize;
        let start = if length <= SHORT_STATE {
            self.data.as_ptr().cast::<u8>()
        } else {
            self.data[0] as *const u8
        };
        // SAFETY: `new` put `length` bytes there.
        unsafe { std::slice::from_raw_parts(start, length) }
    }

    /// See [`Subtree::repeat_depth`].
    #[cold]
    fn repeat_depth(&self) -> u32 {
        let mut depth = [0; 4];
        if let 17..=24 = self.length {
            for (target, byte) in depth.iter_mut().zip(&self.bytes()[16..]) {
                *target = *byte;
            }
        }
        u32::from_ne_bytes(depth)
    }

    /// # Safety
    ///
    /// Nobody uses this state or a plain copy of it any more.
    pub unsafe fn free(self, arena: &mut Arena) {
        let length = self.length as usize;
        if length > SHORT_STATE {
            // SAFETY: `new` made a block of this size.
            unsafe { arena.free(self.data[0] as *mut u64, length.div_ceil(8)) };
        }
    }
}

/// What a reduction gives a new node.
#[derive(Clone, Copy)]
pub(crate) struct Rule {
    pub(crate) symbol: TSSymbol,
    /// Whether the symbol is visible and named.
    pub(crate) flags: u16,
    pub(crate) production_id: u16,
}

/// What a new token is, for [`Subtree::new_leaf`].
#[derive(Clone, Copy)]
pub struct Leaf {
    /// The symbol.
    pub symbol: TSSymbol,
    /// White space before it.
    pub padding: Length,
    /// Its own text.
    pub size: Length,
    /// Bytes that the lexer looked at behind it.
    pub lookahead_bytes: u32,
    /// The state that read it.
    pub parse_state: TSStateId,
    /// Any of [`KEYWORD`], [`DEPENDS_ON_COLUMN`], [`MISSING`] and
    /// [`EXTERNAL_TOKENS`].
    pub flags: u16,
}

impl Subtree {
    /// No node.
    pub const NULL: Self = Self(0);

    /// Whether this is no node.
    #[inline]
    #[must_use]
    pub const fn is_null(self) -> bool {
        self.0 == 0
    }

    /// Whether the token lies in these eight bytes.
    #[inline]
    #[must_use]
    pub const fn is_inline(self) -> bool {
        self.0 & INLINE != 0
    }

    /// The header of a node that is not inline.
    #[inline]
    #[must_use]
    pub fn header<'a>(self) -> &'a Header {
        debug_assert!(!self.is_inline() && !self.is_null());
        // SAFETY: the word is a pointer to a node, which is alive, see
        // `Subtree`.
        unsafe { &*(self.0 as *const Header) }
    }

    /// The header, to change it.
    ///
    /// # Safety
    ///
    /// The node is not inline. The caller has the lock of the arena and the
    /// only reference to the node, and no other borrow of the header.
    #[inline]
    #[must_use]
    pub unsafe fn header_mut<'a>(self) -> &'a mut Header {
        debug_assert!(!self.is_inline() && !self.is_null());
        // SAFETY: see above.
        unsafe { &mut *(self.0 as *mut Header) }
    }

    /// # Safety
    ///
    /// The pointer leads to a header with its children, in an arena.
    #[inline]
    #[must_use]
    pub unsafe fn from_header(header: *mut Header) -> Self {
        Self(header as u64)
    }

    #[inline]
    const fn inline_flags(self) -> u16 {
        (self.0 & INLINE_FLAGS) as u16
    }

    /// All facts about the node.
    #[inline]
    #[must_use]
    pub fn flags(self) -> u16 {
        if self.is_inline() {
            self.inline_flags()
        } else {
            self.header().flags
        }
    }

    #[inline]
    fn has(self, flag: u16) -> bool {
        self.flags() & flag != 0
    }

    /// `ts_subtree_symbol`.
    #[inline]
    #[must_use]
    pub fn symbol(self) -> TSSymbol {
        if self.is_inline() {
            u16::from((self.0 >> 8) as u8)
        } else {
            self.header().symbol
        }
    }

    /// `ts_subtree_parse_state`.
    #[inline]
    #[must_use]
    pub fn parse_state(self) -> TSStateId {
        if self.is_inline() {
            return (self.0 >> 16) as u16;
        }
        let header = self.header();
        if header.flags & LIST != 0 {
            STATE_NONE
        } else {
            header.parse_state
        }
    }

    /// The parse state before a node, also if it is a part of a repetition.
    #[inline]
    pub(crate) fn list_state(self) -> TSStateId {
        if self.is_inline() {
            self.parse_state()
        } else {
            self.header().parse_state
        }
    }

    /// Whether another tree, which begins at a byte of this one with its
    /// padding, looks the same as the nodes there. Parse states and the shape of
    /// repetitions do not count.
    pub(crate) fn contains_like(self, start: u32, other: Self) -> bool {
        let mut tree = self;
        let mut position = 0u32;
        loop {
            let is_place = position == start && tree.symbol() == other.symbol();
            if is_place && tree.total_bytes() == other.total_bytes() && tree.is_like(other) {
                return true;
            }
            let mut next = None;
            for &child in tree.children() {
                let end = position.wrapping_add(child.total_bytes());
                if start < end {
                    next = Some(child);
                    break;
                }
                position = end;
            }
            let Some(child) = next else { return false };
            tree = child;
        }
    }

    /// Whether two trees look the same. See [`Self::contains_like`].
    pub(crate) fn is_like(self, other: Self) -> bool {
        // What is left of both, last first, and how many nodes are above it.
        let (mut left, mut right) = (vec![(self, 0u32)], vec![(other, 0u32)]);
        let push = |stack: &mut Vec<(Self, u32)>, tree: Self, depth: u32| {
            stack.extend(tree.children().iter().rev().map(|&child| (child, depth)));
        };
        loop {
            let (Some(&(a, depth)), Some(&(b, other_depth))) = (left.last(), right.last()) else {
                return left.is_empty() && right.is_empty();
            };
            if a == b && depth == other_depth {
                left.pop();
                right.pop();
                continue;
            }
            let is_hidden = |tree: Self| !tree.is_visible() && tree.child_count() > 0;
            if is_hidden(a) || is_hidden(b) {
                // Here the production only matters for aliases and fields, and
                // the elements of repetitions have those.
                // The larger one may contain the other.
                let sizes = (a.total_bytes(), b.total_bytes());
                if is_hidden(a) && (!is_hidden(b) || sizes.0 >= sizes.1) {
                    left.pop();
                    push(&mut left, a, depth);
                }
                if is_hidden(b) && (!is_hidden(a) || sizes.1 >= sizes.0) {
                    right.pop();
                    push(&mut right, b, other_depth);
                }
                continue;
            }
            let facts = |tree: Self| {
                let flags = tree.flags() & (VISIBLE | NAMED | EXTRA | MISSING);
                let sizes = (tree.padding(), tree.size());
                (
                    tree.symbol(),
                    flags,
                    sizes,
                    tree.production_id(),
                    tree.error_cost(),
                )
            };
            if depth != other_depth || facts(a) != facts(b) {
                return false;
            }
            left.pop();
            right.pop();
            push(&mut left, a, depth + 1);
            push(&mut right, b, depth + 1);
        }
    }

    /// The same tree, but its first token has this parse state.
    pub(crate) fn with_leaf_state(mut self, state: TSStateId, arena: &mut Arena) -> Self {
        if self.leaf_parse_state() == state {
            return self;
        }
        let mut place = &raw mut self;
        // SAFETY: `make_mut` gives the only reference to each node on the way,
        // and a node that it copies keeps its children.
        unsafe {
            loop {
                let tree = (*place).make_mut(arena);
                *place = tree;
                if tree.is_inline() {
                    (*place).0 = tree.0 & !(0xffff << 16) | u64::from(state) << 16;
                    break;
                }
                let header = tree.header_mut();
                if header.child_count == 0 {
                    header.parse_state = state;
                    break;
                }
                header.detail.parent.first_leaf_state = state;
                place = &raw mut tree.children_mut()[0];
            }
        }
        self
    }

    /// Whether the parser shifted the first token while there were other
    /// versions. For a token alone it does not matter.
    #[inline]
    pub(crate) fn is_rival(self) -> bool {
        !self.is_inline() && self.header().flags & RIVAL != 0
    }

    /// Whether this is a part of a repetition that is fragile for no other
    /// reason.
    #[inline]
    pub(crate) fn is_list(self) -> bool {
        !self.is_inline() && self.header().flags & LIST != 0
    }

    /// `ts_subtree_padding`.
    #[inline]
    #[must_use]
    pub fn padding(self) -> Length {
        if self.is_inline() {
            Length::new(
                u32::from((self.0 >> 48) as u8),
                (self.0 >> 40) as u32 & 0xf,
                u32::from((self.0 >> 32) as u8),
            )
        } else {
            self.header().padding
        }
    }

    /// `ts_subtree_size`.
    #[inline]
    #[must_use]
    pub fn size(self) -> Length {
        if self.is_inline() {
            let bytes = (self.0 >> 56) as u32;
            Length::new(bytes, 0, bytes)
        } else {
            self.header().size
        }
    }

    /// `ts_subtree_total_size`: the node with the white space before it.
    #[inline]
    #[must_use]
    pub fn total_size(self) -> Length {
        self.padding().plus(self.size())
    }

    /// `ts_subtree_total_bytes`.
    #[inline]
    #[must_use]
    pub fn total_bytes(self) -> u32 {
        if self.is_inline() {
            u32::from((self.0 >> 48) as u8) + (self.0 >> 56) as u32
        } else {
            let header = self.header();
            header.padding.bytes.wrapping_add(header.size.bytes)
        }
    }

    /// `ts_subtree_lookahead_bytes`.
    #[inline]
    #[must_use]
    pub fn lookahead_bytes(self) -> u32 {
        if self.is_inline() {
            (self.0 >> 44) as u32 & 0xf
        } else {
            self.header().lookahead_bytes
        }
    }

    /// `ts_subtree_child_count`.
    #[inline]
    #[must_use]
    pub fn child_count(self) -> u32 {
        if self.is_inline() {
            0
        } else {
            self.header().child_count
        }
    }

    /// `ts_subtree_children`. The slice lives as long as the node does.
    #[inline]
    #[must_use]
    pub fn children<'a>(self) -> &'a [Self] {
        if self.is_inline() {
            return &[];
        }
        let header = self.0 as *const Header;
        // SAFETY: the children follow the header of a live node.
        unsafe {
            let count = (*header).child_count as usize;
            std::slice::from_raw_parts(header.add(1).cast(), count)
        }
    }

    /// The children, to change them.
    ///
    /// # Safety
    ///
    /// As for [`Self::header_mut`].
    #[inline]
    #[must_use]
    pub unsafe fn children_mut<'a>(self) -> &'a mut [Self] {
        let count = self.child_count() as usize;
        if count == 0 {
            return &mut [];
        }
        let header = self.0 as *mut Header;
        // SAFETY: the children follow the header, and the caller has the only
        // reference to the node.
        unsafe { std::slice::from_raw_parts_mut(header.add(1).cast(), count) }
    }

    /// Facts about the children, if there are any.
    #[inline]
    #[must_use]
    pub fn parent<'a>(self) -> Option<&'a Parent> {
        if self.is_inline() {
            return None;
        }
        let header = self.header();
        if header.child_count == 0 {
            return None;
        }
        // SAFETY: a node with children has this part.
        Some(unsafe { &header.detail.parent })
    }

    /// `ts_subtree_visible`.
    #[inline]
    #[must_use]
    pub fn is_visible(self) -> bool {
        self.has(VISIBLE)
    }

    /// `ts_subtree_named`.
    #[inline]
    #[must_use]
    pub fn is_named(self) -> bool {
        self.has(NAMED)
    }

    /// `ts_subtree_extra`.
    #[inline]
    #[must_use]
    pub fn is_extra(self) -> bool {
        self.has(EXTRA)
    }

    /// `ts_subtree_has_changes`.
    #[inline]
    #[must_use]
    pub fn has_changes(self) -> bool {
        self.has(HAS_CHANGES)
    }

    /// `ts_subtree_missing`.
    #[inline]
    #[must_use]
    pub fn is_missing(self) -> bool {
        self.has(MISSING)
    }

    /// `ts_subtree_is_keyword`.
    #[inline]
    #[must_use]
    pub fn is_keyword(self) -> bool {
        self.has(KEYWORD)
    }

    /// `ts_subtree_depends_on_column`.
    #[inline]
    #[must_use]
    pub fn depends_on_column(self) -> bool {
        self.has(DEPENDS_ON_COLUMN)
    }

    /// `ts_subtree_fragile_left`.
    #[inline]
    #[must_use]
    pub fn is_fragile_left(self) -> bool {
        self.has(FRAGILE_LEFT)
    }

    /// `ts_subtree_fragile_right`.
    #[inline]
    #[must_use]
    pub fn is_fragile_right(self) -> bool {
        self.has(FRAGILE_RIGHT)
    }

    /// `ts_subtree_is_fragile`.
    #[inline]
    #[must_use]
    pub fn is_fragile(self) -> bool {
        self.has(FRAGILE_LEFT | FRAGILE_RIGHT)
    }

    /// `ts_subtree_has_external_tokens`.
    #[inline]
    #[must_use]
    pub fn has_external_tokens(self) -> bool {
        self.has(EXTERNAL_TOKENS)
    }

    /// `ts_subtree_has_external_scanner_state_change`.
    #[inline]
    #[must_use]
    pub fn has_scanner_state_change(self) -> bool {
        self.has(SCANNER_STATE_CHANGE)
    }

    /// `ts_subtree_is_error`.
    #[inline]
    #[must_use]
    pub fn is_error(self) -> bool {
        self.symbol() == SYM_ERROR
    }

    /// `ts_subtree_is_eof`.
    #[inline]
    #[must_use]
    pub fn is_eof(self) -> bool {
        self.symbol() == SYM_END
    }

    /// `ts_subtree_leaf_symbol`.
    #[inline]
    #[must_use]
    pub fn leaf_symbol(self) -> TSSymbol {
        self.parent()
            .map_or_else(|| self.symbol(), |parent| parent.first_leaf_symbol)
    }

    /// `ts_subtree_leaf_parse_state`.
    #[inline]
    #[must_use]
    pub fn leaf_parse_state(self) -> TSStateId {
        self.parent()
            .map_or_else(|| self.parse_state(), |parent| parent.first_leaf_state)
    }

    /// Symbol and parse state of the first token.
    #[inline]
    fn first_leaf(self) -> (TSSymbol, TSStateId) {
        if self.is_inline() {
            return ((self.0 >> 8) as u8 as TSSymbol, (self.0 >> 16) as TSStateId);
        }
        let header = self.header();
        if header.child_count == 0 {
            return (header.symbol, header.parse_state);
        }
        // SAFETY: a node with children has this part.
        let parent = unsafe { &header.detail.parent };
        (parent.first_leaf_symbol, parent.first_leaf_state)
    }

    /// `ts_subtree_repeat_depth`. C does not ask whether the node has children.
    /// In a token of the external scanner, bytes 16 to 19 of its state are in
    /// the same place, unless the state is longer than 24 bytes.
    #[inline]
    #[must_use]
    pub fn repeat_depth(self) -> u32 {
        match self.parent() {
            Some(parent) => parent.repeat_depth,
            None => self.scanner_state().map_or(0, ScannerState::repeat_depth),
        }
    }

    /// `ts_subtree_is_repetition`.
    #[inline]
    #[must_use]
    pub fn is_repetition(self) -> bool {
        !self.has(NAMED | VISIBLE) && self.child_count() > 0
    }

    /// `ts_subtree_visible_descendant_count`.
    #[inline]
    #[must_use]
    pub fn visible_descendant_count(self) -> u32 {
        self.parent()
            .map_or(0, |parent| parent.visible_descendant_count)
    }

    /// `ts_subtree_visible_child_count`.
    #[inline]
    #[must_use]
    pub fn visible_child_count(self) -> u32 {
        self.parent().map_or(0, |parent| parent.visible_child_count)
    }

    /// Named children, also those inside hidden ones.
    #[inline]
    #[must_use]
    pub fn named_child_count(self) -> u32 {
        self.parent().map_or(0, |parent| parent.named_child_count)
    }

    /// `ts_subtree_error_cost`.
    #[inline]
    #[must_use]
    pub fn error_cost(self) -> u32 {
        if self.is_missing() {
            ERROR_COST_PER_MISSING_TREE + ERROR_COST_PER_RECOVERY
        } else if self.is_inline() {
            0
        } else {
            self.header().error_cost
        }
    }

    /// What a stack adds up: error cost, number of visible nodes, and dynamic
    /// precedence.
    #[inline]
    pub(crate) fn sums(self) -> (u32, u32, i32) {
        if self.is_inline() {
            return (self.error_cost(), u32::from(self.is_visible()), 0);
        }
        let header = self.header();
        let own = u32::from(header.flags & VISIBLE != 0);
        if header.child_count == 0 {
            let count = own + u32::from(header.symbol == SYM_ERROR_REPEAT);
            return (self.error_cost(), count, 0);
        }
        // SAFETY: a node with children has this part.
        let parent = unsafe { &header.detail.parent };
        let count =
            own + parent.visible_descendant_count + u32::from(header.symbol == SYM_ERROR_REPEAT);
        (header.error_cost, count, parent.dynamic_precedence)
    }

    /// `ts_subtree_dynamic_precedence`.
    #[inline]
    #[must_use]
    pub fn dynamic_precedence(self) -> i32 {
        self.parent().map_or(0, |parent| parent.dynamic_precedence)
    }

    /// `ts_subtree_production_id`.
    #[inline]
    #[must_use]
    pub fn production_id(self) -> u16 {
        if self.child_count() > 0 {
            self.header().production_id
        } else {
            0
        }
    }

    /// The state of the external scanner, for a token that it read.
    #[inline]
    #[must_use]
    pub fn scanner_state<'a>(self) -> Option<&'a ScannerState> {
        if self.is_null() || self.is_inline() {
            return None;
        }
        let header = self.header();
        if header.child_count > 0 || header.flags & EXTERNAL_TOKENS == 0 {
            return None;
        }
        // SAFETY: a token of the external scanner has this part.
        Some(unsafe { &header.detail.scanner })
    }

    /// `ts_subtree_external_scanner_state_eq`.
    #[inline]
    #[must_use]
    pub fn scanner_state_eq(self, other: Self) -> bool {
        self == other || {
            let bytes = |tree: Self| tree.scanner_state().map_or(&[][..], ScannerState::bytes);
            is_same_state(bytes(self), bytes(other))
        }
    }

    /// `ts_subtree_last_external_token`.
    #[must_use]
    pub fn last_external_token(self) -> Self {
        if self.is_null() || !self.has_external_tokens() {
            return Self::NULL;
        }
        let mut tree = self;
        while let Some(child) =
            (tree.children().iter().rev()).find(|tree| tree.has_external_tokens())
        {
            tree = *child;
        }
        tree
    }

    /// Whether a token fits into eight bytes. Its symbol has to be below 256.
    #[inline]
    #[must_use]
    pub fn can_inline(padding: Length, size: Length, lookahead_bytes: u32) -> bool {
        padding.bytes < 255
            && padding.extent.row < 16
            && padding.extent.column < 255
            && size.bytes < 255
            && size.extent.row == 0
            && size.extent.column < 255
            && lookahead_bytes < 16
    }

    /// `ts_subtree_new_leaf`. The metadata of the symbol gives the flags for
    /// visible and named.
    #[inline]
    pub fn new_leaf(arena: &mut Arena, leaf: Leaf, metadata: TSSymbolMetadata) -> Self {
        let mut flags = leaf.flags;
        flags |= (VISIBLE * u16::from(metadata.visible)) | (NAMED * u16::from(metadata.named));
        flags |= EXTRA * u16::from(leaf.symbol == SYM_END);
        if leaf.symbol < 256
            && flags & (EXTERNAL_TOKENS | MISSING) == 0
            && Self::can_inline(leaf.padding, leaf.size, leaf.lookahead_bytes)
        {
            return Self::inline(flags, &leaf);
        }
        if flags & MISSING != 0 {
            flags |= FRAGILE_LEFT | FRAGILE_RIGHT;
        }
        Self::new_heap_leaf(arena, flags, &leaf)
    }

    #[inline]
    fn inline(flags: u16, leaf: &Leaf) -> Self {
        Self(
            INLINE
                | u64::from(flags) & INLINE_FLAGS
                | u64::from(leaf.symbol) << 8
                | u64::from(leaf.parse_state) << 16
                | u64::from(leaf.padding.extent.column) << 32
                | u64::from(leaf.padding.extent.row) << 40
                | u64::from(leaf.lookahead_bytes) << 44
                | u64::from(leaf.padding.bytes) << 48
                | u64::from(leaf.size.bytes) << 56,
        )
    }

    /// The word of an inline token with another lookahead, for
    /// [`Self::from_template`]. None if the token is not inline.
    pub(crate) fn template(self, lookahead_bytes: u32) -> Option<Self> {
        (self.is_inline() && lookahead_bytes < 16)
            .then(|| Self(self.0 & !(0xffff << 16 | 0xf << 44) | u64::from(lookahead_bytes) << 44))
    }

    /// This inline token, which begins at `start`, with a lookahead that goes
    /// to `end` at least. None if it cannot be inline.
    #[inline]
    pub(crate) fn looking_ahead_to(self, end: u32, start: u32) -> Option<Self> {
        let token_end = start.wrapping_add(self.total_size().bytes);
        let lookahead = u64::from(end.saturating_sub(token_end));
        let mine = self.0 >> 44 & 0xf;
        if lookahead <= mine {
            return Some(self);
        }
        (lookahead < 16).then_some(Self(self.0 ^ (mine ^ lookahead) << 44))
    }

    /// An inline token like another one.
    #[inline]
    pub(crate) fn from_template(template: Self, parse_state: TSStateId) -> Self {
        Self(template.0 | u64::from(parse_state) << 16)
    }

    fn new_heap_leaf(arena: &mut Arena, flags: u16, leaf: &Leaf) -> Self {
        let header = arena.alloc(HEADER_WORDS).cast::<Header>();
        // SAFETY: the block is large enough and nobody else has it.
        unsafe {
            header.write(Header {
                ref_count: AtomicU32::new(1),
                child_count: 0,
                padding: leaf.padding,
                size: leaf.size,
                lookahead_bytes: leaf.lookahead_bytes,
                error_cost: 0,
                symbol: leaf.symbol,
                parse_state: leaf.parse_state,
                flags,
                production_id: 0,
                detail: Detail {
                    parent: Parent::default(),
                },
            });
            Self::from_header(header)
        }
    }

    /// `ts_subtree_new_error`: text that is no token.
    pub fn new_error(
        arena: &mut Arena,
        lookahead_char: i32,
        padding: Length,
        size: Length,
        bytes_scanned: u32,
        parse_state: TSStateId,
    ) -> Self {
        let leaf = Leaf {
            symbol: SYM_ERROR,
            padding,
            size,
            lookahead_bytes: bytes_scanned,
            parse_state,
            flags: 0,
        };
        let flags = VISIBLE | NAMED | FRAGILE_LEFT | FRAGILE_RIGHT;
        let tree = Self::new_heap_leaf(arena, flags, &leaf);
        // SAFETY: the node is new and has no other user.
        unsafe { tree.header_mut() }.detail = Detail { lookahead_char };
        tree
    }

    /// `ts_subtree_new_node`: takes over one reference to each child. The
    /// caller changes `parse_state` and the precedence afterwards.
    pub fn new_node(
        arena: &mut Arena,
        symbol: TSSymbol,
        children: &[Self],
        production_id: u16,
        language: Lang,
    ) -> Self {
        let header = (arena.alloc(HEADER_WORDS + children.len())).cast::<Header>();
        let metadata = language.metadata(symbol);
        let is_error = symbol == SYM_ERROR || symbol == SYM_ERROR_REPEAT;
        let mut flags =
            (VISIBLE * u16::from(metadata.visible)) | (NAMED * u16::from(metadata.named));
        flags |= (FRAGILE_LEFT | FRAGILE_RIGHT) * u16::from(is_error);
        // SAFETY: the block has room for the header and the children, and
        // nobody else has it.
        unsafe {
            header.write(Header {
                ref_count: AtomicU32::new(1),
                child_count: children.len() as u32,
                padding: Length::ZERO,
                size: Length::ZERO,
                lookahead_bytes: 0,
                error_cost: 0,
                symbol,
                parse_state: 0,
                flags,
                production_id,
                detail: Detail {
                    parent: Parent::default(),
                },
            });
            let target = header.add(1).cast::<Self>();
            std::ptr::copy_nonoverlapping(children.as_ptr(), target, children.len());
            let tree = Self::from_header(header);
            tree.summarize_children(language);
            tree
        }
    }

    /// [`Self::new_node`] for children that lie on the stack, whose positions
    /// tell most of what the header needs. `start` is the position before the
    /// first child. `aliases` is null if no child has one.
    #[inline]
    pub(crate) fn new_node_on_stack(
        arena: &mut Arena,
        rule: Rule,
        entries: &[Entry],
        start: Length,
        aliases: *const TSSymbol,
        language: Lang,
    ) -> Self {
        if !aliases.is_null() {
            let alias = |index: usize, named: &mut u32| {
                // SAFETY: a sequence has a place for each child that is no
                // extra.
                let alias = unsafe { aliases.add(index).read() };
                if alias != 0 {
                    *named += u32::from(language.metadata(alias).named);
                }
                alias != 0
            };
            return Self::new_node_with(arena, rule, entries, start, language, alias);
        }
        match entries {
            [] => Self::new_node(arena, rule.symbol, &[], rule.production_id, language),
            [only] => Self::new_unit_node(arena, rule, only.tree, language),
            _ => {
                let alias = |_: usize, _: &mut u32| false;
                Self::new_node_with(arena, rule, entries, start, language, alias)
            }
        }
    }

    /// A node with one child, without an alias.
    #[inline(always)]
    fn new_unit_node(arena: &mut Arena, rule: Rule, child: Self, language: Lang) -> Self {
        // Those that are the same for the child and the node.
        const SHARED: u16 = SCANNER_STATE_CHANGE
            | EXTERNAL_TOKENS
            | UNBALANCED
            | DEPENDS_ON_COLUMN
            | FRAGILE_LEFT
            | FRAGILE_RIGHT;
        let block = arena.alloc(HEADER_WORDS + 1);
        let header;
        let child_flags;
        let mut error_cost = 0;
        if child.is_inline() {
            child_flags = child.inline_flags();
            let is_visible = u32::from(child_flags & VISIBLE != 0);
            header = Header {
                ref_count: AtomicU32::new(1),
                child_count: 1,
                padding: child.padding(),
                size: child.size(),
                lookahead_bytes: child.lookahead_bytes(),
                error_cost: 0,
                symbol: rule.symbol,
                parse_state: 0,
                flags: rule.flags | child_flags & SHARED,
                production_id: rule.production_id,
                detail: Detail {
                    parent: Parent {
                        visible_child_count: is_visible,
                        named_child_count: is_visible & u32::from(child_flags & NAMED != 0),
                        visible_descendant_count: is_visible,
                        dynamic_precedence: 0,
                        repeat_depth: 0,
                        first_leaf_symbol: (child.0 >> 8) as u8 as TSSymbol,
                        first_leaf_state: (child.0 >> 16) as TSStateId,
                    },
                },
            };
        } else {
            let below = child.header();
            child_flags = below.flags;
            error_cost = below.error_cost;
            let mut parent = if below.child_count > 0 {
                // SAFETY: a node with children has this part.
                unsafe { below.detail.parent }
            } else {
                Parent {
                    first_leaf_symbol: below.symbol,
                    first_leaf_state: below.parse_state,
                    ..Parent::default()
                }
            };
            parent.repeat_depth = 0;
            if child_flags & VISIBLE != 0 {
                parent.visible_descendant_count += 1;
                parent.visible_child_count = 1;
                parent.named_child_count = u32::from(child_flags & NAMED != 0);
            }
            header = Header {
                ref_count: AtomicU32::new(1),
                child_count: 1,
                padding: below.padding,
                size: below.size,
                lookahead_bytes: below.lookahead_bytes,
                error_cost: 0,
                symbol: rule.symbol,
                parse_state: 0,
                flags: rule.flags | child_flags & SHARED,
                production_id: rule.production_id,
                detail: Detail { parent },
            };
        }
        // SAFETY: the block has room for the header and one child, and nobody
        // else has it.
        unsafe {
            block.cast::<Header>().write(header);
            block.add(HEADER_WORDS).write(child.0);
            let tree = Self::from_header(block.cast());
            if error_cost != 0 || child_flags & MISSING != 0 {
                // Mistakes are rare. Count them in the ordinary way.
                tree.summarize_children(language);
            }
            tree
        }
    }

    /// `alias` tells whether a child that is no extra has an alias, and counts
    /// the named ones.
    #[inline(always)]
    fn new_node_with(
        arena: &mut Arena,
        rule: Rule,
        entries: &[Entry],
        start: Length,
        language: Lang,
        alias: impl Fn(usize, &mut u32) -> bool,
    ) -> Self {
        let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
            return Self::new_node(arena, rule.symbol, &[], rule.production_id, language);
        };
        let block = arena.alloc(HEADER_WORDS + entries.len());
        // SAFETY: the block has room for the header and all children.
        let mut target = unsafe { block.add(HEADER_WORDS) };
        let padding = first.tree.padding();
        let content_start = start.plus(padding);
        let (mut visible, mut named, mut descendants) = (0u32, 0u32, 0u32);
        let mut dynamic_precedence = 0i32;
        let mut child_flags = 0;
        let mut flags = 0;
        let mut error_cost = 0;
        let mut lookahead_end = 0;
        let mut structural_index = 0;
        let mut depends_on_column = first.tree.flags() & DEPENDS_ON_COLUMN;
        let mut row = content_start.extent.row;
        for entry in entries {
            let child = entry.tree;
            // SAFETY: see above.
            unsafe {
                target.write(child.0);
                target = target.add(1);
            }
            let mut is_alias = false;
            if !entry.is_extra {
                is_alias = child.symbol() != 0 && alias(structural_index, &mut named);
                structural_index += 1;
            }
            let lookahead_bytes;
            if child.is_inline() {
                flags = child.inline_flags();
                lookahead_bytes = (child.0 >> 44) as u32 & 0xf;
            } else {
                let header = child.header();
                flags = header.flags;
                lookahead_bytes = header.lookahead_bytes;
                error_cost |= header.error_cost;
                if header.child_count > 0 {
                    // SAFETY: a node with children has this part.
                    let below = unsafe { &header.detail.parent };
                    descendants += below.visible_descendant_count;
                    dynamic_precedence += below.dynamic_precedence;
                    if flags & VISIBLE == 0 && !is_alias {
                        visible += below.visible_child_count;
                        named += below.named_child_count;
                    }
                }
            }
            // An alias makes a node visible, and has counted whether it is
            // named.
            if is_alias {
                visible += 1;
                descendants += 1;
            } else {
                let is_visible = u32::from(flags & VISIBLE != 0);
                visible += is_visible;
                descendants += is_visible;
                named += is_visible & u32::from(flags & NAMED != 0);
            }
            // Here `row` is that of the end of the child before.
            if flags & DEPENDS_ON_COLUMN != 0 && row == content_start.extent.row {
                depends_on_column = DEPENDS_ON_COLUMN;
            }
            row = entry.end.extent.row;
            child_flags |= flags;
            lookahead_end = lookahead_end.max(entry.end.bytes.wrapping_add(lookahead_bytes));
        }
        // Here `flags` are those of the last child.
        let mut flags = rule.flags
            | depends_on_column
            | child_flags & (SCANNER_STATE_CHANGE | EXTERNAL_TOKENS | UNBALANCED)
            | flags & FRAGILE_RIGHT
            | first.tree.flags() & FRAGILE_LEFT;
        let mut repeat_depth = 0;
        if entries.len() >= 2
            && flags & (VISIBLE | NAMED) == 0
            && first.tree.symbol() == rule.symbol
        {
            let depths = (first.tree.repeat_depth(), last.tree.repeat_depth());
            repeat_depth = depths.0.max(depths.1).wrapping_add(1);
            if depths.0.saturating_sub(depths.1) >= 2 {
                flags |= UNBALANCED;
            }
        }
        let (first_leaf_symbol, first_leaf_state) = first.tree.first_leaf();
        // SAFETY: the block has room for the header, and nobody else has it.
        unsafe {
            block.cast::<Header>().write(Header {
                ref_count: AtomicU32::new(1),
                child_count: entries.len() as u32,
                padding,
                size: last.end.minus(content_start),
                lookahead_bytes: lookahead_end.wrapping_sub(last.end.bytes),
                error_cost: 0,
                symbol: rule.symbol,
                parse_state: 0,
                flags,
                production_id: rule.production_id,
                detail: Detail {
                    parent: Parent {
                        visible_child_count: visible,
                        named_child_count: named,
                        visible_descendant_count: descendants,
                        dynamic_precedence,
                        repeat_depth,
                        first_leaf_symbol,
                        first_leaf_state,
                    },
                },
            });
            let tree = Self::from_header(block.cast());
            if error_cost != 0 || child_flags & MISSING != 0 {
                // Mistakes are rare. Count them in the ordinary way.
                tree.summarize_children(language);
            }
            tree
        }
    }

    /// `ts_subtree_summarize_children`: set all that depends on the children.
    ///
    /// # Safety
    ///
    /// As for [`Self::header_mut`].
    pub unsafe fn summarize_children(self, language: Lang) {
        // SAFETY: the caller has the only reference. Nobody borrows a header
        // from a child of its own child, so the children are other nodes.
        let (header, children) = unsafe { (self.header_mut(), self.children()) };
        let mut parent = Parent::default();
        let mut flags = header.flags
            & !(EXTERNAL_TOKENS | DEPENDS_ON_COLUMN | SCANNER_STATE_CHANGE | UNBALANCED | STALE);
        let is_error = header.symbol == SYM_ERROR || header.symbol == SYM_ERROR_REPEAT;
        let aliases = language.alias_sequence(header.production_id);
        let (mut padding, mut size) = (Length::ZERO, Length::ZERO);
        let (mut error_cost, mut lookahead_end) = (0u32, 0u32);
        let mut structural_index = 0;
        for (index, &child) in children.iter().enumerate() {
            let child_flags = child.flags();
            if index == 0 || size.extent.row == 0 {
                flags |= child_flags & DEPENDS_ON_COLUMN;
            }
            flags |= child_flags & (SCANNER_STATE_CHANGE | EXTERNAL_TOKENS | UNBALANCED);
            if index == 0 {
                (padding, size) = (child.padding(), child.size());
            } else {
                size = size.plus(child.total_size());
            }
            let end =
                (padding.bytes.wrapping_add(size.bytes)).wrapping_add(child.lookahead_bytes());
            lookahead_end = lookahead_end.max(end);

            let symbol = child.symbol();
            let below = child.parent();
            let cost = child.error_cost();
            if symbol == SYM_ERROR_REPEAT {
                // The extent of this node counts below, so it must not count
                // twice.
                error_cost += cost - error_extent_cost(child.size());
            } else {
                error_cost += cost;
                if is_error && child_flags & EXTRA == 0 {
                    if child_flags & VISIBLE != 0 {
                        error_cost += ERROR_COST_PER_SKIPPED_TREE;
                    } else if let Some(below) = below {
                        error_cost += ERROR_COST_PER_SKIPPED_TREE * below.visible_child_count;
                    }
                }
            }
            if let Some(below) = below {
                parent.dynamic_precedence += below.dynamic_precedence;
                parent.visible_descendant_count += below.visible_descendant_count;
            }
            let alias = if child_flags & EXTRA == 0 && symbol != 0 && !aliases.is_null() {
                // SAFETY: a sequence has a place for each child that is no
                // extra.
                unsafe { aliases.add(structural_index).read() }
            } else {
                0
            };
            if alias != 0 {
                parent.visible_descendant_count += 1;
                parent.visible_child_count += 1;
                parent.named_child_count += u32::from(language.metadata(alias).named);
            } else if child_flags & VISIBLE != 0 {
                parent.visible_descendant_count += 1;
                parent.visible_child_count += 1;
                parent.named_child_count += u32::from(child_flags & NAMED != 0);
            } else if let Some(below) = below {
                parent.visible_child_count += below.visible_child_count;
                parent.named_child_count += below.named_child_count;
            }
            if symbol == SYM_ERROR {
                flags |= FRAGILE_LEFT | FRAGILE_RIGHT;
                header.parse_state = STATE_NONE;
            }
            structural_index += usize::from(child_flags & EXTRA == 0);
        }
        if is_error {
            error_cost += error_extent_cost(size);
        }
        if let (Some(&first), Some(&last)) = (children.first(), children.last()) {
            parent.first_leaf_symbol = first.leaf_symbol();
            parent.first_leaf_state = first.leaf_parse_state();
            flags |= first.flags() & FRAGILE_LEFT | last.flags() & FRAGILE_RIGHT;
            if children.len() >= 2
                && flags & (VISIBLE | NAMED) == 0
                && first.symbol() == header.symbol
            {
                let depths = (first.repeat_depth(), last.repeat_depth());
                parent.repeat_depth = depths.0.max(depths.1).wrapping_add(1);
                if depths.0.saturating_sub(depths.1) >= 2 {
                    flags |= UNBALANCED;
                }
            }
        }
        header.padding = padding;
        header.size = size;
        header.lookahead_bytes = lookahead_end
            .wrapping_sub(size.bytes)
            .wrapping_sub(padding.bytes);
        header.error_cost = error_cost;
        header.flags = flags;
        header.detail = Detail { parent };
    }

    /// The same node with these flags set or cleared.
    ///
    /// # Safety
    ///
    /// If the node is not inline, as for [`Self::header_mut`].
    #[must_use]
    pub unsafe fn with_flag(self, flag: u16, on: bool) -> Self {
        let set = |flags: u16| if on { flags | flag } else { flags & !flag };
        if self.is_inline() {
            debug_assert!(u64::from(flag) & !INLINE_FLAGS == 0);
            return Self(self.0 & !INLINE_FLAGS | u64::from(set(self.inline_flags())));
        }
        // SAFETY: see above.
        let header = unsafe { self.header_mut() };
        header.flags = set(header.flags);
        self
    }

    /// `ts_subtree_set_symbol`.
    ///
    /// # Safety
    ///
    /// As for [`Self::with_flag`]. An inline token gets a symbol below 256.
    #[must_use]
    pub unsafe fn with_symbol(self, symbol: TSSymbol, language: Lang) -> Self {
        let metadata = language.metadata(symbol);
        // SAFETY: see above.
        unsafe {
            let tree = self
                .with_flag(VISIBLE, metadata.visible)
                .with_flag(NAMED, metadata.named);
            if tree.is_inline() {
                debug_assert!(symbol < 256);
                return Self(tree.0 & !0xff00 | u64::from(symbol) << 8);
            }
            tree.header_mut().symbol = symbol;
            tree
        }
    }

    /// The same inline token with another size, or `None` if it does not fit.
    #[must_use]
    pub fn resized_inline(self, padding: Length, size: Length) -> Option<Self> {
        debug_assert!(self.is_inline());
        let leaf = Leaf {
            symbol: self.symbol(),
            padding,
            size,
            lookahead_bytes: self.lookahead_bytes(),
            parse_state: self.parse_state(),
            flags: self.inline_flags(),
        };
        Self::can_inline(padding, size, leaf.lookahead_bytes)
            .then(|| Self::inline(leaf.flags, &leaf))
    }

    /// Move an inline token to the arena, with another size.
    pub fn outlined(self, arena: &mut Arena, padding: Length, size: Length) -> Self {
        debug_assert!(self.is_inline());
        let leaf = Leaf {
            symbol: self.symbol(),
            padding,
            size,
            lookahead_bytes: self.lookahead_bytes(),
            parse_state: self.parse_state(),
            flags: 0,
        };
        Self::new_heap_leaf(arena, self.inline_flags(), &leaf)
    }

    /// `ts_subtree_retain`. The caller has the lock of the arena.
    #[inline]
    pub fn retain(self, _arena: &mut Arena) {
        if !self.is_inline() && !self.is_null() {
            let count = &self.header().ref_count;
            count.store(count.load(Relaxed) + 1, Relaxed);
        }
    }

    /// Give up one reference to a node that is not inline. Returns whether it
    /// was the last one. The caller has the lock of the arena.
    #[inline]
    fn drop_reference(self) -> bool {
        let count = &self.header().ref_count;
        let left = count.load(Relaxed) - 1;
        count.store(left, Relaxed);
        left == 0
    }

    /// Whether the node is not inline and has only one reference. The caller
    /// has the lock of the arena.
    #[inline]
    pub(crate) fn has_one_reference(self) -> bool {
        !self.is_inline() && self.header().ref_count.load(Relaxed) == 1
    }

    /// `ts_subtree_release`: give up one reference, and free what nobody uses
    /// any more.
    #[inline]
    pub fn release(self, arena: &mut Arena) {
        if !self.is_inline() && !self.is_null() && self.drop_reference() {
            self.free(arena);
        }
    }

    #[cold]
    fn free(self, arena: &mut Arena) {
        let mut pending = std::mem::take(&mut arena.pending);
        pending.push(self);
        while let Some(tree) = pending.pop() {
            for &child in tree.children() {
                if !child.is_inline() && child.drop_reference() {
                    pending.push(child);
                }
            }
            let words = HEADER_WORDS + tree.child_count() as usize;
            // SAFETY: nobody has a reference to this node any more, and it was
            // made with this size.
            unsafe {
                if let Some(state) = tree.scanner_state() {
                    state.free(arena);
                }
                arena.free(tree.0 as *mut u64, words);
            }
        }
        arena.pending = pending;
    }

    /// Free this node, but keep the references to its children.
    ///
    /// # Safety
    ///
    /// The node has children, the caller has the only reference, and the nodes
    /// below have other references.
    pub(crate) unsafe fn free_alone(self, arena: &mut Arena) {
        if !self.is_inline() {
            let words = HEADER_WORDS + self.child_count() as usize;
            // SAFETY: see above. Every node was made with this size.
            unsafe { arena.free(self.0 as *mut u64, words) };
        }
    }

    /// `ts_subtree_make_mut`: takes over a reference, and returns the only one
    /// to an equal node.
    pub fn make_mut(self, arena: &mut Arena) -> Self {
        if self.is_inline() || self.has_one_reference() {
            return self;
        }
        let words = HEADER_WORDS + self.child_count() as usize;
        let copy = arena.alloc(words);
        // SAFETY: the new block has the size of the node.
        let copy = unsafe {
            std::ptr::copy_nonoverlapping(self.0 as *const u64, copy, words);
            Self::from_header(copy.cast())
        };
        for child in copy.children() {
            child.retain(arena);
        }
        let state = (self.scanner_state()).map(|state| ScannerState::new(arena, state.bytes()));
        // SAFETY: the copy is new and has no other user.
        let header = unsafe { copy.header_mut() };
        header.ref_count = AtomicU32::new(1);
        if let Some(scanner) = state {
            header.detail = Detail { scanner };
        }
        self.release(arena);
        copy
    }
}

/// Whether two states of a scanner are equal. Most are empty, and comparing
/// those with `==` can be slow: the `memcmp` of some C libraries loads from the
/// address even then, and that of an empty slice is not mapped.
#[inline]
#[must_use]
pub fn is_same_state(first: &[u8], second: &[u8]) -> bool {
    first.len() == second.len() && (first.is_empty() || first == second)
}

/// `ts_subtree__error_extent_cost`.
#[must_use]
pub fn error_extent_cost(size: Length) -> u32 {
    ERROR_COST_PER_RECOVERY
        + ERROR_COST_PER_SKIPPED_CHAR * size.bytes
        + ERROR_COST_PER_SKIPPED_LINE * size.extent.row
}
