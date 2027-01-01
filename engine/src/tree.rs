//! Whole trees and their edits: Tree-sitter's `tree.c` and `ts_subtree_edit`.
//!
//! # Safety
//!
//! For every C function here: a tree was not deleted, no other thread uses it
//! while it is edited or deleted, and other pointers are valid as in C.

use crate::abi::*;
use crate::alloc_c::c_array;
use crate::arena::{Arena, SharedArena};
use crate::changed_ranges::{edit_range, included_range_differences, subtree_changed_ranges};
use crate::differences::add_visible_differences;
use crate::language::Lang;
use crate::length::Length;
use crate::node::ts_node_new;
use crate::sexp::print_dot_graph;
use crate::subtree::{Subtree, flag};
use std::ptr::{NonNull, null_mut};

impl TSTree {
    /// `ts_tree_new`. The tree takes over one reference to the root, which
    /// lies in the arena. The language is valid, see [`Lang`].
    #[must_use]
    pub(crate) fn new(
        root: Subtree,
        language: Lang,
        included_ranges: Vec<TSRange>,
        arena: SharedArena,
    ) -> Self {
        Self {
            root,
            language: language.as_ptr(),
            included_ranges,
            edits: Edits::default(),
            arena,
            is_from_start: true,
            is_exact: false,
        }
    }

    /// A tree for a caller, who gives it back to [`ts_tree_delete`].
    #[must_use]
    pub(crate) fn into_raw(self) -> *mut Self {
        Box::into_raw(Box::new(self))
    }

    #[inline]
    pub(crate) fn lang(&self) -> Lang {
        // SAFETY: whoever made the tree had a valid language.
        unsafe { Lang::new(self.language) }
    }

    /// `ts_tree_copy`.
    #[must_use]
    pub(crate) fn copy(&self) -> Self {
        self.root.retain(&mut self.arena.lock());
        Self {
            root: self.root,
            language: self.language,
            included_ranges: self.included_ranges.clone(),
            edits: self.edits.clone(),
            arena: self.arena.clone(),
            is_from_start: self.is_from_start,
            is_exact: self.is_exact,
        }
    }

    /// `ts_tree_edit`.
    pub(crate) fn edit(&mut self, edit: &TSInputEdit) {
        for range in &mut self.included_ranges {
            edit_range(range, edit);
        }
        self.edits
            .add(edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        subtree_edit(&mut self.root, edit, &mut self.arena.lock());
    }

    /// `ts_tree_get_changed_ranges`. Both trees are of the same language.
    pub(crate) fn changed_ranges(&self, new: &Self) -> Vec<TSRange> {
        let differences = included_range_differences(&self.included_ranges, &new.included_ranges);
        let mut ranges = subtree_changed_ranges(self.root, new.root, self.lang(), &differences);
        if !new.is_exact {
            add_visible_differences(self.root, new.root, self.lang(), &mut ranges);
        }
        ranges
    }
}

impl Drop for TSTree {
    fn drop(&mut self) {
        // The last one takes all nodes with it.
        if !self.arena.is_last() {
            self.root.release(&mut self.arena.lock());
        }
    }
}

/// Parts of a text that edits made, in order. They neither overlap nor touch.
#[derive(Clone, Default)]
pub(crate) struct Edits(Vec<(u32, u32)>);

impl Edits {
    /// Above this, two neighbours count as one.
    const MAX: usize = 256;

    /// The text from `start` to `old_end` gave way to one that ends at
    /// `new_end`.
    fn add(&mut self, start: u32, old_end: u32, new_end: u32) {
        let old_end = old_end.max(start);
        let new_end = new_end.max(start);
        let moved = |at: u32| at.saturating_sub(old_end).saturating_add(new_end);
        let first = self.0.partition_point(|&(_, end)| end < start);
        let last = self.0.partition_point(|&(begin, _)| begin <= old_end);
        let mut all = (start, new_end);
        for &(begin, end) in self.0.get(first..last).unwrap_or_default() {
            all.0 = all.0.min(begin);
            if end > old_end {
                all.1 = all.1.max(moved(end));
            }
        }
        for (begin, end) in self.0.iter_mut().skip(last) {
            (*begin, *end) = (moved(*begin), moved(*end));
        }
        self.0.splice(first..last.max(first), [all]);
        if self.0.len() > Self::MAX {
            let place = first.min(Self::MAX - 1);
            if let Some(&(_, end)) = self.0.get(place + 1)
                && let Some(one) = self.0.get_mut(place)
            {
                one.1 = end;
                self.0.remove(place + 1);
            }
        }
    }

    /// Whether there is one behind `start`, and not behind `end`.
    #[inline]
    pub(crate) fn touch(&self, start: u32, end: u32) -> bool {
        let index = self.0.partition_point(|&(_, edit_end)| edit_end <= start);
        (self.0.get(index)).is_some_and(|&(edit_start, _)| edit_start <= end)
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// The edit as a node sees it: everything counts from the start of its
/// padding.
#[derive(Clone, Copy)]
struct Edit {
    start: Length,
    old_end: Length,
    new_end: Length,
}

/// `ts_subtree_edit`. The tree holds the reference in `root`, and nobody else
/// uses this place.
pub(crate) fn subtree_edit(root: &mut Subtree, edit: &TSInputEdit, arena: &mut Arena) {
    let length = |bytes, extent| Length { bytes, extent };
    let edit = Edit {
        start: length(edit.start_byte, edit.start_point),
        old_end: length(edit.old_end_byte, edit.old_end_point),
        new_end: length(edit.new_end_byte, edit.new_end_point),
    };
    let mut pending = vec![(NonNull::from(root), edit)];
    while let Some((mut place, mut edit)) = pending.pop() {
        // SAFETY: the place is `root` or a child of a node that belongs to
        // this tree alone. Each place is there only once.
        let tree = unsafe { place.as_mut() };
        let is_pure_insertion = edit.old_end.bytes == edit.start.bytes;
        let is_noop = is_pure_insertion && edit.new_end.bytes == edit.start.bytes;
        let parent_depends_on_column = tree.depends_on_column();
        let column_shifted = edit.new_end.extent.column != edit.old_end.extent.column;

        let (mut padding, mut size) = (tree.padding(), tree.size());
        let total_size = padding.plus(size);
        let end_byte = (total_size.bytes).wrapping_add(tree.lookahead_bytes());
        if edit.start.bytes > end_byte || is_noop && edit.start.bytes == end_byte {
            continue;
        }
        if edit.old_end.bytes <= padding.bytes {
            // All of it is before the node. Shift the node.
            padding = edit.new_end.plus(padding.minus(edit.old_end));
        } else if edit.start.bytes < padding.bytes {
            // It begins before the node and ends inside. Cut the node.
            size = size.saturating_minus(edit.old_end.minus(padding));
            padding = edit.new_end;
        } else if edit.start.bytes < total_size.bytes
            || edit.start.bytes == total_size.bytes && is_pure_insertion
        {
            // It is inside the node.
            size = (edit.new_end.minus(padding)).plus(total_size.saturating_minus(edit.old_end));
        }

        *tree = tree.make_mut(arena);
        if tree.is_inline() {
            *tree = (tree.resized_inline(padding, size))
                .unwrap_or_else(|| tree.outlined(arena, padding, size));
        } else {
            // SAFETY: the node has no other user since `make_mut`.
            let header = unsafe { tree.header_mut() };
            (header.padding, header.size) = (padding, size);
        }
        // SAFETY: as above.
        *tree = unsafe { tree.with_flag(flag::HAS_CHANGES, true) };

        let mut child_right = Length::ZERO;
        // SAFETY: as above. Nobody reads the children while they are borrowed.
        for (index, child) in unsafe { tree.children_mut() }.iter_mut().enumerate() {
            let child_size = child.total_size();
            let child_left = child_right;
            child_right = child_left.plus(child_size);

            // It ends before the edit.
            if child_right.bytes.wrapping_add(child.lookahead_bytes()) < edit.start.bytes {
                continue;
            }
            // It begins behind the edit, and so do all that follow. Nodes that
            // depend on their column change up to the next line break.
            let is_behind = child_left.bytes > edit.old_end.bytes
                || child_left.bytes == edit.old_end.bytes && child_size.bytes > 0 && index > 0;
            if is_behind
                && (!parent_depends_on_column || child_left.extent.row > padding.extent.row)
                && (!child.depends_on_column()
                    || !column_shifted
                    || child_left.extent.row > edit.old_end.extent.row)
            {
                break;
            }
            let mut child_edit = Edit {
                start: edit.start.saturating_minus(child_left),
                old_end: edit.old_end.saturating_minus(child_left),
                new_end: edit.new_end.saturating_minus(child_left),
            };
            if child_right.bytes > edit.start.bytes
                || child_right.bytes == edit.start.bytes && is_pure_insertion
            {
                // The first child that touches the edit gets all new text. The
                // others only lose some.
                edit.new_end = edit.start;
            } else {
                // A child before the edit keeps its size.
                child_edit.old_end = child_edit.start;
                child_edit.new_end = child_edit.start;
            }
            pending.push((NonNull::from(child), child_edit));
        }
    }
}

/// `ts_tree_copy`. A copy that shares the nodes. An edit changes only one of
/// them.
///
/// # Safety
///
/// The tree is from this library and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_copy(tree: *const TSTree) -> *mut TSTree {
    // SAFETY: see above.
    unsafe { &*tree }.copy().into_raw()
}

/// `ts_tree_delete`. Free a tree. Null does nothing.
///
/// # Safety
///
/// The tree is null, or from this library and not deleted. Nobody uses it, its
/// nodes or its cursors afterwards.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_delete(tree: *mut TSTree) {
    if !tree.is_null() {
        // SAFETY: `TSTree::into_raw` made it.
        drop(unsafe { Box::from_raw(tree) });
    }
}

/// `ts_tree_root_node`. The root.
///
/// # Safety
///
/// The tree is from this library and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_root_node(tree: *const TSTree) -> TSNode {
    // SAFETY: see above.
    unsafe { ts_tree_root_node_with_offset(tree, 0, TSPoint::default()) }
}

/// `ts_tree_root_node_with_offset`. The root, moved behind some other text.
///
/// # Safety
///
/// The tree is from this library and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_root_node_with_offset(
    tree: *const TSTree,
    offset_bytes: u32,
    offset_extent: TSPoint,
) -> TSNode {
    // SAFETY: see above.
    let tree = unsafe { &*tree };
    let offset = Length {
        bytes: offset_bytes,
        extent: offset_extent,
    };
    ts_node_new(tree, &tree.root, offset.plus(tree.root.padding()), 0)
}

/// `ts_tree_language`. The language that the parser had.
///
/// # Safety
///
/// The tree is from this library and not deleted.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_language(tree: *const TSTree) -> *const TSLanguage {
    // SAFETY: see above.
    unsafe { (*tree).language }
}

/// `ts_tree_edit`. Move the nodes as the edit moves the text, and mark what it
/// touches.
///
/// # Safety
///
/// The tree is from this library and not deleted. Nobody else uses it or its
/// nodes meanwhile. The edit is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_edit(tree: *mut TSTree, edit: *const TSInputEdit) {
    // SAFETY: see above.
    unsafe { (*tree).edit(&*edit) };
}

/// `ts_tree_included_ranges`. The ranges of the text that the parser looked at.
/// The caller frees them.
///
/// # Safety
///
/// The tree is from this library and not deleted. The length can be written.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_included_ranges(
    tree: *const TSTree,
    length: *mut u32,
) -> *mut TSRange {
    // SAFETY: see above.
    unsafe {
        let ranges = &(*tree).included_ranges;
        length.write(ranges.len() as u32);
        c_array(ranges)
    }
}

/// `ts_tree_get_changed_ranges`. Where the structure of two trees differs. The
/// first one has the edits that lead to the text of the second one. The caller
/// frees the ranges. Null if there are none, as in C.
///
/// C does not see that two nodes of the same kind became one, or that a node
/// without text came or went. Here there is a range at that place too, unless
/// the second tree is from a parser with
/// [`set_exact_reuse`](crate::parser::TSParser::set_exact_reuse). So each visible node that
/// only one of the trees has lies at least next to a range. The only empty
/// range that can occur is the one for a text that became empty.
///
/// # Safety
///
/// The trees are from this library and not deleted. They have the same
/// language. The length can be written.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_get_changed_ranges(
    old_tree: *const TSTree,
    new_tree: *const TSTree,
    length: *mut u32,
) -> *mut TSRange {
    // SAFETY: see above.
    let (old, new) = unsafe { (&*old_tree, &*new_tree) };
    let ranges = old.changed_ranges(new);
    // SAFETY: see above.
    unsafe { length.write(ranges.len() as u32) };
    if ranges.is_empty() {
        null_mut()
    } else {
        c_array(&ranges)
    }
}

/// `ts_tree_print_dot_graph`. Write a graph of the tree. The file stays open.
///
/// # Safety
///
/// The tree is from this library and not deleted. The file is open for writing.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_print_dot_graph(tree: *const TSTree, file: Fd) {
    // SAFETY: see above.
    let tree = unsafe { &*tree };
    print_dot_graph(&tree.root, tree.lang(), file);
}

#[cfg(test)]
mod tests;
