//! Queries over a [`Tree`].

use super::{Node, Place, Shape, Tree};
use crate::abi::{TSNode, TSSymbol};
use crate::language::Lang;
use crate::length::Length;
use crate::query::{
    Passed, Passing, TSQuery, TSQueryCursor, ts_query_capture_name_for_id, ts_query_cursor_delete,
    ts_query_cursor_did_exceed_match_limit, ts_query_cursor_exec, ts_query_cursor_new,
    ts_query_cursor_set_byte_range, ts_query_cursor_set_match_limit,
    ts_query_cursor_set_max_start_depth, ts_query_delete, ts_query_new,
};
use crate::subtree::Subtree;
use std::ops::Range;
use std::ptr::NonNull;

/// The patterns of a query for one language.
pub struct Query(NonNull<TSQuery>);

// SAFETY: a query does not change once it is there, and its language is
// constant.
unsafe impl Send for Query {}
// SAFETY: as above.
unsafe impl Sync for Query {}

impl std::fmt::Debug for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Query")
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: nobody else has the query.
        unsafe { ts_query_delete(self.0.as_ptr()) }
    }
}

impl Query {
    /// Read patterns as Tree-sitter writes them. The error is the place of
    /// something that Tree-sitter refuses, or that it might never finish.
    pub fn new(language: Lang, text: &str) -> Result<Self, usize> {
        let (mut place, mut kind) = (0, 0);
        let length = u32::try_from(text.len()).map_err(|_| text.len())?;
        // SAFETY: the text has this length, and the language lives forever.
        let query = unsafe {
            ts_query_new(
                language.as_ptr(),
                text.as_ptr().cast(),
                length,
                &raw mut place,
                &raw mut kind,
            )
        };
        let query = Self(NonNull::new(query).ok_or(place as usize)?);
        // SAFETY: the query is valid.
        if unsafe { query.0.as_ref() }.has_endless_splits() {
            return Err(text.len());
        }
        Ok(query)
    }

    /// The name of a capture, without the `@`.
    #[must_use]
    pub fn capture_name(&self, index: u32) -> Option<&str> {
        let mut length = 0;
        // SAFETY: the query is valid, and so is its name for the length.
        let name = unsafe {
            let name = ts_query_capture_name_for_id(self.0.as_ptr(), index, &raw mut length);
            if name.is_null() {
                return None;
            }
            std::slice::from_raw_parts(name.cast(), length as usize)
        };
        std::str::from_utf8(name).ok()
    }
}

/// A cursor that goes away with this.
struct Cursor(*mut TSQueryCursor);

impl Drop for Cursor {
    fn drop(&mut self) {
        // SAFETY: nobody else has the cursor.
        unsafe { ts_query_cursor_delete(self.0) }
    }
}

/// Where a search looks.
#[derive(Clone, Debug)]
pub struct Limits<'a> {
    /// Only nodes that touch these bytes.
    pub range: Option<Range<u32>>,
    /// Only the first node and nothing below it can be the top of a match.
    pub only_root: bool,
    /// How many matches can be open at once.
    pub open_matches: u32,
    /// The kinds that some patterns pass over, by symbol, and how each pattern
    /// does that. Both can be empty.
    pub passed: (&'a [bool], &'a [Passing]),
}

impl Tree {
    /// Run a query on a node and all below it, as Tree-sitter does. The search
    /// is in the tree of the node, whichever tree this is called on. `found`
    /// gets the number of the pattern and each captured node with the number of
    /// its name. Returns whether these are all matches within the limits.
    pub fn search<'t>(
        &'t self,
        query: &Query,
        node: Node<'t>,
        limits: &Limits<'_>,
        mut found: impl FnMut(usize, &mut dyn Iterator<Item = (Node<'t>, u32)>),
    ) -> bool {
        // A place leads to a node of its own tree only.
        let tree = node.tree;
        let Length { bytes, extent } = node.start;
        let start = TSNode {
            context: [bytes, extent.row, extent.column, node.alias.into()],
            id: std::ptr::from_ref(node.place).cast(),
            tree: &raw const tree.tree,
        };
        let owner = Cursor(ts_query_cursor_new());
        // SAFETY: the query and the tree outlive the cursor, which nobody else
        // has.
        let cursor = unsafe {
            ts_query_cursor_set_match_limit(owner.0, limits.open_matches);
            if let Some(Range { start, end }) = limits.range {
                if start >= end {
                    return true;
                }
                ts_query_cursor_set_byte_range(owner.0, start, end);
            }
            if limits.only_root {
                ts_query_cursor_set_max_start_depth(owner.0, 0);
            }
            ts_query_cursor_exec(owner.0, query.0.as_ptr(), start);
            let Some(cursor) = owner.0.as_mut() else {
                return false;
            };
            let (kinds, patterns) = limits.passed;
            cursor.passed = Passed {
                kinds: kinds.to_vec(),
                patterns: patterns.to_vec(),
            };
            cursor
        };
        while let Some((pattern, captures)) = cursor.next_captures() {
            let mut nodes = captures.iter().map(|capture| {
                let [bytes, row, column, alias] = capture.node.context;
                // SAFETY: the id of a node in this tree leads to its slot.
                let place = unsafe { &*capture.node.id.cast::<Subtree>() };
                let node = Node {
                    tree,
                    place,
                    start: Length::new(bytes, row, column),
                    alias: alias as TSSymbol,
                    field: 0,
                };
                (node, capture.index)
            });
            found(pattern.into(), &mut nodes);
        }
        // SAFETY: the cursor is still there.
        !unsafe { ts_query_cursor_did_exceed_match_limit(owner.0) }
    }

    /// The numbers that [`Self::node_at`] takes, for nodes that come more or
    /// less in the order of the text.
    #[must_use]
    pub fn numbers(&self, shape: Shape) -> Numbers<'_> {
        Numbers {
            order: self.order(shape),
            last: 0,
        }
    }
}

/// Finds the numbers of nodes. See [`Tree::numbers`].
#[derive(Clone)]
pub struct Numbers<'t> {
    order: &'t [Place],
    last: usize,
}

impl std::fmt::Debug for Numbers<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Numbers({} nodes)", self.order.len())
    }
}

impl Numbers<'_> {
    /// The number of a node, unless the shape leaves it out. This is fast for a
    /// node close to the last one.
    pub fn of(&mut self, node: Node<'_>) -> Option<usize> {
        let searched = Place::of(node).place;
        let is_same = |place: &Place| place.place == searched;
        if self.order.get(self.last).is_some_and(is_same) {
            return Some(self.last);
        }
        let start = node.start.bytes;
        let is_before =
            |index: usize| (self.order.get(index)).is_some_and(|place| place.start.bytes < start);
        // Look at places twice as far away each time, then between the two.
        let (mut low, mut high) = (self.last, self.last);
        let mut step = 1;
        while low > 0 && !is_before(low - 1) {
            low = low.saturating_sub(step);
            step *= 2;
        }
        step = 1;
        while is_before(high) {
            low = high + 1;
            high += step;
            step *= 2;
        }
        let high = high.min(self.order.len());
        let between = self.order.get(low..high).unwrap_or_default();
        let first = low + between.partition_point(|place| place.start.bytes < start);
        let index = (self.order.get(first..)?.iter())
            .take_while(|place| place.start.bytes == start)
            .position(is_same)?;
        self.last = first + index;
        Some(self.last)
    }
}
