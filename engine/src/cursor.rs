//! Walks a tree and knows the way back: Tree-sitter's `tree_cursor.c`.
//!
//! # Safety
//!
//! For every C function here: a cursor comes from `ts_tree_cursor_new` or
//! `ts_tree_cursor_copy` and was not deleted. `ts_tree_cursor_delete` and the
//! functions that reset a cursor also take one that is all zeros. The tree of
//! the cursor is still alive and has not been edited since.

use crate::abi::*;
use crate::language::Lang;
use crate::language_api::field_name;
use crate::length::Length;
use crate::node::{null_node, ts_node_new};
use crate::subtree::{Subtree, flag};
use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::ffi::c_char;
use std::ptr::{NonNull, null, null_mut};

/// `TreeCursorStep`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeCursorStep {
    /// There was no way to go.
    None,
    /// To a hidden node, with visible ones below.
    Hidden,
    /// To a node that callers see.
    Visible,
}

/// `TreeCursorEntry`: a node on the way from the root to the current one.
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    /// The place of the node in the memory of the tree, which is its id.
    pub(crate) subtree: NonNull<Subtree>,
    pub(crate) position: Length,
    pub(crate) child_index: u32,
    pub(crate) structural_child_index: u32,
    pub(crate) descendant_index: u32,
}

impl Entry {
    #[inline]
    fn subtree(&self) -> Subtree {
        // SAFETY: the tree is alive, see `TreeCursor`.
        unsafe { self.subtree.read() }
    }
}

/// `TreeCursor`, what is in a [`TSTreeCursor`].
///
/// Whoever makes one vouches that the tree stays alive and is not edited while
/// the cursor is in use. All methods rely on that. A cursor has at least one
/// entry, except if it is all zeros, as a caller in C may hand it in.
#[repr(C)]
pub(crate) struct TreeCursor {
    tree: *const TSTree,
    /// `size` entries, with room for `capacity` of them.
    entries: *mut Entry,
    size: u32,
    capacity: u32,
    root_alias: TSSymbol,
    /// The rest of a [`TSTreeCursor`], so that all its bytes have a value.
    unused: u16,
}

const _: () = assert!(
    size_of::<TreeCursor>() <= size_of::<TSTreeCursor>()
        && align_of::<TreeCursor>() == align_of::<TSTreeCursor>()
);

/// Enough for most trees.
const FIRST_CAPACITY: u32 = 32;

/// `CursorChildIterator`. It works out the place of a child only when somebody
/// goes there.
struct Children<'a> {
    list: &'a [Subtree],
    /// Null if no child has an alias.
    aliases: *const TSSymbol,
    position: Length,
    child_index: u32,
    structural_child_index: u32,
    descendant_index: u32,
}

impl<'a> Children<'a> {
    /// The children of a node from the one in the entry on.
    #[inline]
    fn from(parent: Subtree, language: Lang, entry: &Entry) -> Self {
        Self {
            list: parent.children(),
            aliases: language.alias_sequence(parent.production_id()),
            position: entry.position,
            child_index: entry.child_index,
            structural_child_index: entry.structural_child_index,
            descendant_index: entry.descendant_index,
        }
    }

    #[inline]
    fn current(&self) -> Option<&'a Subtree> {
        self.list.get(self.child_index as usize)
    }

    #[inline]
    fn entry(&self, subtree: &'a Subtree) -> Entry {
        Entry {
            subtree: NonNull::from(subtree),
            position: self.position,
            child_index: self.child_index,
            structural_child_index: self.structural_child_index,
            descendant_index: self.descendant_index,
        }
    }

    #[inline]
    fn has_alias(&self) -> bool {
        // SAFETY: a sequence has a place for each child that is no extra.
        !self.aliases.is_null()
            && unsafe { *self.aliases.add(self.structural_child_index as usize) } != 0
    }

    /// Whether callers see this child, the current one.
    #[inline]
    fn is_visible(&self, child: Subtree) -> bool {
        let flags = child.flags();
        flags & flag::VISIBLE != 0 || flags & flag::EXTRA == 0 && self.has_alias()
    }

    /// What going to this child, the current one, amounts to.
    #[inline]
    fn step(&self, child: Subtree) -> TreeCursorStep {
        if self.is_visible(child) {
            TreeCursorStep::Visible
        } else if child.visible_child_count() > 0 {
            TreeCursorStep::Hidden
        } else {
            TreeCursorStep::None
        }
    }

    /// Go on behind this child, the current one.
    #[inline]
    fn advance(&mut self, child: Subtree) {
        self.descendant_index = (self.descendant_index)
            .wrapping_add(child.visible_descendant_count())
            .wrapping_add(self.is_visible(child).into());
        self.structural_child_index += u32::from(!child.is_extra());
        self.child_index += 1;
        if let Some(next) = self.current() {
            self.position = (self.position).plus(child.size()).plus(next.padding());
        }
    }

    /// Go back to the child before this one, the current one. The position can
    /// be [`Length::UNDEFINED`] then.
    #[inline]
    fn go_back(&mut self, child: Subtree) {
        self.position = backtrack(self.position, child.padding());
        self.child_index = self.child_index.wrapping_sub(1);
        if let Some(&previous) = self.current() {
            // C looks at `child` here. Then the index grows with each way
            // forth and back over an extra, until it is behind the aliases.
            self.structural_child_index -= u32::from(!previous.is_extra());
            self.descendant_index = (self.descendant_index)
                .wrapping_sub(previous.visible_descendant_count())
                .wrapping_sub(self.is_visible(previous).into());
            self.position = backtrack(self.position, previous.size());
        }
    }
}

/// `length_backtrack`: where something of this size begins that ends here.
#[inline]
fn backtrack(end: Length, size: Length) -> Length {
    if end.is_undefined() || size.extent.row != 0 {
        return Length::UNDEFINED;
    }
    Length::new(
        end.bytes.wrapping_sub(size.bytes),
        end.extent.row,
        end.extent.column.wrapping_sub(size.extent.column),
    )
}

/// What `ts_tree_cursor_current_status` tells about the current node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code, reason = "for queries")]
pub(crate) struct CursorStatus {
    /// The name of the node in its parent, or zero.
    pub(crate) field_id: TSFieldId,
    pub(crate) has_later_siblings: bool,
    pub(crate) has_later_named_siblings: bool,
    pub(crate) can_have_later_siblings_with_this_field: bool,
    /// How many supertypes were written.
    pub(crate) supertype_count: u32,
}

impl TreeCursor {
    /// `ts_tree_cursor_init` for a new cursor. The node is not null.
    #[inline]
    pub(crate) fn new(node: TSNode) -> Self {
        let mut cursor = Self::empty(null(), 0);
        cursor.reset(node);
        cursor
    }

    #[inline]
    const fn empty(tree: *const TSTree, root_alias: TSSymbol) -> Self {
        Self {
            tree,
            entries: null_mut(),
            size: 0,
            capacity: 0,
            root_alias,
            unused: 0,
        }
    }

    /// The cursor behind a pointer from C.
    ///
    /// # Safety
    ///
    /// See the module.
    #[inline]
    pub(crate) unsafe fn from_c<'a>(cursor: *const TSTreeCursor) -> &'a Self {
        // SAFETY: see above. The layout is checked above, too.
        unsafe { &*cursor.cast() }
    }

    /// The same, to change it.
    ///
    /// # Safety
    ///
    /// See the module.
    #[inline]
    pub(crate) unsafe fn from_c_mut<'a>(cursor: *mut TSTreeCursor) -> &'a mut Self {
        // SAFETY: as above.
        unsafe { &mut *cursor.cast() }
    }

    fn into_c(self) -> TSTreeCursor {
        let mut result = TSTreeCursor {
            tree: null(),
            id: null(),
            context: [0; 3],
        };
        // SAFETY: the target is large enough, and it takes over the entries.
        unsafe { (&raw mut result).cast::<Self>().write(self) };
        result
    }

    /// `ts_tree_cursor_init`. The node is not null.
    #[inline]
    pub(crate) fn reset(&mut self, node: TSNode) {
        let [bytes, row, column, alias] = node.context;
        self.tree = node.tree;
        self.root_alias = alias as TSSymbol;
        self.size = 0;
        if let Some(subtree) = NonNull::new(node.id.cast_mut().cast()) {
            self.push(Entry {
                subtree,
                position: Length::new(bytes, row, column),
                child_index: 0,
                structural_child_index: 0,
                descendant_index: 0,
            });
        }
    }

    /// `ts_tree_cursor_reset_to`.
    pub(crate) fn reset_to(&mut self, other: &Self) {
        self.tree = other.tree;
        self.root_alias = other.root_alias;
        self.size = 0;
        if self.capacity < other.size {
            self.grow_to(other.size);
        }
        if other.size > 0 {
            // SAFETY: there is room for so many, and they are not those of
            // this cursor.
            unsafe { (self.entries).copy_from_nonoverlapping(other.entries, other.size as usize) };
        }
        self.size = other.size;
    }

    #[inline]
    pub(crate) fn entries(&self) -> &[Entry] {
        if self.entries.is_null() {
            return &[];
        }
        // SAFETY: `push` wrote so many entries.
        unsafe { std::slice::from_raw_parts(self.entries, self.size as usize) }
    }

    #[inline]
    fn push(&mut self, entry: Entry) {
        if self.size == self.capacity {
            self.grow();
        }
        // SAFETY: there is room for one more.
        unsafe { self.entries.add(self.size as usize).write(entry) };
        self.size += 1;
    }

    fn layout(capacity: u32) -> Layout {
        // `grow_to` checks that this fits.
        Layout::array::<Entry>(capacity as usize).unwrap_or(Layout::new::<Entry>())
    }

    #[cold]
    fn grow(&mut self) {
        self.grow_to(self.capacity.saturating_mul(2).max(FIRST_CAPACITY));
    }

    /// Get a larger block, for so many entries.
    fn grow_to(&mut self, capacity: u32) {
        let layout = Self::layout(capacity);
        if capacity <= self.size || layout.size() / size_of::<Entry>() != capacity as usize {
            handle_alloc_error(layout);
        }
        // SAFETY: the new block is larger than the old one, which has room for
        // `capacity` entries.
        unsafe {
            let entries = alloc(layout).cast::<Entry>();
            if entries.is_null() {
                handle_alloc_error(layout);
            }
            if !self.entries.is_null() {
                self.entries
                    .copy_to_nonoverlapping(entries, self.size as usize);
                dealloc(self.entries.cast(), Self::layout(self.capacity));
            }
            self.entries = entries;
        }
        self.capacity = capacity;
    }

    #[inline]
    fn language(&self) -> Lang {
        // SAFETY: the tree is alive, see `TreeCursor`.
        unsafe { &*self.tree }.lang()
    }

    /// `ts_tree_cursor_is_entry_visible` for the last one of these entries.
    #[inline]
    fn is_last_visible(&self, entries: &[Entry]) -> bool {
        let [.., parent, entry] = entries else {
            return true;
        };
        let flags = entry.subtree().flags();
        flags & flag::VISIBLE != 0 || flags & flag::EXTRA == 0 && self.alias_in(parent, entry) != 0
    }

    /// The alias that the parent gives this node, even if it is an extra.
    #[inline]
    fn alias_in(&self, parent: &Entry, entry: &Entry) -> TSSymbol {
        let production = parent.subtree().production_id();
        if production == 0 {
            return 0;
        }
        (self.language()).alias_at(production, entry.structural_child_index)
    }

    /// `ts_tree_cursor_iterate_children`.
    #[inline]
    fn children<'a>(&self) -> Option<Children<'a>> {
        let entries = self.entries();
        let entry = entries.last()?;
        let parent = entry.subtree();
        if parent.child_count() == 0 {
            return None;
        }
        let first = Entry {
            child_index: 0,
            structural_child_index: 0,
            descendant_index: (entry.descendant_index)
                .wrapping_add(self.is_last_visible(entries).into()),
            ..*entry
        };
        Some(Children::from(parent, self.language(), &first))
    }

    /// `ts_tree_cursor_goto_first_child_internal`.
    #[inline]
    pub(crate) fn goto_first_child_internal(&mut self) -> TreeCursorStep {
        let Some(mut children) = self.children() else {
            return TreeCursorStep::None;
        };
        while let Some(child) = children.current() {
            let step = children.step(*child);
            if step != TreeCursorStep::None {
                self.push(children.entry(child));
                return step;
            }
            children.advance(*child);
        }
        TreeCursorStep::None
    }

    /// `ts_tree_cursor_goto_first_child`.
    #[inline]
    pub(crate) fn goto_first_child(&mut self) -> bool {
        loop {
            match self.goto_first_child_internal() {
                TreeCursorStep::Hidden => {}
                step => return step == TreeCursorStep::Visible,
            }
        }
    }

    /// `ts_tree_cursor_goto_last_child_internal`.
    fn goto_last_child_internal(&mut self) -> TreeCursorStep {
        let mut last = None;
        if let Some(mut children) = self.children() {
            while let Some(child) = children.current() {
                let step = children.step(*child);
                if step != TreeCursorStep::None {
                    last = Some((children.entry(child), step));
                }
                children.advance(*child);
            }
        }
        last.map_or(TreeCursorStep::None, |(entry, step)| {
            self.push(entry);
            step
        })
    }

    /// `ts_tree_cursor_goto_last_child`.
    fn goto_last_child(&mut self) -> bool {
        loop {
            match self.goto_last_child_internal() {
                TreeCursorStep::Hidden => {}
                step => return step == TreeCursorStep::Visible,
            }
        }
    }

    /// `ts_tree_cursor_goto_first_child_for_byte_and_point`.
    fn goto_first_child_for(&mut self, goal_byte: u32, goal_point: TSPoint) -> i64 {
        let initial_size = self.size;
        let mut visible_child_index = 0u32;
        'descend: while let Some(mut children) = self.children() {
            while let Some(child) = children.current() {
                let end = children.position.plus(child.size());
                let is_visible = children.is_visible(*child);
                let count = child.visible_child_count();
                if end.bytes > goal_byte && end.extent > goal_point {
                    if is_visible || count > 0 {
                        self.push(children.entry(child));
                        if is_visible {
                            return visible_child_index.into();
                        }
                        continue 'descend;
                    }
                } else {
                    visible_child_index += if is_visible { 1 } else { count };
                }
                children.advance(*child);
            }
            break;
        }
        self.size = initial_size;
        -1
    }

    /// `ts_tree_cursor_goto_sibling_internal`.
    #[inline]
    fn goto_sibling_internal<const BACK: bool>(&mut self) -> TreeCursorStep {
        let initial_size = self.size;
        let language = self.language();
        while let [.., parent, entry] = self.entries() {
            let mut children = Children::from(parent.subtree(), language, entry);
            self.size -= 1;
            let Some(&child) = children.current() else {
                break;
            };
            // A visible parent has no more siblings of the first node.
            if self.size + 1 < initial_size && children.is_visible(child) {
                break;
            }
            let go = |children: &mut Children<'_>, child| {
                if BACK {
                    children.go_back(child);
                } else {
                    children.advance(child);
                }
            };
            go(&mut children, child);
            while let Some(child) = children.current() {
                let step = children.step(*child);
                if step != TreeCursorStep::None {
                    self.push(children.entry(child));
                    return step;
                }
                go(&mut children, *child);
            }
        }
        self.size = initial_size;
        TreeCursorStep::None
    }

    /// `ts_tree_cursor_goto_next_sibling_internal`.
    #[inline]
    pub(crate) fn goto_next_sibling_internal(&mut self) -> TreeCursorStep {
        self.goto_sibling_internal::<false>()
    }

    /// `ts_tree_cursor_goto_next_sibling`.
    #[inline]
    pub(crate) fn goto_next_sibling(&mut self) -> bool {
        let step = self.goto_next_sibling_internal();
        if step == TreeCursorStep::Hidden {
            self.goto_first_child();
        }
        step != TreeCursorStep::None
    }

    /// `ts_tree_cursor_goto_previous_sibling_internal`.
    fn goto_previous_sibling_internal(&mut self) -> TreeCursorStep {
        let step = self.goto_sibling_internal::<true>();
        if step == TreeCursorStep::None {
            return step;
        }
        let [.., parent, entry] = self.entries() else {
            return step;
        };
        if !entry.position.is_undefined() {
            return step;
        }
        // A step back over a line break loses the column. Start again from the
        // parent.
        let mut position = parent.position;
        let children = parent.subtree().children();
        for [child, next] in children.array_windows().take(entry.child_index as usize) {
            position = position.plus(child.size()).plus(next.padding());
        }
        let last = self.size as usize - 1;
        // SAFETY: there is an entry at this index, see above.
        unsafe { (*self.entries.add(last)).position = position };
        step
    }

    /// `ts_tree_cursor_goto_previous_sibling`.
    fn goto_previous_sibling(&mut self) -> bool {
        let step = self.goto_previous_sibling_internal();
        if step == TreeCursorStep::Hidden {
            self.goto_last_child();
        }
        step != TreeCursorStep::None
    }

    /// `ts_tree_cursor_goto_parent`.
    #[inline]
    pub(crate) fn goto_parent(&mut self) -> bool {
        let size = (1..self.size).rev().find(|size| {
            let entries = self.entries().get(..*size as usize);
            entries.is_some_and(|entries| self.is_last_visible(entries))
        });
        if let Some(size) = size {
            self.size = size;
        }
        size.is_some()
    }

    /// `ts_tree_cursor_goto_descendant`.
    fn goto_descendant(&mut self, goal: u32) {
        // Go up to the lowest node that contains the goal.
        while let Some(entry) = self.entries().last() {
            let end = (entry.descendant_index)
                .wrapping_add(self.is_last_visible(self.entries()).into())
                .wrapping_add(entry.subtree().visible_descendant_count());
            if entry.descendant_index <= goal && goal < end {
                break;
            }
            if self.size <= 1 {
                return;
            }
            self.size -= 1;
        }
        // Go down to the goal.
        'descend: while let Some(mut children) = self.children() {
            if children.descendant_index > goal {
                return;
            }
            while let Some(child) = children.current() {
                let (entry, is_visible) = (children.entry(child), children.is_visible(*child));
                children.advance(*child);
                if children.descendant_index > goal {
                    self.push(entry);
                    if is_visible && entry.descendant_index == goal {
                        return;
                    }
                    continue 'descend;
                }
            }
            return;
        }
    }

    /// `ts_tree_cursor_current_subtree`.
    #[inline]
    #[allow(dead_code, reason = "for queries")]
    pub(crate) fn current_subtree(&self) -> Subtree {
        let entry = self.entries().last();
        entry.map_or(Subtree::NULL, Entry::subtree)
    }

    /// `ts_tree_cursor_current_node`.
    #[inline]
    pub(crate) fn current_node(&self) -> TSNode {
        let (entry, alias) = match self.entries() {
            [] => return null_node(),
            [entry] => (entry, self.root_alias),
            [.., parent, entry] => (entry, self.alias_in(parent, entry)),
        };
        let alias = if entry.subtree().is_extra() { 0 } else { alias };
        ts_node_new(self.tree, entry.subtree.as_ptr(), entry.position, alias)
    }

    /// `ts_tree_cursor_parent_node`.
    #[allow(dead_code, reason = "for queries")]
    pub(crate) fn parent_node(&self) -> TSNode {
        let mut entries = self.entries();
        while let [above @ .., _] = entries {
            entries = above;
            let (entry, alias) = match entries {
                [] => break,
                [entry] => (entry, 0),
                [.., parent, entry] => {
                    let alias = self.alias_in(parent, entry);
                    if alias == 0 && !entry.subtree().is_visible() {
                        continue;
                    }
                    (entry, alias)
                }
            };
            return ts_node_new(self.tree, entry.subtree.as_ptr(), entry.position, alias);
        }
        null_node()
    }

    /// `ts_tree_cursor_current_status`. It writes the supertypes of the node to
    /// the slice, as many as fit.
    #[allow(dead_code, reason = "for queries")]
    pub(crate) fn current_status(&self, supertypes: &mut [TSSymbol]) -> CursorStatus {
        let language = self.language();
        let mut status = CursorStatus::default();
        let mut supertypes = supertypes.iter_mut();
        let entries = self.entries();
        // The node and the hidden ones around it, because a field can belong to
        // a hidden node.
        for [parent, entry] in entries.array_windows().rev() {
            let parent = parent.subtree();
            let subtree = entry.subtree();
            let production = parent.production_id();
            let aliases = language.alias_sequence(production);
            let symbol_of = |tree: Subtree, index: u32| {
                if !aliases.is_null() && !tree.is_extra() {
                    // SAFETY: a sequence has a place for each child that is no
                    // extra.
                    let alias = unsafe { *aliases.add(index as usize) };
                    if alias != 0 {
                        return alias;
                    }
                }
                tree.symbol()
            };
            let symbol = symbol_of(subtree, entry.structural_child_index);
            let metadata = language.symbol_metadata(symbol);
            let is_current = entries.last().is_some_and(|last| std::ptr::eq(last, entry));
            if metadata.visible && !is_current {
                break;
            }
            if metadata.supertype
                && let Some(place) = supertypes.next()
            {
                *place = symbol;
                status.supertype_count += 1;
            }

            if !status.has_later_named_siblings {
                let mut index = entry.structural_child_index + u32::from(!subtree.is_extra());
                let later = parent.children().get(entry.child_index as usize + 1..);
                for &sibling in later.unwrap_or_default() {
                    let metadata = language.symbol_metadata(symbol_of(sibling, index));
                    let (is_seen, is_named) = if metadata.visible {
                        (true, metadata.named)
                    } else {
                        (
                            sibling.visible_child_count() > 0,
                            sibling.named_child_count() > 0,
                        )
                    };
                    status.has_later_siblings |= is_seen;
                    if is_seen && is_named {
                        status.has_later_named_siblings = true;
                        break;
                    }
                    index += u32::from(!sibling.is_extra());
                }
            }

            if !subtree.is_extra() {
                let map = language.field_map(production);
                let index = entry.structural_child_index;
                if status.field_id == 0 {
                    status.field_id = own_field(map, index);
                }
                if status.field_id != 0 {
                    status.can_have_later_siblings_with_this_field |= map.iter().any(|entry| {
                        entry.field_id == status.field_id && u32::from(entry.child_index) > index
                    });
                }
            }
        }
        status
    }

    /// `ts_tree_cursor_current_depth`.
    fn current_depth(&self) -> u32 {
        let entries = self.entries();
        (2..=entries.len())
            .filter(|size| {
                let entries = entries.get(..*size);
                entries.is_some_and(|entries| self.is_last_visible(entries))
            })
            .count() as u32
    }

    /// `ts_tree_cursor_current_field_id`.
    #[inline]
    fn current_field_id(&self) -> TSFieldId {
        let language = self.language();
        let mut entries = self.entries();
        let mut is_current = true;
        while let [above @ .., entry] = entries
            && let Some(parent) = above.last()
        {
            if !is_current && self.is_last_visible(entries) || entry.subtree().is_extra() {
                break;
            }
            let map = language.field_map(parent.subtree().production_id());
            let field = own_field(map, entry.structural_child_index);
            if field != 0 {
                return field;
            }
            is_current = false;
            entries = above;
        }
        0
    }
}

/// The field of this child itself, not of one below it. Zero if it has none.
#[inline]
pub(crate) fn own_field(map: &[TSFieldMapEntry], structural_index: u32) -> TSFieldId {
    map.iter()
        .find(|entry| !entry.inherited && u32::from(entry.child_index) == structural_index)
        .map_or(0, |entry| entry.field_id)
}

impl Drop for TreeCursor {
    fn drop(&mut self) {
        if !self.entries.is_null() {
            // SAFETY: `grow_to` made the block with this capacity.
            unsafe { dealloc(self.entries.cast(), Self::layout(self.capacity)) };
        }
    }
}

/// The cursor of a C function.
macro_rules! cursor {
    ($cursor:ident) => {
        // SAFETY: see above.
        unsafe { TreeCursor::from_c($cursor) }
    };
    (mut $cursor:ident) => {
        // SAFETY: see above.
        unsafe { TreeCursor::from_c_mut($cursor) }
    };
}

/// `ts_tree_cursor_new`. A cursor at a node, which is its root.
///
/// # Safety
///
/// The node is not null. Its tree lives as long as the cursor is in use.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_new(node: TSNode) -> TSTreeCursor {
    TreeCursor::new(node).into_c()
}

/// `ts_tree_cursor_delete`. Free the memory of a cursor. It can be reset or
/// deleted again.
///
/// # Safety
///
/// The cursor is valid or all zeros. Nobody else uses it.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_delete(cursor: *mut TSTreeCursor) {
    // C leaves a cursor behind that can be deleted or reset again.
    *cursor!(mut cursor) = TreeCursor::empty(null(), 0);
}

/// `ts_tree_cursor_reset`. Begin again at a node.
///
/// # Safety
///
/// The cursor is valid or all zeros, and nobody else uses it. The node is not
/// null, and its tree lives as long as the cursor is in use.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_reset(cursor: *mut TSTreeCursor, node: TSNode) {
    cursor!(mut cursor).reset(node);
}

/// `ts_tree_cursor_reset_to`. Go to the place of another cursor.
///
/// # Safety
///
/// The cursor is valid or all zeros, and nobody else uses it. The source is
/// valid, and its tree lives as long as the cursor is in use.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_reset_to(
    cursor: *mut TSTreeCursor,
    source: *const TSTreeCursor,
) {
    if !std::ptr::eq(cursor, source) {
        cursor!(mut cursor).reset_to(cursor!(source));
    }
}

/// `ts_tree_cursor_copy`. Another cursor at the same place. The caller deletes
/// it.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_copy(cursor: *const TSTreeCursor) -> TSTreeCursor {
    let mut copy = TreeCursor::empty(null(), 0);
    copy.reset_to(cursor!(cursor));
    copy.into_c()
}

/// `ts_tree_cursor_current_node`. The current node.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_current_node(cursor: *const TSTreeCursor) -> TSNode {
    cursor!(cursor).current_node()
}

/// `ts_tree_cursor_current_field_id`. The field of the current node. Zero if it
/// has none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_current_field_id(cursor: *const TSTreeCursor) -> TSFieldId {
    cursor!(cursor).current_field_id()
}

/// `ts_tree_cursor_current_field_name`. The name of the field of the current
/// node. Null if it has none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_current_field_name(
    cursor: *const TSTreeCursor,
) -> *const c_char {
    let cursor = cursor!(cursor);
    match cursor.current_field_id() {
        0 => null(),
        field => field_name(cursor.language(), field),
    }
}

/// `ts_tree_cursor_current_depth`. How many steps it is to the root of the
/// cursor.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_current_depth(cursor: *const TSTreeCursor) -> u32 {
    cursor!(cursor).current_depth()
}

/// `ts_tree_cursor_current_descendant_index`. The place of the current node
/// among all below the root of the cursor.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_current_descendant_index(
    cursor: *const TSTreeCursor,
) -> u32 {
    let entry = cursor!(cursor).entries().last();
    entry.map_or(0, |entry| entry.descendant_index)
}

/// `ts_tree_cursor_goto_parent`. Go to the parent. False at the root of the
/// cursor.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_parent(cursor: *mut TSTreeCursor) -> bool {
    cursor!(mut cursor).goto_parent()
}

/// `ts_tree_cursor_goto_first_child`. Go to the first child. False if there is
/// none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_first_child(cursor: *mut TSTreeCursor) -> bool {
    cursor!(mut cursor).goto_first_child()
}

/// `ts_tree_cursor_goto_last_child`. Go to the last child. False if there is
/// none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_last_child(cursor: *mut TSTreeCursor) -> bool {
    cursor!(mut cursor).goto_last_child()
}

/// `ts_tree_cursor_goto_next_sibling`. Go to the next sibling. False if there
/// is none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_next_sibling(cursor: *mut TSTreeCursor) -> bool {
    cursor!(mut cursor).goto_next_sibling()
}

/// `ts_tree_cursor_goto_previous_sibling`. Go to the previous sibling. False if
/// there is none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_previous_sibling(cursor: *mut TSTreeCursor) -> bool {
    cursor!(mut cursor).goto_previous_sibling()
}

/// `ts_tree_cursor_goto_descendant`. Go to the node at a place among all below
/// the root of the cursor.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_descendant(
    cursor: *mut TSTreeCursor,
    goal_descendant_index: u32,
) {
    cursor!(mut cursor).goto_descendant(goal_descendant_index);
}

/// `ts_tree_cursor_goto_first_child_for_byte`. Go to the first child that ends
/// behind a byte, and return its index. Minus one if there is none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_first_child_for_byte(
    cursor: *mut TSTreeCursor,
    goal_byte: u32,
) -> i64 {
    cursor!(mut cursor).goto_first_child_for(goal_byte, TSPoint::default())
}

/// `ts_tree_cursor_goto_first_child_for_point`. Go to the first child that ends
/// behind a place, and return its index. Minus one if there is none.
///
/// # Safety
///
/// The cursor is valid, and its tree is alive. Nobody else uses the cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_tree_cursor_goto_first_child_for_point(
    cursor: *mut TSTreeCursor,
    goal_point: TSPoint,
) -> i64 {
    cursor!(mut cursor).goto_first_child_for(0, goal_point)
}
