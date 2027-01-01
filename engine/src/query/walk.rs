//! The way of a query cursor through a tree, hidden nodes included.
//!
//! This follows the internal functions of Tree-sitter's `tree_cursor.c`, and
//! keeps the name of each node in the tree, which a query asks for all the
//! time.

use crate::abi::*;
use crate::language::Lang;
use crate::length::Length;
use crate::subtree::{Subtree, flag};
use std::ptr::null;

/// `TreeCursorEntry`: a node on the way from the root to the current node.
#[derive(Clone, Copy)]
pub(super) struct Entry {
    /// Where its parent keeps the node. This is the id of the node.
    pub slot: *const Subtree,
    /// Start of the node.
    pub position: Length,
    /// Place among the children of the parent.
    child_index: u32,
    /// The same without extras.
    structural_index: u32,
    /// The name that the parent gives to it, or zero.
    pub alias: TSSymbol,
    /// `ts_tree_cursor_is_entry_visible`.
    pub is_visible: bool,
}

impl Entry {
    /// The node.
    pub fn tree(&self) -> Subtree {
        // SAFETY: the slot belongs to a tree that the cursor walks, so it is
        // alive.
        unsafe { *self.slot }
    }

    /// The symbol that the tree shows, before `ts_language_public_symbol`.
    pub fn symbol(&self) -> TSSymbol {
        if self.alias != 0 {
            self.alias
        } else {
            self.tree().symbol()
        }
    }

    /// Move the position behind a child, to where the next one begins.
    #[inline]
    fn go_behind(&mut self, child: Subtree, next: Subtree) {
        self.position = self.position.plus(child.size()).plus(next.padding());
        self.structural_index += u32::from(!child.is_extra());
    }
}

/// `TreeCursorStep`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Move {
    None,
    Hidden,
    Visible,
}

/// `TreeCursor`.
pub(super) struct Walker {
    /// The tree. Null if there is nothing to walk.
    pub tree: *const TSTree,
    pub language: Lang,
    /// The nodes around the current one, from the outside.
    stack: Vec<Entry>,
    /// The current node. Nobody asks for it if `tree` is null.
    current: Entry,
}

/// The children of a node with the names that it gives to them.
#[derive(Clone, Copy)]
struct Children<'a> {
    trees: &'a [Subtree],
    aliases: *const TSSymbol,
}

impl Children<'_> {
    /// The alias of a child. Extras have none.
    fn alias(&self, flags: u16, structural_index: u32) -> TSSymbol {
        if self.aliases.is_null() || flags & flag::EXTRA != 0 {
            return 0;
        }
        // SAFETY: the sequence has a place for each child that is no extra.
        unsafe { self.aliases.add(structural_index as usize).read() }
    }
}

impl Walker {
    pub fn new() -> Self {
        Self {
            tree: null(),
            // SAFETY: nobody uses it before `reset`.
            language: unsafe { Lang::new(null()) },
            stack: Vec::new(),
            current: Entry {
                slot: null(),
                position: Length::ZERO,
                child_index: 0,
                structural_index: 0,
                alias: 0,
                is_visible: false,
            },
        }
    }

    /// `ts_tree_cursor_reset`.
    ///
    /// # Safety
    ///
    /// The node is null or valid for as long as the walker is in use.
    pub unsafe fn reset(&mut self, node: TSNode) {
        self.stack.clear();
        self.tree = null();
        if node.id.is_null() || node.tree.is_null() {
            return;
        }
        self.tree = node.tree;
        // SAFETY: the node is valid, so its tree and language are too.
        self.language = unsafe { Lang::new((*node.tree).language) };
        let slot = node.id.cast::<Subtree>();
        let [bytes, row, column, alias] = node.context;
        // SAFETY: the id of a node leads to its slot.
        let is_extra = unsafe { *slot }.is_extra();
        self.current = Entry {
            slot,
            position: Length::new(bytes, row, column),
            child_index: 0,
            structural_index: 0,
            alias: if is_extra { 0 } else { alias as TSSymbol },
            is_visible: true,
        };
    }

    /// The current node.
    #[inline]
    pub fn current(&self) -> &Entry {
        &self.current
    }

    fn children<'a>(&self, parent: Subtree) -> Children<'a> {
        Children {
            trees: parent.children(),
            aliases: if parent.is_inline() {
                null()
            } else {
                self.language.alias_sequence(parent.header().production_id)
            },
        }
    }

    /// From the place of the current entry, find the next child with anything
    /// to see, and let the entry be that.
    #[inline]
    fn find_child(&mut self, children: Children<'_>, mut index: usize) -> Move {
        let entry = &mut self.current;
        while let Some(child) = children.trees.get(index) {
            let flags = child.flags();
            let alias = children.alias(flags, entry.structural_index);
            let is_visible = flags & flag::VISIBLE != 0 || alias != 0;
            if is_visible || child.visible_child_count() > 0 {
                entry.slot = child;
                entry.child_index = index as u32;
                entry.alias = alias;
                entry.is_visible = is_visible;
                return if is_visible {
                    Move::Visible
                } else {
                    Move::Hidden
                };
            }
            index += 1;
            if let Some(next) = children.trees.get(index) {
                entry.go_behind(*child, *next);
            }
        }
        Move::None
    }

    /// `ts_tree_cursor_goto_first_child_internal`.
    #[inline]
    pub fn first_child(&mut self) -> Move {
        let parent = self.current;
        let tree = parent.tree();
        if tree.child_count() == 0 {
            return Move::None;
        }
        self.stack.push(parent);
        self.current.structural_index = 0;
        let step = self.find_child(self.children(tree), 0);
        if step == Move::None {
            self.stack.pop();
            self.current = parent;
        }
        step
    }

    /// `ts_tree_cursor_goto_next_sibling_internal`. If there is none, only
    /// [`Self::parent`] can follow.
    #[inline]
    pub fn next_sibling(&mut self) -> Move {
        let mut is_first = true;
        while let Some(parent) = self.stack.last() {
            if !is_first && self.current.is_visible {
                break;
            }
            is_first = false;
            let (tree, is_visible) = (parent.tree(), parent.is_visible);
            let index = self.current.child_index as usize + 1;
            if let Some(next) = tree.children().get(index) {
                self.current.go_behind(self.current.tree(), *next);
                let step = self.find_child(self.children(tree), index);
                if step != Move::None {
                    return step;
                }
            }
            if is_visible {
                break;
            }
            if let Some(parent) = self.stack.pop() {
                self.current = parent;
            }
        }
        Move::None
    }

    /// `ts_tree_cursor_goto_parent`.
    #[inline]
    pub fn parent(&mut self) -> bool {
        let mut above = self.stack.iter().enumerate().rev();
        let Some((index, parent)) = above.find(|(_, entry)| entry.is_visible) else {
            return false;
        };
        self.current = *parent;
        self.stack.truncate(index);
        true
    }

    /// `ts_tree_cursor_current_node`.
    pub fn node(&self) -> TSNode {
        let entry = self.current();
        self.node_at(entry, entry.alias)
    }

    fn node_at(&self, entry: &Entry, alias: TSSymbol) -> TSNode {
        let position = entry.position;
        TSNode {
            context: [
                position.bytes,
                position.extent.row,
                position.extent.column,
                alias.into(),
            ],
            id: entry.slot.cast(),
            tree: self.tree,
        }
    }

    /// `ts_tree_cursor_parent_node`. As in Tree-sitter, the root has no alias,
    /// and an extra gets the alias of its place.
    pub fn parent_node(&self) -> Option<TSNode> {
        for [parent, entry] in self.stack.array_windows().rev() {
            let tree = entry.tree();
            let alias = if tree.is_extra() {
                let production = parent.tree().production_id();
                self.language.alias_at(production, entry.structural_index)
            } else {
                entry.alias
            };
            if alias != 0 || tree.is_visible() {
                return Some(self.node_at(entry, alias));
            }
        }
        self.stack.first().map(|root| self.node_at(root, 0))
    }

    /// The current node and its hidden ancestors, each with its parent. They
    /// share their place among their siblings.
    fn wrappers(&self) -> impl Iterator<Item = (&Entry, Subtree)> {
        let above = self.stack.iter().rev();
        let hidden = above.clone().take_while(|entry| !entry.is_visible);
        (std::iter::once(&self.current).chain(hidden))
            .zip(above)
            .map(|(entry, parent)| (entry, parent.tree()))
    }

    /// The field of the current node, and whether a later sibling can have it
    /// too. See `ts_tree_cursor_current_status`.
    pub fn field(&self) -> (TSFieldId, bool) {
        let mut field = 0;
        for (entry, parent) in self.wrappers() {
            if entry.tree().is_extra() {
                continue;
            }
            let map = self.language.field_map(parent.production_id());
            let index = entry.structural_index;
            if field == 0 {
                field = (map.iter())
                    .find(|entry| !entry.inherited && u32::from(entry.child_index) == index)
                    .map_or(0, |entry| entry.field_id);
            }
            if field != 0
                && (map.iter())
                    .any(|entry| entry.field_id == field && u32::from(entry.child_index) > index)
            {
                return (field, true);
            }
        }
        (field, false)
    }

    /// The supertypes around the current node, eight at most. See
    /// `ts_tree_cursor_current_status`.
    pub fn supertypes(&self) -> ([TSSymbol; 8], usize) {
        let mut supertypes = [0; 8];
        let mut count = 0;
        for (entry, _) in self.wrappers() {
            let symbol = entry.symbol();
            if let Some(place) = supertypes.get_mut(count)
                && self.language.symbol_metadata(symbol).supertype
            {
                *place = symbol;
                count += 1;
            }
        }
        (supertypes, count)
    }

    /// Whether the current node has later siblings, or named ones. See
    /// `ts_tree_cursor_current_status`.
    pub fn has_later_sibling(&self, is_named: bool) -> bool {
        self.wrappers().any(|(entry, parent)| {
            let children = self.children(parent);
            let mut index = entry.structural_index + u32::from(!entry.tree().is_extra());
            let later = children.trees.get(entry.child_index as usize + 1..);
            (later.unwrap_or_default().iter()).any(|sibling| {
                let flags = sibling.flags();
                let alias = children.alias(flags, index);
                index += u32::from(flags & flag::EXTRA == 0);
                if alias != 0 {
                    !is_named || self.language.symbol_metadata(alias).named
                } else if flags & flag::VISIBLE != 0 {
                    !is_named || flags & flag::NAMED != 0
                } else if is_named {
                    sibling.named_child_count() > 0
                } else {
                    sibling.visible_child_count() > 0
                }
            })
        })
    }
}

/// Whether `ts_node_child_by_field_id` finds a child.
pub(super) fn has_field(language: Lang, tree: Subtree, field: TSFieldId) -> bool {
    let mut tree = tree;
    'node: loop {
        if field == 0 || tree.visible_child_count() == 0 {
            return false;
        }
        let map = language.field_map(tree.production_id());
        let start = map.partition_point(|entry| entry.field_id < field);
        let entries = map.get(start..).unwrap_or_default();
        let count = entries.partition_point(|entry| entry.field_id == field);
        let mut entries = entries.get(..count).unwrap_or_default();
        let children = tree.children();
        let aliases = language.alias_sequence(tree.production_id());
        let mut index = 0;
        for &child in children {
            if child.is_extra() {
                continue;
            }
            let Some((entry, rest)) = entries.split_first() else {
                return false;
            };
            let structural_index = index;
            index += 1;
            if structural_index < usize::from(entry.child_index) {
                continue;
            }
            if entry.inherited {
                if rest.is_empty() {
                    tree = child;
                    continue 'node;
                }
                if has_field(language, child, field) {
                    return true;
                }
            } else {
                // SAFETY: the sequence has a place for each child that is no
                // extra.
                let has_alias =
                    !aliases.is_null() && unsafe { aliases.add(structural_index).read() } != 0;
                if has_alias || child.is_visible() || child.visible_child_count() > 0 {
                    return true;
                }
            }
            entries = rest;
        }
        return false;
    }
}
