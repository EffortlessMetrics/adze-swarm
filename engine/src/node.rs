//! Nodes as callers see them: Tree-sitter's `node.c` and `point.c`.
//!
//! # Safety
//!
//! For every C function here: a node that is not null comes from a tree that
//! is still alive and has not been edited since. The functions of `api.h` say
//! whether they take a null node. Other pointers are valid, as in C.

use crate::abi::*;
use crate::alloc_c::c_string;
use crate::language::Lang;
use crate::language_api::{field_name, next_state, symbol_name, ts_language_field_id_for_name};
use crate::length::Length;
use crate::sexp::subtree_string;
use crate::subtree::{STATE_NONE, Subtree, flag};
use std::ffi::c_char;
use std::ptr::null;

/// `ts_node_new`.
#[inline]
pub(crate) fn ts_node_new(
    tree: *const TSTree,
    subtree: *const Subtree,
    position: Length,
    alias: TSSymbol,
) -> TSNode {
    let Length { bytes, extent } = position;
    TSNode {
        context: [bytes, extent.row, extent.column, alias.into()],
        id: subtree.cast(),
        tree,
    }
}

/// `ts_node__null`.
#[inline]
pub(crate) fn null_node() -> TSNode {
    ts_node_new(null(), null(), Length::ZERO, 0)
}

/// A [`TSNode`] that is not null.
///
/// Its place in the memory of the tree is its identity, so it has a reference
/// to the word of the subtree and not only its value.
#[derive(Clone, Copy)]
pub(crate) struct Node<'a> {
    pub(crate) tree: &'a TSTree,
    pub(crate) subtree: &'a Subtree,
    pub(crate) start: Length,
    pub(crate) alias: TSSymbol,
}

/// `NodeChildIterator`.
#[derive(Clone)]
struct Children<'a> {
    tree: &'a TSTree,
    rest: std::slice::Iter<'a, Subtree>,
    /// Null if no child has an alias.
    aliases: *const TSSymbol,
    /// Where the last child ended, or where the first one begins.
    position: Length,
    is_first: bool,
    /// Number of children so far that are no extras.
    structural_index: u32,
}

impl<'a> Iterator for Children<'a> {
    type Item = Node<'a>;

    /// `ts_node_child_iterator_next`.
    #[inline]
    fn next(&mut self) -> Option<Node<'a>> {
        let subtree = self.rest.next()?;
        let mut alias = 0;
        if !subtree.is_extra() {
            if !self.aliases.is_null() {
                // SAFETY: a sequence has a place for each child that is no
                // extra.
                alias = unsafe { self.aliases.add(self.structural_index as usize).read() };
            }
            self.structural_index += 1;
        }
        if !self.is_first {
            self.position = self.position.plus(subtree.padding());
        }
        self.is_first = false;
        let start = self.position;
        self.position = start.plus(subtree.size());
        Some(Node {
            tree: self.tree,
            subtree,
            start,
            alias,
        })
    }
}

impl<'a> Node<'a> {
    /// # Safety
    ///
    /// See the module. The result must not outlive the tree.
    #[inline]
    unsafe fn from_c(node: TSNode) -> Self {
        let [bytes, row, column, alias] = node.context;
        // SAFETY: the node is not null, and its tree is alive.
        let (tree, subtree) = unsafe { (&*node.tree, &*node.id.cast::<Subtree>()) };
        Self {
            tree,
            subtree,
            start: Length::new(bytes, row, column),
            alias: alias as TSSymbol,
        }
    }

    #[inline]
    fn into_c(self) -> TSNode {
        ts_node_new(self.tree, self.subtree, self.start, self.alias)
    }

    #[inline]
    fn language(self) -> Lang {
        self.tree.lang()
    }

    #[inline]
    fn is(self, other: Self) -> bool {
        std::ptr::eq(self.subtree, other.subtree)
    }

    #[inline]
    fn end(self) -> Length {
        self.start.plus(self.subtree.size())
    }

    #[inline]
    fn end_byte(self) -> u32 {
        self.start.bytes.wrapping_add(self.subtree.size().bytes)
    }

    /// The symbol that callers see, before it is made public.
    #[inline]
    fn symbol(self) -> TSSymbol {
        if self.alias != 0 {
            self.alias
        } else {
            self.subtree.symbol()
        }
    }

    #[inline]
    fn is_error(self) -> bool {
        self.language().public_symbol(self.symbol()) == SYM_ERROR
    }

    /// `ts_node_iterate_children`.
    #[inline]
    fn children(self) -> Children<'a> {
        Children {
            tree: self.tree,
            rest: self.subtree.children().iter(),
            aliases: self.language().alias_sequence(self.subtree.production_id()),
            position: self.start,
            is_first: true,
            structural_index: 0,
        }
    }

    /// `ts_node__is_relevant`.
    #[inline]
    fn is_relevant(self, include_anonymous: bool) -> bool {
        if include_anonymous {
            self.alias != 0 || self.subtree.is_visible()
        } else if self.alias != 0 {
            self.language().symbol_metadata(self.alias).named
        } else {
            let both = flag::VISIBLE | flag::NAMED;
            self.subtree.flags() & both == both
        }
    }

    /// `ts_node__relevant_child_count`.
    #[inline]
    fn relevant_child_count(self, include_anonymous: bool) -> u32 {
        if include_anonymous {
            self.subtree.visible_child_count()
        } else {
            self.subtree.named_child_count()
        }
    }

    /// `ts_node__child`. `on_way` gets every hidden node on the way to the
    /// child, and then the child itself. Each comes behind its parent, and
    /// before the number of children up to it that are no extras.
    #[inline]
    fn child_with(
        self,
        mut child_index: u32,
        include_anonymous: bool,
        mut on_way: impl FnMut(Self, Self, u32),
    ) -> Option<Self> {
        let mut node = self;
        'descend: loop {
            let mut index = 0u32;
            let mut children = node.children();
            while let Some(child) = children.next() {
                if child.is_relevant(include_anonymous) {
                    if index == child_index {
                        on_way(node, child, children.structural_index);
                        return Some(child);
                    }
                    index += 1;
                } else {
                    let count = child.relevant_child_count(include_anonymous);
                    let index_below = child_index.wrapping_sub(index);
                    if index_below < count {
                        on_way(node, child, children.structural_index);
                        node = child;
                        child_index = index_below;
                        continue 'descend;
                    }
                    index = index.wrapping_add(count);
                }
            }
            return None;
        }
    }

    #[inline]
    fn child(self, child_index: u32, include_anonymous: bool) -> Option<Self> {
        if child_index >= self.relevant_child_count(include_anonymous) {
            return None;
        }
        self.child_with(child_index, include_anonymous, |_, _, _| ())
    }

    /// `ts_node_field_name_for_child` and its twin for named children.
    fn field_name_for_child(self, child_index: u32, include_anonymous: bool) -> *const c_char {
        let mut name = null();
        let mut last = self;
        let found = self.child_with(child_index, include_anonymous, |parent, child, index| {
            last = child;
            // C takes the last index for an extra, and that of its first child
            // is -1. No entry of a field map is that large.
            let own = parent.field_name_at(index.wrapping_sub(1));
            if !own.is_null() {
                name = own;
            }
        });
        if found.is_none() || last.subtree.is_extra() {
            return null();
        }
        name
    }

    /// `ts_node__field_name_from_language`.
    fn field_name_at(self, structural_index: u32) -> *const c_char {
        let language = self.language();
        let map = language.field_map(self.subtree.header().production_id);
        map.iter()
            .find(|entry| !entry.inherited && u32::from(entry.child_index) == structural_index)
            .map_or(null(), |entry| field_name(language, entry.field_id))
    }

    /// `ts_node__prev_sibling`.
    fn prev_sibling(self, include_anonymous: bool) -> Option<Self> {
        let is_empty = self.subtree.total_bytes() == 0;
        let target_end = self.end_byte();
        let mut node = self.parent()?;
        // Each with whether it is relevant itself.
        let mut earlier_node: Option<(Self, bool)> = None;
        loop {
            let mut earlier_child: Option<(Self, bool)> = None;
            let mut containing = None;
            let mut children = node.children();
            while let Some(child) = children.next() {
                if child.is(self) {
                    break;
                }
                let end = children.position.bytes;
                if end > target_end
                    || end == target_end
                        && (!is_empty
                            || has_trailing_empty_descendant(*child.subtree, *self.subtree))
                {
                    containing = Some(child);
                    break;
                }
                if child.is_relevant(include_anonymous) {
                    earlier_child = Some((child, true));
                } else if child.relevant_child_count(include_anonymous) > 0 {
                    earlier_child = Some((child, false));
                }
            }
            match (containing, earlier_child) {
                (Some(child), _) => {
                    earlier_node = earlier_child.or(earlier_node);
                    node = child;
                }
                (None, Some((child, true))) => return Some(child),
                (None, Some((child, false))) => node = child,
                (None, None) => match earlier_node.take()? {
                    (earlier, true) => return Some(earlier),
                    (earlier, false) => node = earlier,
                },
            }
        }
    }

    /// `ts_node__next_sibling`.
    fn next_sibling(self, include_anonymous: bool) -> Option<Self> {
        let start = self.start.bytes;
        let target_end = self.end_byte();
        let is_empty = start == target_end;
        let mut node = self.parent()?;
        let mut later_node: Option<(Self, bool)> = None;
        loop {
            let mut later_child: Option<(Self, bool)> = None;
            let mut containing = None;
            let mut children = node.children();
            while let Some(child) = children.next() {
                if children.position.bytes <= target_end {
                    continue;
                }
                let child_start = child.start.bytes;
                let contains_target = if is_empty {
                    child_start < start
                } else {
                    child_start <= start
                };
                if contains_target {
                    if child.subtree != self.subtree {
                        containing = Some(child);
                    }
                } else if child.is_relevant(include_anonymous) {
                    later_child = Some((child, true));
                    break;
                } else if child.relevant_child_count(include_anonymous) > 0 {
                    later_child = Some((child, false));
                    break;
                }
            }
            match (containing, later_child) {
                (Some(child), _) => {
                    later_node = later_child.or(later_node);
                    node = child;
                }
                (None, Some((child, true))) => return Some(child),
                (None, Some((child, false))) => node = child,
                (None, None) => match later_node? {
                    (later, true) => return Some(later),
                    (later, false) => node = later,
                },
            }
        }
    }

    /// `ts_node__first_child_for_byte`.
    fn first_child_for_byte(self, goal: u32, include_anonymous: bool) -> Option<Self> {
        let mut children = self.children();
        let mut last_children: Option<Children<'a>> = None;
        loop {
            let mut next = None;
            while let Some(child) = children.next() {
                if children.position.bytes > goal {
                    if child.is_relevant(include_anonymous) {
                        return Some(child);
                    }
                    if child.subtree.visible_child_count() > 0 {
                        if children.rest.len() > 0 {
                            last_children = Some(children.clone());
                        }
                        next = Some(child.children());
                        break;
                    }
                }
            }
            children = next.or_else(|| last_children.take())?;
        }
    }

    /// `ts_node__descendant_for_byte_range` and `..._point_range`: `key` gives
    /// the bytes or the point of a position.
    #[inline]
    fn descendant_for_range<K: Copy + Ord>(
        self,
        range_start: K,
        range_end: K,
        include_anonymous: bool,
        key: impl Fn(Length) -> K,
    ) -> Option<Self> {
        if range_start > range_end {
            return None;
        }
        let mut last_visible = self;
        let mut children = self.children();
        while let Some(child) = children.next() {
            let (start, end) = (key(child.start), key(children.position));
            // The node has to reach the end of the range.
            if end < range_end {
                continue;
            }
            // It has to end behind the start, or at the start if it is empty.
            if end < range_start || end == range_start && start != end {
                continue;
            }
            if range_start < start {
                break;
            }
            if child.is_relevant(include_anonymous) {
                last_visible = child;
            }
            children = child.children();
        }
        Some(last_visible)
    }

    /// `ts_node_parent`.
    fn parent(self) -> Option<Self> {
        let mut node = Self {
            tree: self.tree,
            subtree: &self.tree.root,
            start: self.tree.root.padding(),
            alias: 0,
        };
        if node.is(self) {
            return None;
        }
        while let Some(next) = node.child_with_descendant(self) {
            if next.is(self) {
                break;
            }
            node = next;
        }
        Some(node)
    }

    /// `ts_node_child_with_descendant`.
    fn child_with_descendant(self, descendant: Self) -> Option<Self> {
        let start = descendant.start.bytes;
        let end = descendant.end_byte();
        if start == end {
            return self.child_with_empty_descendant(descendant);
        }
        let mut node = self;
        loop {
            let mut children = node.children();
            loop {
                node = children.next()?;
                if node.start.bytes > start {
                    return None;
                }
                if node.is(descendant) {
                    return Some(node);
                }
                if children.position.bytes >= end && node.subtree.visible_child_count() > 0 {
                    break;
                }
            }
            if node.is_relevant(true) {
                return Some(node);
            }
        }
    }

    /// The same for a descendant without text. Several nodes can touch its
    /// place, so C calls itself for each of them to see whether it is inside.
    /// Here, `outer` has the nodes that C is inside of.
    fn child_with_empty_descendant(self, descendant: Self) -> Option<Self> {
        let place = descendant.start.bytes;
        let mut outer: Vec<(Self, Children<'a>)> = Vec::new();
        let mut children = self.children();
        let found = loop {
            if let Some(node) = children.next()
                && node.start.bytes <= place
            {
                if node.is(descendant) {
                    break node;
                }
                if children.position.bytes >= place && node.subtree.visible_child_count() > 0 {
                    let inside = node.children();
                    outer.push((node, std::mem::replace(&mut children, inside)));
                }
                continue;
            }
            // It is not inside the last of `outer`. C takes that one anyway if
            // it ends behind the place and is visible. If it is hidden, C looks
            // into it once more, in vain.
            loop {
                let (node, rest) = outer.pop()?;
                if rest.position.bytes <= place {
                    children = rest;
                    break;
                }
                if node.is_relevant(true) {
                    return Some(outermost_visible(&outer, node));
                }
            }
        };
        Some(outermost_visible(&outer, found))
    }

    /// `ts_node_child_by_field_id`.
    fn child_by_field_id(self, field: TSFieldId) -> Option<Self> {
        let mut node = self;
        'again: loop {
            if field == 0 || node.subtree.visible_child_count() == 0 {
                return None;
            }
            let map = (node.language()).field_map(node.subtree.header().production_id);
            // The entries are in the order of their fields.
            let from = map.iter().position(|entry| entry.field_id >= field)?;
            let to = map.iter().rposition(|entry| entry.field_id <= field)? + 1;
            let mut entries = map.get(from..to)?;
            let mut children = node.children();
            while let Some(child) = children.next() {
                let (entry, others) = entries.split_first()?;
                if child.subtree.is_extra()
                    || children.structural_index - 1 < u32::from(entry.child_index)
                {
                    continue;
                }
                if entry.inherited {
                    // The fields of a hidden node belong to its parent.
                    if others.is_empty() {
                        node = child;
                        continue 'again;
                    }
                    if let Some(found) = child.child_by_field_id(field) {
                        return Some(found);
                    }
                } else if child.is_relevant(true) {
                    return Some(child);
                } else if child.subtree.visible_child_count() > 0 {
                    return child.child(0, true);
                }
                entries = others;
            }
            return None;
        }
    }
}

fn outermost_visible<'a>(outer: &[(Node<'a>, Children<'a>)], inner: Node<'a>) -> Node<'a> {
    let visible = outer.iter().find(|(node, _)| node.is_relevant(true));
    visible.map_or(inner, |(node, _)| *node)
}

/// `ts_subtree_has_trailing_empty_descendant`.
fn has_trailing_empty_descendant(tree: Subtree, other: Subtree) -> bool {
    let empty_children = |tree: Subtree| {
        let children = tree.children().iter().rev();
        children.take_while(|child| child.total_bytes() == 0)
    };
    let mut pending = vec![empty_children(tree)];
    while let Some(children) = pending.last_mut() {
        match children.next() {
            Some(child) if *child == other => return true,
            Some(child) => pending.push(empty_children(*child)),
            None => _ = pending.pop(),
        }
    }
    false
}

#[inline]
fn or_null(node: Option<Node<'_>>) -> TSNode {
    node.map_or_else(null_node, Node::into_c)
}

/// The value of a C function for a node that is not null.
macro_rules! with {
    ($node:ident, $value:expr) => {{
        // SAFETY: see above.
        let $node = unsafe { Node::from_c($node) };
        $value
    }};
}

/// `ts_node_start_byte`. Where the node begins.
///
/// # Safety
///
/// None: every node will do.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_start_byte(node: TSNode) -> u32 {
    let [bytes, ..] = node.context;
    bytes
}

/// `ts_node_start_point`. The row and column where the node begins.
///
/// # Safety
///
/// None: every node will do.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_start_point(node: TSNode) -> TSPoint {
    let [_, row, column, _] = node.context;
    TSPoint { row, column }
}

/// `ts_node_end_byte`. Where the node ends.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_end_byte(node: TSNode) -> u32 {
    with!(node, node.end_byte())
}

/// `ts_node_end_point`. The row and column where the node ends.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_end_point(node: TSNode) -> TSPoint {
    with!(node, node.end().extent)
}

/// `ts_node_symbol`. The symbol, as callers see it.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_symbol(node: TSNode) -> TSSymbol {
    with!(node, node.language().public_symbol(node.symbol()))
}

/// `ts_node_type`. The name of the symbol.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_type(node: TSNode) -> *const c_char {
    with!(node, symbol_name(node.language(), node.symbol()))
}

/// `ts_node_language`. The language of the tree.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_language(node: TSNode) -> *const TSLanguage {
    with!(node, node.tree.language)
}

/// `ts_node_grammar_symbol`. The symbol in the grammar, without an alias.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_grammar_symbol(node: TSNode) -> TSSymbol {
    with!(node, node.subtree.symbol())
}

/// `ts_node_grammar_type`. The name of the symbol in the grammar, without an
/// alias.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_grammar_type(node: TSNode) -> *const c_char {
    with!(node, symbol_name(node.language(), node.subtree.symbol()))
}

/// `ts_node_string`. The node and all below it as an S-expression. The caller
/// frees the text.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_string(node: TSNode) -> *mut c_char {
    with!(node, {
        let language = node.language();
        let alias_is_named = language.symbol_metadata(node.alias).visible;
        let text = subtree_string(*node.subtree, node.alias, alias_is_named, language, false);
        c_string(&text)
    })
}

/// `ts_node_eq`. Whether both are the same node of the same tree.
///
/// # Safety
///
/// None: every node will do.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_eq(node: TSNode, other: TSNode) -> bool {
    node.tree == other.tree && node.id == other.id
}

/// `ts_node_is_null`. Whether there is no node.
///
/// # Safety
///
/// None: every node will do.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_is_null(node: TSNode) -> bool {
    node.id.is_null()
}

/// `ts_node_is_extra`. Whether the node can be anywhere, such as a comment.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_is_extra(node: TSNode) -> bool {
    with!(node, node.subtree.is_extra())
}

/// `ts_node_is_named`. Whether the node has a rule of its own, and is no plain
/// text.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_is_named(node: TSNode) -> bool {
    with!(
        node,
        match node.alias {
            0 => node.subtree.is_named(),
            alias => node.language().symbol_metadata(alias).named,
        }
    )
}

/// `ts_node_is_missing`. Whether the parser made the node up to go on after a
/// mistake.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_is_missing(node: TSNode) -> bool {
    with!(node, node.subtree.is_missing())
}

/// `ts_node_has_changes`. Whether an edit touches the node.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_has_changes(node: TSNode) -> bool {
    with!(node, node.subtree.has_changes())
}

/// `ts_node_has_error`. Whether there is a mistake in the node.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_has_error(node: TSNode) -> bool {
    with!(node, node.is_error() || node.subtree.error_cost() > 0)
}

/// `ts_node_is_error`. Whether the node is a mistake.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_is_error(node: TSNode) -> bool {
    with!(node, node.is_error())
}

/// `ts_node_descendant_count`. How many nodes there are below this one, with
/// itself.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_descendant_count(node: TSNode) -> u32 {
    with!(
        node,
        node.subtree.visible_descendant_count().wrapping_add(1)
    )
}

/// `ts_node_parse_state`. The parse state of the node.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_parse_state(node: TSNode) -> TSStateId {
    with!(node, node.subtree.parse_state())
}

/// `ts_node_next_parse_state`. The parse state behind the node.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_next_parse_state(node: TSNode) -> TSStateId {
    with!(
        node,
        match node.subtree.parse_state() {
            STATE_NONE => STATE_NONE,
            state => next_state(node.language(), state, node.subtree.symbol()),
        }
    )
}

/// `ts_node_parent`. The parent. Null for the root.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_parent(node: TSNode) -> TSNode {
    with!(node, or_null(node.parent()))
}

/// `ts_node_child_with_descendant`. The child that is the other node or has it
/// below itself. Null if there is none.
///
/// # Safety
///
/// Both nodes are not null and of the same tree, which is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_child_with_descendant(node: TSNode, descendant: TSNode) -> TSNode {
    with!(
        node,
        with!(descendant, or_null(node.child_with_descendant(descendant)))
    )
}

/// `ts_node_child`. A child. Null if there is none at this index.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_child(node: TSNode, child_index: u32) -> TSNode {
    with!(node, or_null(node.child(child_index, true)))
}

/// `ts_node_named_child`. A named child. Null if there is none at this index.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_named_child(node: TSNode, child_index: u32) -> TSNode {
    with!(node, or_null(node.child(child_index, false)))
}

/// `ts_node_child_by_field_id`. The first child with a field. Null if there is
/// none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_child_by_field_id(node: TSNode, field_id: TSFieldId) -> TSNode {
    with!(node, or_null(node.child_by_field_id(field_id)))
}

/// `ts_node_child_by_field_name`. The first child with a field of this name.
/// Null if there is none.
///
/// # Safety
///
/// The node is not null, and its tree is alive. The name has at least this
/// length, or ends with a zero.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_child_by_field_name(
    node: TSNode,
    name: *const c_char,
    name_length: u32,
) -> TSNode {
    with!(node, {
        // SAFETY: see above.
        let field = unsafe { ts_language_field_id_for_name(node.tree.language, name, name_length) };
        or_null(node.child_by_field_id(field))
    })
}

/// `ts_node_field_name_for_child`. The name of the field of a child. Null if it
/// has none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_field_name_for_child(
    node: TSNode,
    child_index: u32,
) -> *const c_char {
    with!(node, node.field_name_for_child(child_index, true))
}

/// `ts_node_field_name_for_named_child`. The name of the field of a named
/// child. Null if it has none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_field_name_for_named_child(
    node: TSNode,
    named_child_index: u32,
) -> *const c_char {
    with!(node, node.field_name_for_child(named_child_index, false))
}

/// `ts_node_child_count`. How many children there are.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_child_count(node: TSNode) -> u32 {
    with!(node, node.subtree.visible_child_count())
}

/// `ts_node_named_child_count`. How many named children there are.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_named_child_count(node: TSNode) -> u32 {
    with!(node, node.subtree.named_child_count())
}

/// `ts_node_next_sibling`. The next sibling. Null if there is none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_next_sibling(node: TSNode) -> TSNode {
    with!(node, or_null(node.next_sibling(true)))
}

/// `ts_node_next_named_sibling`. The next named sibling. Null if there is none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_next_named_sibling(node: TSNode) -> TSNode {
    with!(node, or_null(node.next_sibling(false)))
}

/// `ts_node_prev_sibling`. The previous sibling. Null if there is none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_prev_sibling(node: TSNode) -> TSNode {
    with!(node, or_null(node.prev_sibling(true)))
}

/// `ts_node_prev_named_sibling`. The previous named sibling. Null if there is
/// none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_prev_named_sibling(node: TSNode) -> TSNode {
    with!(node, or_null(node.prev_sibling(false)))
}

/// `ts_node_first_child_for_byte`. The first child that ends behind a byte.
/// Null if there is none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_first_child_for_byte(node: TSNode, byte: u32) -> TSNode {
    with!(node, or_null(node.first_child_for_byte(byte, true)))
}

/// `ts_node_first_named_child_for_byte`. The first named child that ends behind
/// a byte. Null if there is none.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_first_named_child_for_byte(node: TSNode, byte: u32) -> TSNode {
    with!(node, or_null(node.first_child_for_byte(byte, false)))
}

/// `ts_node_descendant_for_byte_range`. The smallest node
/// around a range. Null if the range ends before it begins.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_descendant_for_byte_range(
    node: TSNode,
    start: u32,
    end: u32,
) -> TSNode {
    with!(
        node,
        or_null(node.descendant_for_range(start, end, true, |at| at.bytes))
    )
}

/// `ts_node_descendant_for_point_range`. The smallest node
/// around a range. Null if the range ends before it begins.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_descendant_for_point_range(
    node: TSNode,
    start: TSPoint,
    end: TSPoint,
) -> TSNode {
    with!(
        node,
        or_null(node.descendant_for_range(start, end, true, |at| at.extent))
    )
}

/// `ts_node_named_descendant_for_byte_range`. The smallest named node
/// around a range. Null if the range ends before it begins.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_named_descendant_for_byte_range(
    node: TSNode,
    start: u32,
    end: u32,
) -> TSNode {
    with!(
        node,
        or_null(node.descendant_for_range(start, end, false, |at| at.bytes))
    )
}

/// `ts_node_named_descendant_for_point_range`. The smallest named node
/// around a range. Null if the range ends before it begins.
///
/// # Safety
///
/// The node is not null, and its tree is alive.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_named_descendant_for_point_range(
    node: TSNode,
    start: TSPoint,
    end: TSPoint,
) -> TSNode {
    with!(
        node,
        or_null(node.descendant_for_range(start, end, false, |at| at.extent))
    )
}

/// `ts_node_edit`. Move a node that the caller holds as the edit moves the
/// text.
///
/// # Safety
///
/// Both pointers are valid, and nobody else uses the node.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_node_edit(node: *mut TSNode, edit: *const TSInputEdit) {
    // SAFETY: see above.
    let (context, edit) = unsafe { (&mut (*node).context, &*edit) };
    let [byte, row, column, _] = context;
    let Length { bytes, extent } = edited(Length::new(*byte, *row, *column), edit);
    (*byte, *row, *column) = (bytes, extent.row, extent.column);
}

/// `ts_point_edit`. Move a place as the edit moves the text.
///
/// # Safety
///
/// All pointers are valid, and nobody else uses the place.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_point_edit(
    point: *mut TSPoint,
    byte: *mut u32,
    edit: *const TSInputEdit,
) {
    // SAFETY: see above.
    unsafe {
        let place = Length {
            bytes: *byte,
            extent: *point,
        };
        let place = edited(place, &*edit);
        *point = place.extent;
        *byte = place.bytes;
    }
}

/// Where a place is after an edit.
fn edited(place: Length, edit: &TSInputEdit) -> Length {
    if place.bytes >= edit.old_end_byte {
        let behind = place.bytes - edit.old_end_byte;
        Length {
            bytes: edit.new_end_byte.wrapping_add(behind),
            extent: (edit.new_end_point).plus(place.extent.minus(edit.old_end_point)),
        }
    } else if place.bytes > edit.start_byte {
        Length {
            bytes: edit.new_end_byte,
            extent: edit.new_end_point,
        }
    } else {
        place
    }
}
