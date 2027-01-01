//! Where two trees differ: Tree-sitter's `get_changed_ranges.c`.

use crate::abi::*;
use crate::language::Lang;
use crate::length::Length;
use crate::subtree::{STATE_NONE, Subtree, flag};

const POINT_MAX: TSPoint = TSPoint {
    row: u32::MAX,
    column: u32::MAX,
};

fn range_start(range: &TSRange) -> Length {
    Length {
        bytes: range.start_byte,
        extent: range.start_point,
    }
}

fn range_end(range: &TSRange) -> Length {
    Length {
        bytes: range.end_byte,
        extent: range.end_point,
    }
}

/// `ts_range_array_add`.
fn add_range(ranges: &mut Vec<TSRange>, start: Length, end: Length) {
    if let Some(last) = ranges.last_mut()
        && start.bytes <= last.end_byte
    {
        last.end_byte = end.bytes;
        last.end_point = end.extent;
    } else if start.bytes < end.bytes {
        ranges.push(TSRange {
            start_point: start.extent,
            end_point: end.extent,
            start_byte: start.bytes,
            end_byte: end.bytes,
        });
    }
}

/// `ts_range_array_intersects`.
#[must_use]
pub(crate) fn ranges_intersect(
    ranges: &[TSRange],
    start_index: usize,
    start_byte: u32,
    end_byte: u32,
) -> bool {
    let ranges = ranges.get(start_index..).unwrap_or_default();
    let next = ranges.iter().find(|range| range.end_byte > start_byte);
    next.is_some_and(|range| range.start_byte < end_byte)
}

/// `ts_range_array_get_changed_ranges`: what is in one of the lists only.
#[must_use]
pub(crate) fn included_range_differences(old: &[TSRange], new: &[TSRange]) -> Vec<TSRange> {
    /// The next place where the ranges of a list begin or end.
    fn next_position(ranges: &[TSRange], is_inside: bool) -> Length {
        match ranges.first() {
            Some(range) if is_inside => range_end(range),
            Some(range) => range_start(range),
            None => Length::MAX,
        }
    }
    let mut differences = Vec::new();
    let (mut old, mut new) = (old, new);
    let (mut in_old, mut in_new) = (false, false);
    let mut position = Length::ZERO;
    while !old.is_empty() || !new.is_empty() {
        let next_old = next_position(old, in_old);
        let next_new = next_position(new, in_new);
        let next = if next_old.bytes < next_new.bytes {
            next_old
        } else {
            next_new
        };
        if in_old != in_new {
            add_range(&mut differences, position, next);
        }
        for (ranges, is_inside, end) in [
            (&mut old, &mut in_old, next_old),
            (&mut new, &mut in_new, next_new),
        ] {
            if end.bytes == next.bytes {
                if *is_inside {
                    *ranges = ranges.get(1..).unwrap_or_default();
                }
                *is_inside = !*is_inside;
            }
        }
        position = next;
    }
    differences
}

/// `ts_range_edit`, for a borrowed range.
pub(crate) fn edit_range(range: &mut TSRange, edit: &TSInputEdit) {
    let shifted = |place: Length| {
        let bytes = (edit.new_end_byte).wrapping_add(place.bytes - edit.old_end_byte);
        if bytes < edit.new_end_byte {
            return (u32::MAX, POINT_MAX);
        }
        let extent = place.extent.minus(edit.old_end_point);
        (bytes, edit.new_end_point.plus(extent))
    };
    if range.end_byte >= edit.old_end_byte {
        if range.end_byte != u32::MAX {
            (range.end_byte, range.end_point) = shifted(range_end(range));
        }
    } else if range.end_byte > edit.start_byte {
        (range.end_byte, range.end_point) = (edit.start_byte, edit.start_point);
    }
    if range.start_byte >= edit.old_end_byte {
        (range.start_byte, range.start_point) = shifted(range_start(range));
    } else if range.start_byte > edit.start_byte {
        (range.start_byte, range.start_point) = (edit.start_byte, edit.start_point);
    }
}

/// `ts_range_edit`.
///
/// # Safety
///
/// Both pointers are valid, and nobody else uses the range.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_range_edit(range: *mut TSRange, edit: *const TSInputEdit) {
    // SAFETY: see above.
    unsafe { edit_range(&mut *range, &*edit) };
}

/// A node on the way from the root. Its position is that of its padding.
#[derive(Clone, Copy)]
struct Entry {
    subtree: Subtree,
    position: Length,
    child_index: u32,
    structural_child_index: u32,
    /// The alias that its parent gives it.
    alias: TSSymbol,
    /// `iterator_tree_is_visible`.
    is_visible: bool,
    /// How many entries there are up to the last visible one, which can be this
    /// one. Zero if there is none.
    visible_size: u32,
}

/// `Iterator`: goes over the visible nodes of a tree and over the white space
/// before them.
struct Walk {
    stack: Vec<Entry>,
    language: Lang,
    visible_depth: u32,
    in_padding: bool,
    /// The last node before the current one with a token of the external
    /// scanner. C looks for the token itself, which is the last one in there.
    prev_external: Subtree,
}

/// `IteratorComparison`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Comparison {
    Differs,
    MayDiffer,
    Matches,
}

impl Walk {
    /// `iterator_new`.
    fn new(subtree: Subtree, language: Lang) -> Self {
        let mut walk = Self {
            stack: Vec::with_capacity(32),
            language,
            visible_depth: 1,
            in_padding: false,
            prev_external: Subtree::NULL,
        };
        walk.push(subtree, Length::ZERO, 0, 0);
        walk
    }

    /// Go to a child of the last entry. Returns whether it is visible.
    #[inline]
    fn push(
        &mut self,
        subtree: Subtree,
        position: Length,
        child_index: u32,
        structural_child_index: u32,
    ) -> bool {
        let (alias, visible_size) = self.stack.last().map_or((0, 0), |parent| {
            let production = parent.subtree.production_id();
            let alias = (self.language).alias_at(production, structural_child_index);
            (alias, parent.visible_size)
        });
        let is_visible = alias != 0 || subtree.is_visible();
        self.stack.push(Entry {
            subtree,
            position,
            child_index,
            structural_child_index,
            alias,
            is_visible,
            visible_size: if is_visible {
                self.stack.len() as u32 + 1
            } else {
                visible_size
            },
        });
        is_visible
    }

    /// `iterator_done`.
    fn is_done(&self) -> bool {
        self.stack.is_empty()
    }

    /// `iterator_start_position`.
    fn start(&self) -> Length {
        self.stack.last().map_or(Length::MAX, |entry| {
            if self.in_padding {
                entry.position
            } else {
                entry.position.plus(entry.subtree.padding())
            }
        })
    }

    /// `iterator_end_position`.
    fn end(&self) -> Length {
        self.stack.last().map_or(Length::MAX, |entry| {
            let start = entry.position.plus(entry.subtree.padding());
            if self.in_padding {
                start
            } else {
                start.plus(entry.subtree.size())
            }
        })
    }

    /// `iterator_get_visible_state`.
    fn seen(&self) -> Option<&Entry> {
        // In white space, the node that it lies in counts.
        self.seen_from(self.stack.len().checked_sub(self.in_padding.into())?)
    }

    /// The last visible one of so many entries.
    fn seen_from(&self, size: usize) -> Option<&Entry> {
        let last = self.stack.get(size.checked_sub(1)?)?;
        // C keeps the alias of an entry behind this one if it is the root. But
        // an entry with an alias is visible, so there is none.
        self.stack.get((last.visible_size as usize).checked_sub(1)?)
    }

    /// `iterator_ascend`.
    fn ascend(&mut self) {
        let Some(entry) = self.stack.pop() else {
            return;
        };
        if entry.is_visible && !self.in_padding {
            self.visible_depth = self.visible_depth.wrapping_sub(1);
        }
        if entry.child_index > 0 {
            self.in_padding = false;
        }
    }

    #[inline]
    fn pass(&mut self, subtree: Subtree) {
        if subtree.has_external_tokens() {
            self.prev_external = subtree;
        }
    }

    /// `iterator_descend`.
    fn descend(&mut self, goal_byte: u32) -> bool {
        if self.in_padding {
            return false;
        }
        'descend: while let Some(&entry) = self.stack.last() {
            let mut position = entry.position;
            let mut structural_child_index = 0;
            for (child_index, &child) in (0..).zip(entry.subtree.children()) {
                let left = position.plus(child.padding());
                let right = left.plus(child.size());
                if right.bytes > goal_byte {
                    if !self.push(child, position, child_index, structural_child_index) {
                        continue 'descend;
                    }
                    if left.bytes > goal_byte {
                        self.in_padding = true;
                    } else {
                        self.visible_depth += 1;
                    }
                    return true;
                }
                position = right;
                structural_child_index += u32::from(!child.is_extra());
                self.pass(child);
            }
            return false;
        }
        false
    }

    /// `iterator_advance`.
    fn advance(&mut self) {
        if self.in_padding {
            self.in_padding = false;
            if self.stack.last().is_some_and(|entry| entry.is_visible) {
                self.visible_depth += 1;
            } else {
                self.descend(0);
            }
            return;
        }
        while let Some(entry) = self.stack.pop() {
            if entry.is_visible {
                self.visible_depth = self.visible_depth.wrapping_sub(1);
            }
            let Some(parent) = self.stack.last().map(|entry| entry.subtree) else {
                return;
            };
            self.pass(entry.subtree);
            let child_index = entry.child_index + 1;
            let Some(&next) = parent.children().get(child_index as usize) else {
                continue;
            };
            let position = entry.position.plus(entry.subtree.total_size());
            let structural_child_index =
                entry.structural_child_index + u32::from(!entry.subtree.is_extra());
            if !self.push(next, position, child_index, structural_child_index) {
                self.descend(0);
            } else if next.padding().bytes > 0 {
                self.in_padding = true;
            } else {
                self.visible_depth += 1;
            }
            return;
        }
    }

    /// The current entry and the hidden ones that begin with it, from the
    /// outside. Each comes with the number of entries up to it.
    fn starts(&self) -> impl Iterator<Item = (usize, &Entry)> {
        let size = self.stack.len();
        let mut first = size.saturating_sub(1);
        while let Some([outer, inner]) = first
            .checked_sub(1)
            .and_then(|at| self.stack.get(at..=first))
            && inner.child_index == 0
            && !outer.is_visible
        {
            first -= 1;
        }
        (first + 1..).zip(self.stack.get(first..).unwrap_or_default())
    }
}

/// Go up to the outermost node that is the same one in both trees and begins
/// where both walks stand. Returns whether there is one.
///
/// C has nothing like this and looks at every visible child of a long list.
/// Both trees are the same inside that node, so the steps of C there would find
/// no change. The only thing around it that they look at is the next visible
/// node, and that one has to be alike.
fn go_to_shared_node(old: &mut Walk, new: &mut Walk) -> bool {
    if old.in_padding != new.in_padding || old.visible_depth != new.visible_depth {
        return false;
    }
    let around = |walk: &Walk, size: usize| {
        let seen = walk.seen_from(size - 1);
        seen.map(|entry| (entry.subtree.symbol(), entry.alias))
    };
    let shared = old.starts().find_map(|(old_size, entry)| {
        let is_same = |(_, other): &(usize, &Entry)| {
            other.subtree == entry.subtree
                && other.position == entry.position
                && other.alias == entry.alias
        };
        let (new_size, _) = new.starts().find(is_same)?;
        // One of them can stand at the node itself, if it came back up from
        // inside to reach the depth of the other.
        let is_alike = old.stack.len() - old_size == new.stack.len() - new_size;
        (is_alike && around(old, old_size) == around(new, new_size)).then_some((old_size, new_size))
    });
    let Some((old_size, new_size)) = shared else {
        return false;
    };
    for (walk, size) in [(old, old_size), (new, new_size)] {
        // The depth counts the current node, if that is visible and its white
        // space is done.
        let is_current = size == walk.stack.len();
        if walk.in_padding && is_current {
            walk.visible_depth += 1;
        } else if !walk.in_padding
            && !is_current
            && walk.stack.last().is_some_and(|entry| entry.is_visible)
        {
            walk.visible_depth = walk.visible_depth.wrapping_sub(1);
        }
        walk.in_padding = false;
        walk.stack.truncate(size);
    }
    true
}

/// `iterator_compare`.
fn compare(old_walk: &Walk, new_walk: &Walk) -> Comparison {
    let (old, new) = match (old_walk.seen(), new_walk.seen()) {
        (Some(old), Some(new)) => (old, new),
        (None, None) => return Comparison::Matches,
        _ => return Comparison::Differs,
    };
    let (old_tree, new_tree) = (old.subtree, new.subtree);
    let symbol = old_tree.symbol();
    if old.alias != new.alias || symbol != new_tree.symbol() {
        return Comparison::Differs;
    }
    let (old_state, new_state) = (old_tree.parse_state(), new_tree.parse_state());
    let has_external_tokens = old_tree.has_external_tokens();
    let old_cost = old_tree.error_cost();
    let may_differ = old.position.bytes != new.position.bytes
        || symbol == SYM_ERROR
        || old_tree.size().bytes != new_tree.size().bytes
        || old_state == STATE_NONE
        || new_state == STATE_NONE
        || (old_state == 0) != (new_state == 0)
        || old_cost != new_tree.error_cost()
        // Recovery from a mistake can look at text far away.
        || old_cost > 0 && old_tree != new_tree
        || has_external_tokens != new_tree.has_external_tokens()
        || old_tree.flags() & flag::HAS_CHANGES != 0
        || has_external_tokens
            && !(old_walk.prev_external.last_external_token())
                .scanner_state_eq(new_walk.prev_external.last_external_token());
    if may_differ {
        Comparison::MayDiffer
    } else {
        Comparison::Matches
    }
}

/// `ts_subtree_get_changed_ranges`. The differences are those between the
/// included ranges of the trees.
#[must_use]
pub(crate) fn subtree_changed_ranges(
    old_tree: Subtree,
    new_tree: Subtree,
    language: Lang,
    mut differences: &[TSRange],
) -> Vec<TSRange> {
    fn earlier(left: Length, right: Length) -> Length {
        if left.bytes < right.bytes {
            left
        } else {
            right
        }
    }
    let mut changes = Vec::new();
    let mut old = Walk::new(old_tree, language);
    let mut new = Walk::new(new_tree, language);

    let (old_start, new_start) = (old.start(), new.start());
    // The next position is the same place, but its rows can differ.
    let (mut position, mut next_position) = (old_start, new_start);
    if old_start.bytes < new_start.bytes {
        add_range(&mut changes, old_start, new_start);
        position = new_start;
    } else if new_start.bytes < old_start.bytes {
        add_range(&mut changes, new_start, old_start);
        next_position = old_start;
    }

    while !old.is_done() && !new.is_done() {
        let is_shared = go_to_shared_node(&mut old, &mut new);
        let mut comparison = if is_shared {
            Comparison::Matches
        } else {
            compare(&old, &new)
        };
        if comparison == Comparison::Matches && !is_shared {
            // Text that only one of the parses saw can hide in equal nodes. And
            // equal nodes say nothing about the rest of them, behind a change
            // inside.
            let is_inside = |walk: &Walk| !walk.in_padding && walk.start().bytes < position.bytes;
            if ranges_intersect(differences, 0, position.bytes, old.end().bytes)
                || is_inside(&old)
                || is_inside(&new)
            {
                comparison = Comparison::MayDiffer;
            }
        }

        let is_changed;
        (is_changed, next_position) = match comparison {
            Comparison::Matches => (false, old.end()),
            Comparison::Differs => (true, earlier(old.end(), new.end())),
            Comparison::MayDiffer => {
                if old.descend(position.bytes) {
                    if new.descend(position.bytes) {
                        (false, next_position)
                    } else {
                        (true, old.end())
                    }
                } else if new.descend(position.bytes) {
                    (true, new.end())
                } else {
                    (false, earlier(old.end(), new.end()))
                }
            }
        };

        for walk in [&mut old, &mut new] {
            while !walk.is_done() && walk.end().bytes <= next_position.bytes {
                walk.advance();
            }
        }
        // Go on at the same depth. In C, a finished walk would hang here if its
        // root is hidden.
        while old.visible_depth > new.visible_depth && !old.is_done() {
            old.ascend();
        }
        while new.visible_depth > old.visible_depth && !new.is_done() {
            new.ascend();
        }

        if is_changed {
            add_range(&mut changes, position, next_position);
        }
        position = next_position;
        while let [first, rest @ ..] = differences
            && first.end_byte <= position.bytes
        {
            differences = rest;
        }
    }

    let (old_size, new_size) = (old_tree.total_size(), new_tree.total_size());
    if old_size.bytes < new_size.bytes {
        add_range(&mut changes, old_size, new_size);
    } else if new_size.bytes < old_size.bytes {
        add_range(&mut changes, new_size, old_size);
    }
    changes
}
