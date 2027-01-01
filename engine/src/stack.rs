//! The parse stack while several readings of the text are open, as in
//! Tree-sitter's `stack.c`.
//!
//! Each reading, a version, has a head that points to its top node. Versions
//! share the nodes below the place where they parted.
//!
//! While there is only one version, the stack is just the array `flat`. When a
//! second one opens, the array stays as it is and all versions begin at its
//! top. A node for an entry of the array is made when somebody looks at it.

use crate::abi::{TSStateId, TSSymbol};
use crate::arena::Arena;
use crate::length::Length;
use crate::list::List;
use crate::subtree::{ERROR_COST_PER_RECOVERY, Subtree};
use std::collections::HashSet;

/// The state in which the parser skips tokens.
pub(crate) const ERROR_STATE: TSStateId = 0;
const MAX_LINK_COUNT: usize = 8;
const MAX_ITERATOR_COUNT: usize = 64;
/// No node.
const NONE: u32 = u32::MAX;
/// The number of a node is its index in `Stack::nodes`, or this bit and its
/// index in `Stack::flat`. A node has only one number.
const FLAT: u32 = 1 << 31;

/// The index of a head.
pub(crate) type Version = usize;

/// An entry of the flat stack: a subtree, and where it leads to. It owns one
/// reference to the subtree. The first entry has none.
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) tree: Subtree,
    /// The position behind the subtree.
    pub(crate) end: Length,
    pub(crate) state: TSStateId,
    pub(crate) is_extra: bool,
    pub(crate) is_pending: bool,
    /// There were other versions when its first token was shifted.
    pub(crate) is_rival: bool,
}

/// Sums over the flat stack up to an entry.
#[derive(Clone, Copy, Default)]
struct Sums {
    error_cost: u32,
    node_count: u32,
    dynamic_precedence: i32,
}

impl Sums {
    #[inline]
    fn add(&mut self, tree: Subtree) {
        let (error_cost, node_count, dynamic_precedence) = tree.sums();
        self.error_cost = self.error_cost.wrapping_add(error_cost);
        self.node_count = self.node_count.wrapping_add(node_count);
        self.dynamic_precedence += dynamic_precedence;
    }
}

/// `StackLink`. The link owns one reference to the node and one to the
/// subtree.
#[derive(Clone, Copy)]
struct Link {
    node: u32,
    is_pending: bool,
    is_rival: bool,
    subtree: Subtree,
}

const NO_LINK: Link = Link {
    node: NONE,
    is_pending: false,
    is_rival: false,
    subtree: Subtree::NULL,
};

/// `StackNode`.
struct Node {
    /// The first link. The others are in `more`.
    first: Link,
    position: Length,
    ref_count: u32,
    error_cost: u32,
    node_count: u32,
    dynamic_precedence: i32,
    link_count: u16,
    state: TSStateId,
    /// Where a parse from the start would read the next token, if that is not
    /// `state`, or zero. C reads it in `state`. But if the last node came from the
    /// old tree, a parse from the start would still be in the state behind its
    /// last token.
    lex_state: TSStateId,
    /// Most nodes never need it. It stays for the next use of the node.
    more: Option<Box<MoreLinks>>,
}

type MoreLinks = [Link; MAX_LINK_COUNT - 1];

impl Node {
    fn new() -> Self {
        Self {
            first: NO_LINK,
            position: Length::ZERO,
            ref_count: 0,
            error_cost: 0,
            node_count: 0,
            dynamic_precedence: 0,
            link_count: 0,
            lex_state: 0,
            state: 0,
            more: None,
        }
    }

    fn set(&mut self, link: Link, position: Length, sums: Sums, state: TSStateId) {
        self.first = link;
        self.position = position;
        self.ref_count = 1;
        self.error_cost = sums.error_cost;
        self.node_count = sums.node_count;
        self.dynamic_precedence = sums.dynamic_precedence;
        self.link_count = u16::from(link.node != NONE);
        self.state = state;
        self.lex_state = 0;
    }

    /// Whether two nodes can be merged, apart from the external scanner.
    fn is_like(&self, other: &Self) -> bool {
        self.state == other.state
            && self.position.bytes == other.position.bytes
            && self.error_cost == other.error_cost
    }

    fn link(&self, index: usize) -> Link {
        match &self.more {
            Some(more) if index > 0 => more.get(index - 1).copied().unwrap_or(NO_LINK),
            _ => self.first,
        }
    }

    fn link_mut(&mut self, index: usize) -> &mut Link {
        if index == 0 {
            &mut self.first
        } else {
            let no_links = || Box::new([NO_LINK; MAX_LINK_COUNT - 1]);
            let more = self.more.get_or_insert_with(no_links);
            more.get_mut(index - 1).unwrap_or(&mut self.first)
        }
    }

    fn links(&self) -> impl Iterator<Item = Link> + '_ {
        (0..usize::from(self.link_count)).map(|index| self.link(index))
    }
}

/// `StackSummaryEntry`.
#[derive(Clone, Copy)]
pub(crate) struct SummaryEntry {
    pub(crate) position: Length,
    pub(crate) depth: u32,
    pub(crate) state: TSStateId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Active,
    Paused,
    Halted,
}

/// `StackHead`.
struct Head {
    node: u32,
    node_count_at_last_error: u32,
    last_external_token: Subtree,
    lookahead_when_paused: Subtree,
    summary: Option<Vec<SummaryEntry>>,
    status: Status,
}

impl Head {
    /// The head of an empty stack.
    fn new() -> Self {
        Self {
            node: FLAT,
            node_count_at_last_error: 0,
            last_external_token: Subtree::NULL,
            lookahead_when_paused: Subtree::NULL,
            summary: None,
            status: Status::Active,
        }
    }
}

/// `StackSlice`: what was popped on one way, and the version that is left.
pub(crate) struct Slice {
    pub(crate) subtrees: Vec<Subtree>,
    pub(crate) version: Version,
}

/// `StackIterator`.
struct Walk {
    node: u32,
    subtree_count: u32,
    is_pending: bool,
    subtrees: Vec<Subtree>,
}

/// What to do at a node.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Continue,
    Stop,
    /// Make a slice, and go on.
    Pop,
    PopAndStop,
}

/// How many empty vectors a stack keeps, and how many nodes each can hold.
const MAX_SPARE_LISTS: usize = 64;
const MAX_SPARE_TREES: usize = 1 << 12;

/// `Stack`.
pub(crate) struct Stack {
    heads: List<Head>,
    nodes: List<Node>,
    free: Vec<u32>,
    walks: Vec<Walk>,
    /// Empty vectors, kept for their memory.
    spare: Vec<Vec<Subtree>>,
    spare_slices: Vec<Slice>,
    /// The stack of the only version, or the common bottom of all versions.
    pub(crate) flat: List<Entry>,
    spare_entries: Vec<Entry>,
    /// The top of the only version where the whole stack cannot be flat. The first
    /// entry has the place of the node below.
    segment: List<Entry>,
    /// Whether a part from below the segment went into it since the last token.
    did_extend: bool,
    /// The smallest length that `flat` had since its sums were computed.
    pub(crate) lowest: usize,
    /// The sums for the first entries. The rest is not computed yet.
    sums: List<Sums>,
    /// For each entry its node, or [`NONE`].
    flat_nodes: List<u32>,
    /// The entries that have a node.
    with_node: Vec<u32>,
    /// The first entry whose node has got more links.
    first_changed: u32,
    /// The node that stopped [`Self::flatten`] the last time.
    barrier: usize,
}

/// `stack__subtree_node_count`.
fn node_count(tree: Subtree) -> u32 {
    tree.sums().1
}

/// `stack__subtree_is_equivalent`.
fn is_equivalent(left: Subtree, right: Subtree) -> bool {
    if left == right {
        return true;
    }
    if left.is_null() || right.is_null() || left.symbol() != right.symbol() {
        return false;
    }
    if left.error_cost() > 0 && right.error_cost() > 0 {
        return true;
    }
    left.padding().bytes == right.padding().bytes
        && left.size().bytes == right.size().bytes
        && left.child_count() == right.child_count()
        && left.is_extra() == right.is_extra()
        && left.scanner_state_eq(right)
}

fn has_external(tree: Subtree) -> bool {
    !tree.is_null() && tree.has_external_tokens()
}

fn precedence(tree: Subtree) -> i32 {
    if tree.is_null() {
        0
    } else {
        tree.dynamic_precedence()
    }
}

impl Stack {
    /// `ts_stack_new`.
    pub(crate) fn new() -> Self {
        let base = Entry {
            tree: Subtree::NULL,
            end: Length::ZERO,
            state: 1,
            is_extra: false,
            is_pending: false,
            is_rival: false,
        };
        let mut stack = Self {
            heads: List::new(Head::new()),
            nodes: List::new(Node::new()),
            free: Vec::new(),
            walks: Vec::new(),
            spare: Vec::new(),
            spare_slices: Vec::new(),
            flat: List::new(base),
            spare_entries: Vec::new(),
            segment: List::new(base),
            did_extend: false,
            lowest: 1,
            sums: List::new(Sums::default()),
            flat_nodes: List::new(NONE),
            with_node: Vec::new(),
            first_changed: NONE,
            barrier: usize::MAX,
        };
        stack.flat.push(base);
        stack.segment.push(base);
        stack.sums.push(Sums::default());
        stack.flat_nodes.push(NONE);
        stack.push_base_head();
        stack
    }

    fn push_base_head(&mut self) {
        self.heads.push(Head::new());
        // The first entry has no subtree, so its node needs no arena.
        if *self.flat_nodes.at(0) == NONE {
            let node = self.free_node();
            self.nodes
                .at_mut(node as usize)
                .set(NO_LINK, Length::ZERO, Sums::default(), 1);
            *self.flat_nodes.at_mut(0) = node;
            self.with_node.push(0);
        }
    }

    /// `ts_stack_clear`.
    pub(crate) fn clear(&mut self, arena: &mut Arena) {
        while let Some(head) = self.heads.pop() {
            self.delete_head(head, arena);
        }
        self.drop_flat_nodes(arena);
        self.truncate_flat(1, arena);
        self.sums.truncate(1);
        self.push_base_head();
    }

    fn truncate_flat(&mut self, length: usize, arena: &mut Arena) {
        for entry in self.flat.drain(length..) {
            entry.tree.release(arena);
        }
    }

    /// Drop the nodes of flat entries, which nobody uses any more.
    fn drop_flat_nodes(&mut self, arena: &mut Arena) {
        while let Some(entry) = self.with_node.pop() {
            let node = std::mem::replace(self.flat_nodes.at_mut(entry as usize), NONE);
            self.release_node(node, arena);
        }
        self.first_changed = NONE;
        self.barrier = usize::MAX;
    }

    /// The index in `nodes` of a node. Makes the node of a flat entry.
    #[inline]
    fn index(&mut self, node: u32, arena: &mut Arena) -> usize {
        if node & FLAT == 0 {
            return node as usize;
        }
        let entry = (node & !FLAT) as usize;
        match self.flat_nodes.get(entry) {
            Some(&index) if index != NONE => index as usize,
            _ => self.make_flat_node(entry, arena),
        }
    }

    /// The same for a node that is known to be there.
    #[inline]
    fn known_index(&self, node: u32) -> usize {
        if node & FLAT == 0 {
            node as usize
        } else {
            *self.flat_nodes.at((node & !FLAT) as usize) as usize
        }
    }

    /// Compute the sums up to an entry.
    fn sum_up(&mut self, index: usize) {
        while self.sums.len() <= index {
            let entry = *self.flat.at(self.sums.len());
            let mut sums = self.sums.last().copied().unwrap_or_default();
            sums.add(entry.tree);
            self.sums.push(sums);
        }
    }

    fn make_flat_node(&mut self, index: usize, arena: &mut Arena) -> usize {
        self.sum_up(index);
        if self.flat_nodes.len() < self.flat.len() {
            self.flat_nodes.resize(self.flat.len(), NONE);
        }
        let (entry, sums) = (*self.flat.at(index), *self.sums.at(index));
        entry.tree.retain(arena);
        let node = self.free_node();
        let previous = if index == 0 {
            NONE
        } else {
            FLAT | (index as u32 - 1)
        };
        self.nodes.at_mut(node as usize).set(
            Link {
                node: previous,
                is_pending: entry.is_pending,
                is_rival: entry.is_rival,
                subtree: entry.tree,
            },
            entry.end,
            sums,
            entry.state,
        );
        *self.flat_nodes.at_mut(index) = node;
        self.with_node.push(index as u32);
        node as usize
    }

    /// Whether there is only one version, and it is active.
    #[inline]
    pub(crate) fn is_single(&self) -> bool {
        self.heads.len() == 1 && self.heads.at(0).status == Status::Active
    }

    /// Put the whole stack of the only version into `flat`, if there is only
    /// one way through it. The version must not be used until [`Self::unflatten`].
    pub(crate) fn flatten(&mut self, arena: &mut Arena) -> bool {
        let mut node = self.heads.at(0).node;
        let mut depth = 0;
        let is_flat = |this: &Self, node: u32| {
            node & FLAT != 0 && (this.first_changed == NONE || node & !FLAT < this.first_changed)
        };
        // All nodes in use are below the only version, so the one that stopped
        // the last try still does if it is one of them.
        let stops = |node: &Node| node.link_count != 1 || node.first.subtree.is_null();
        let barrier = self.nodes.get(self.barrier);
        if barrier.is_some_and(|node| node.ref_count > 0 && stops(node)) {
            return false;
        }
        while !is_flat(self, node) {
            let index = self.index(node, arena);
            let node_data = self.nodes.at(index);
            if stops(node_data) {
                self.barrier = index;
                return false;
            }
            node = node_data.first.node;
            depth += 1;
        }
        let base = (node & !FLAT) as usize + 1;
        let mut entries = std::mem::take(&mut self.spare_entries);
        entries.resize(depth, *self.flat.at(0));
        // A merge can change the sums of a node but not those of the nodes
        // above it, so take the sums as they are.
        self.sums.truncate(base);
        self.sums.resize(base + depth, Sums::default());
        let mut above = self.heads.at(0).node;
        for (place, entry) in entries.iter_mut().enumerate().rev() {
            let node = self.nodes.at(self.known_index(above));
            *self.sums.at_mut(base + place) = Sums {
                error_cost: node.error_cost,
                node_count: node.node_count,
                dynamic_precedence: node.dynamic_precedence,
            };
            let tree = node.first.subtree;
            tree.retain(arena);
            *entry = Entry {
                tree,
                end: node.position,
                state: node.state,
                is_extra: tree.is_extra(),
                is_pending: node.first.is_pending,
                is_rival: node.first.is_rival,
            };
            above = node.first.node;
        }
        self.truncate_flat(base, arena);
        self.flat.append(&mut entries);
        self.lowest = self.flat.len();
        self.spare_entries = entries;
        let head = std::mem::replace(&mut self.heads.at_mut(0).node, NONE);
        self.release_node(head, arena);
        self.drop_flat_nodes(arena);
        true
    }

    /// Make the only version point to the top of `flat` again.
    pub(crate) fn unflatten(&mut self, arena: &mut Arena) {
        self.sums.truncate(self.lowest);
        let top = FLAT | (self.flat.len() as u32 - 1);
        self.heads.at_mut(0).node = top;
        self.index(top, arena);
    }

    /// The entries on which a flat run works.
    #[inline(always)]
    pub(crate) fn entries<const IS_SEGMENT: bool>(&mut self) -> &mut List<Entry> {
        if IS_SEGMENT {
            &mut self.segment
        } else {
            &mut self.flat
        }
    }

    /// Put the next subtrees of the only version into a segment above its node.
    /// The version must not be used until [`Self::end_segment`].
    pub(crate) fn begin_segment(&mut self, arena: &mut Arena) {
        let node = self.heads.at(0).node;
        self.index(node, arena);
        self.set_segment_base(node);
    }

    fn set_segment_base(&mut self, node: u32) {
        let (end, state) = self.place(node);
        let base = self.segment.at_mut(0);
        (base.end, base.state) = (end, state);
    }

    /// Whether a reduction can take so many subtrees from the segment. If it is
    /// too short, entries from below go into it, as long as there is only one way
    /// down.
    #[inline]
    pub(crate) fn has_in_segment(&mut self, count: u8, arena: &mut Arena) -> bool {
        let mut left = u32::from(count);
        for entry in self.segment.iter().skip(1).rev() {
            if left == 0 {
                return true;
            }
            left -= u32::from(!entry.is_extra);
        }
        left == 0 || self.extend_segment(left, arena)
    }

    fn extend_segment(&mut self, count: u32, arena: &mut Arena) -> bool {
        let mut entries = std::mem::take(&mut self.spare_entries);
        let below = self.linear_entries(0, count, &mut entries, arena);
        if let Some(below) = below {
            self.take_entries(0, &entries, arena);
            self.index(below, arena);
            self.heads.at_mut(0).node = below;
            self.set_segment_base(below);
            self.did_extend = true;
            self.segment.splice(1..1, entries.drain(..));
        }
        self.spare_entries = entries;
        below.is_some()
    }

    /// Call this after each token. A merge can have changed the sums of a node
    /// below, so what stands on it now can have fewer nodes than before. C
    /// notices that after each token.
    #[inline]
    pub(crate) fn note_segment(&mut self) {
        if std::mem::take(&mut self.did_extend) {
            self.count_segment();
        }
    }

    fn count_segment(&mut self) {
        let head = self.heads.at(0);
        if head.node_count_at_last_error > 0 {
            let trees = self.segment.iter().skip(1).map(|entry| entry.tree);
            let below = self.nodes.at(self.known_index(head.node)).node_count;
            let count = trees.fold(below, |sum, tree| sum.wrapping_add(node_count(tree)));
            let head = self.heads.at_mut(0);
            head.node_count_at_last_error = head.node_count_at_last_error.min(count);
        }
    }

    /// Make nodes of the segment.
    pub(crate) fn end_segment(&mut self) {
        let mut node = self.heads.at(0).node;
        for index in 1..self.segment.len() {
            let entry = *self.segment.at(index);
            node = self.new_node(node, entry.tree, entry.end, false, entry.state);
            self.nodes.at_mut(node as usize).first.is_rival = entry.is_rival;
        }
        self.heads.at_mut(0).node = node;
        self.segment.truncate(1);
    }

    /// An empty vector, with memory if possible.
    pub(crate) fn empty_list(&mut self) -> Vec<Subtree> {
        self.spare.pop().unwrap_or_default()
    }

    /// Keep the memory of a vector, unless there is enough.
    pub(crate) fn recycle(&mut self, mut list: Vec<Subtree>) {
        if self.spare.len() < MAX_SPARE_LISTS && (1..=MAX_SPARE_TREES).contains(&list.capacity()) {
            list.clear();
            self.spare.push(list);
        }
    }

    /// Keep the memory of the result of a pop.
    pub(crate) fn recycle_slices(&mut self, mut slices: Vec<Slice>) {
        while let Some(slice) = slices.pop() {
            self.recycle(slice.subtrees);
        }
        self.spare_slices = slices;
    }

    /// The top node. The heads only point to nodes that exist.
    fn top(&self, version: Version) -> &Node {
        self.nodes.at(self.known_index(self.heads.at(version).node))
    }

    fn retain_node(&mut self, node: u32) {
        if node & FLAT == 0 {
            self.nodes.at_mut(node as usize).ref_count += 1;
        }
    }

    fn free_node(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.nodes.push(Node::new());
            self.nodes.len() as u32 - 1
        })
    }

    /// `stack_node_new`. Takes over the references to both.
    fn new_node(
        &mut self,
        previous: u32,
        subtree: Subtree,
        end: Length,
        is_pending: bool,
        state: TSStateId,
    ) -> u32 {
        let index = self.free_node();
        let before = self.nodes.at(self.known_index(previous));
        let mut end = end;
        let mut sums = Sums {
            error_cost: before.error_cost,
            node_count: before.node_count,
            dynamic_precedence: before.dynamic_precedence,
        };
        if subtree.is_null() {
            end = before.position;
        } else {
            sums.add(subtree);
        }
        let link = Link {
            node: previous,
            is_pending,
            is_rival: false,
            subtree,
        };
        self.nodes
            .at_mut(index as usize)
            .set(link, end, sums, state);
        index
    }

    /// `stack_node_release`.
    fn release_node(&mut self, index: u32, arena: &mut Arena) {
        let mut index = index;
        while index & FLAT == 0 {
            let node = self.nodes.at_mut(index as usize);
            node.ref_count -= 1;
            if node.ref_count > 0 {
                return;
            }
            let (count, first) = (node.link_count, node.first);
            for other in 1..usize::from(count) {
                let link = self.nodes.at(index as usize).link(other);
                link.subtree.release(arena);
                self.release_node(link.node, arena);
            }
            self.free.push(index);
            if count == 0 {
                return;
            }
            first.subtree.release(arena);
            index = first.node;
        }
    }

    /// `stack_node_last_external_token`.
    fn last_external_token_before(&mut self, node: u32, arena: &mut Arena) -> Subtree {
        let mut index = self.index(node, arena);
        while self.nodes.at(index).link_count > 0 {
            let link = self.nodes.at(index).first;
            if has_external(link.subtree) {
                return link.subtree.last_external_token();
            }
            index = self.index(link.node, arena);
        }
        Subtree::NULL
    }

    /// `stack_node_add_link`.
    fn add_link(&mut self, target: u32, link: Link, arena: &mut Arena) {
        if link.node == target {
            return;
        }
        let target_index = self.index(target, arena);
        let from = self.index(link.node, arena);
        let link_precedence = self.nodes.at(from).dynamic_precedence + precedence(link.subtree);
        if target & FLAT != 0 {
            self.first_changed = self.first_changed.min(target & !FLAT);
        }
        for index in 0..usize::from(self.nodes.at(target_index).link_count) {
            let existing = self.nodes.at(target_index).link(index);
            if !is_equivalent(existing.subtree, link.subtree) {
                continue;
            }
            // Two links between the same nodes: keep the better one.
            if existing.node == link.node {
                if precedence(link.subtree) > precedence(existing.subtree) {
                    link.subtree.retain(arena);
                    existing.subtree.release(arena);
                    let node = self.nodes.at_mut(target_index);
                    node.link_mut(index).subtree = link.subtree;
                    node.dynamic_precedence = link_precedence;
                }
                return;
            }
            let ours = self.index(existing.node, arena);
            if self.nodes.at(ours).is_like(self.nodes.at(from))
                && (!has_external(existing.subtree) && !has_external(link.subtree)
                    || (self.last_external_token_before(existing.node, arena))
                        .scanner_state_eq(self.last_external_token_before(link.node, arena)))
            {
                for other in 0..usize::from(self.nodes.at(from).link_count) {
                    let link = self.nodes.at(from).link(other);
                    self.add_link(existing.node, link, arena);
                }
                // That may have changed the precedence of that node.
                let precedence = self.nodes.at(from).dynamic_precedence + precedence(link.subtree);
                let node = self.nodes.at_mut(target_index);
                node.dynamic_precedence = node.dynamic_precedence.max(precedence);
                return;
            }
        }
        let count = usize::from(self.nodes.at(target_index).link_count);
        if count == MAX_LINK_COUNT {
            return;
        }
        self.retain_node(link.node);
        let mut new_count = self.nodes.at(from).node_count;
        if !link.subtree.is_null() {
            link.subtree.retain(arena);
            new_count = new_count.wrapping_add(node_count(link.subtree));
        }
        let node = self.nodes.at_mut(target_index);
        *node.link_mut(count) = link;
        node.link_count += 1;
        node.node_count = node.node_count.max(new_count);
        node.dynamic_precedence = node.dynamic_precedence.max(link_precedence);
    }

    /// `stack_head_delete`.
    fn delete_head(&mut self, head: Head, arena: &mut Arena) {
        head.last_external_token.release(arena);
        head.lookahead_when_paused.release(arena);
        self.release_node(head.node, arena);
    }

    /// `ts_stack__add_slice`.
    fn add_slice(
        &mut self,
        slices: &mut Vec<Slice>,
        original: Version,
        node: u32,
        subtrees: Vec<Subtree>,
        arena: &mut Arena,
    ) {
        let same = (slices.iter().enumerate())
            .map(|(index, slice)| (index, slice.version))
            .rfind(|(_, version)| self.heads.at(*version).node == node);
        if let Some((index, version)) = same {
            slices.insert(index + 1, Slice { subtrees, version });
            return;
        }
        let head = self.heads.at(original);
        let head = Head {
            node,
            node_count_at_last_error: head.node_count_at_last_error,
            last_external_token: head.last_external_token,
            lookahead_when_paused: Subtree::NULL,
            summary: None,
            status: Status::Active,
        };
        head.last_external_token.retain(arena);
        self.retain_node(node);
        self.heads.push(head);
        let version = self.heads.len() - 1;
        slices.push(Slice { subtrees, version });
    }

    /// The entries that a reduction of `count` subtrees takes, if there is only
    /// one way down the stack. Returns also the node below them.
    #[inline(always)]
    pub(crate) fn linear_entries(
        &mut self,
        version: Version,
        count: u32,
        entries: &mut Vec<Entry>,
        arena: &mut Arena,
    ) -> Option<u32> {
        entries.clear();
        let mut number = self.heads.at(version).node;
        let mut left = count;
        while left > 0 {
            let entry;
            if number & FLAT != 0 && number & !FLAT < self.first_changed {
                let index = number & !FLAT;
                entry = *self.flat.at(index as usize);
                number = FLAT | index.wrapping_sub(1);
            } else {
                let index = self.index(number, arena);
                let node = self.nodes.at(index);
                if node.link_count != 1 {
                    return None;
                }
                let tree = node.first.subtree;
                entry = Entry {
                    tree,
                    end: node.position,
                    state: node.state,
                    is_extra: tree.is_extra(),
                    is_pending: node.first.is_pending,
                    is_rival: node.first.is_rival,
                };
                number = node.first.node;
            }
            if entry.tree.is_null() {
                return None;
            }
            left -= u32::from(!entry.is_extra);
            entries.push(entry);
        }
        entries.reverse();
        Some(number)
    }

    /// Take the references of the version to the `entries` that
    /// [`Self::linear_entries`] gave. The version has no node until the next
    /// call of [`Self::put_node`].
    #[inline(always)]
    pub(crate) fn take_entries(&mut self, version: Version, entries: &[Entry], arena: &mut Arena) {
        let mut number = std::mem::replace(&mut self.heads.at_mut(version).node, NONE);
        // Whether the reference to the node is ours.
        let mut is_owned = number & FLAT == 0;
        for entry in entries.iter().rev() {
            if number & FLAT != 0 {
                entry.tree.retain(arena);
                number -= 1;
                continue;
            }
            let node = self.nodes.at_mut(number as usize);
            let next = node.first.node;
            if is_owned && node.ref_count == 1 {
                self.free.push(number);
            } else {
                entry.tree.retain(arena);
                node.ref_count -= u32::from(is_owned);
                is_owned = false;
            }
            number = next;
        }
        if !is_owned {
            self.retain_node(number);
        }
    }

    /// Add a version like this one, but with other nodes, for a reduction that
    /// is not the only action. It has references to the `entries` and no node
    /// until the next call of [`Self::put_node`].
    pub(crate) fn fork(
        &mut self,
        version: Version,
        below: u32,
        entries: &[Entry],
        arena: &mut Arena,
    ) -> Version {
        for entry in entries {
            entry.tree.retain(arena);
        }
        let head = self.heads.at(version);
        let head = Head {
            node: NONE,
            node_count_at_last_error: head.node_count_at_last_error,
            last_external_token: head.last_external_token,
            lookahead_when_paused: Subtree::NULL,
            summary: None,
            status: Status::Active,
        };
        head.last_external_token.retain(arena);
        self.retain_node(below);
        self.heads.push(head);
        self.heads.len() - 1
    }

    /// Put a node with these subtrees above `below`, whose reference it takes
    /// over, and make it the top of a version. Returns whether the version has
    /// been merged into another one, but not into `other_than`. It is of no
    /// use then.
    #[inline(always)]
    pub(crate) fn put_node(
        &mut self,
        version: Version,
        below: u32,
        trees: &[Entry],
        other_than: Version,
        arena: &mut Arena,
    ) -> bool {
        self.index(below, arena);
        let mut node = below;
        for entry in trees {
            node = self.new_node(node, entry.tree, entry.end, false, entry.state);
            self.nodes.at_mut(node as usize).first.is_rival = entry.is_rival;
        }
        self.heads.at_mut(version).node = node;
        self.merge_into_other(version, other_than, arena)
    }

    /// Merge a version into the first one that can take it, but not into
    /// `other_than`. The version is of no use then.
    #[inline(always)]
    fn merge_into_other(
        &mut self,
        version: Version,
        other_than: Version,
        arena: &mut Arena,
    ) -> bool {
        for other in 0..self.heads.len() {
            if other != version && other != other_than && self.can_merge(other, version) {
                self.merge_links(other, version, arena);
                return true;
            }
        }
        false
    }

    /// The top of a version and the node below it, if the top is a node with one
    /// way down that nobody else has, and its subtree is no extra. A reduction
    /// of one subtree can change such a node with [`Self::change_top`].
    #[inline(always)]
    pub(crate) fn own_top(&self, version: Version) -> Option<(Entry, u32)> {
        let number = self.heads.at(version).node;
        if number & FLAT != 0 {
            return None;
        }
        let node = self.nodes.at(number as usize);
        let Link {
            node: below,
            is_pending,
            is_rival,
            subtree: tree,
        } = node.first;
        if node.link_count != 1 || node.ref_count != 1 {
            return None;
        }
        if tree.is_null() || tree.is_extra() {
            return None;
        }
        let entry = Entry {
            tree,
            end: node.position,
            state: node.state,
            is_extra: false,
            is_pending,
            is_rival,
        };
        Some((entry, below))
    }

    /// Put `entry` in the place of what [`Self::own_top`] gave, and merge the
    /// version as [`Self::put_node`] does. Takes over the reference to the tree,
    /// and gives back the one to the tree before.
    #[inline(always)]
    pub(crate) fn change_top(&mut self, version: Version, entry: Entry, arena: &mut Arena) -> bool {
        let number = self.heads.at(version).node as usize;
        let below = self.nodes.at(number).first.node;
        let before = self.index(below, arena);
        let before = self.nodes.at(before);
        let mut sums = Sums {
            error_cost: before.error_cost,
            node_count: before.node_count,
            dynamic_precedence: before.dynamic_precedence,
        };
        sums.add(entry.tree);
        let link = Link {
            node: below,
            is_pending: false,
            is_rival: entry.is_rival,
            subtree: entry.tree,
        };
        self.nodes
            .at_mut(number)
            .set(link, entry.end, sums, entry.state);
        self.merge_into_other(version, version, arena)
    }

    /// [`Self::linear_entries`] out of the way of a reduction.
    pub(crate) fn linear_entries_rarely(
        &mut self,
        version: Version,
        count: u32,
        entries: &mut Vec<Entry>,
        arena: &mut Arena,
    ) -> Option<u32> {
        self.linear_entries(version, count, entries, arena)
    }

    /// [`Self::take_entries`] out of the way of a reduction.
    pub(crate) fn take_entries_rarely(
        &mut self,
        version: Version,
        entries: &[Entry],
        arena: &mut Arena,
    ) {
        self.take_entries(version, entries, arena);
    }

    /// [`Self::put_node`] out of the way of a reduction.
    pub(crate) fn put_node_rarely(
        &mut self,
        version: Version,
        below: u32,
        trees: &[Entry],
        other_than: Version,
        arena: &mut Arena,
    ) -> bool {
        self.put_node(version, below, trees, other_than, arena)
    }

    /// The position and state of a node.
    #[inline]
    pub(crate) fn place(&self, number: u32) -> (Length, TSStateId) {
        if number & FLAT != 0 {
            let entry = self.flat.at((number & !FLAT) as usize);
            (entry.end, entry.state)
        } else {
            let node = self.nodes.at(number as usize);
            (node.position, node.state)
        }
    }

    /// `stack__iter`. `decide` gets the node, how many subtrees were passed,
    /// whether they all are pending, and the subtrees themselves if `collect`.
    fn walk(
        &mut self,
        version: Version,
        collect: bool,
        arena: &mut Arena,
        mut decide: impl FnMut(&Node, u32, bool, &[Subtree]) -> Step,
    ) -> Vec<Slice> {
        let mut slices = std::mem::take(&mut self.spare_slices);
        let mut walks = std::mem::take(&mut self.walks);
        let first = Walk {
            node: self.heads.at(version).node,
            subtree_count: 0,
            is_pending: true,
            subtrees: self.empty_list(),
        };
        walks.push(first);
        while !walks.is_empty() {
            let mut index = 0;
            let mut size = walks.len();
            while index < size {
                let Some(walk) = walks.get_mut(index) else {
                    break;
                };
                let node_number = walk.node;
                let node_index = match node_number & FLAT {
                    0 => node_number as usize,
                    _ => self.index(node_number, arena),
                };
                let node = self.nodes.at(node_index);
                let step = decide(node, walk.subtree_count, walk.is_pending, &walk.subtrees);
                let count = usize::from(node.link_count);
                let should_stop = matches!(step, Step::Stop | Step::PopAndStop) || count == 0;
                if matches!(step, Step::Pop | Step::PopAndStop) {
                    let mut subtrees = if should_stop {
                        std::mem::take(&mut walk.subtrees)
                    } else {
                        let mut copy = self.spare.pop().unwrap_or_default();
                        copy.extend_from_slice(&walk.subtrees);
                        for tree in &copy {
                            tree.retain(arena);
                        }
                        copy
                    };
                    subtrees.reverse();
                    self.add_slice(&mut slices, version, node_number, subtrees, arena);
                }
                if should_stop {
                    let walk = walks.remove(index);
                    for tree in &walk.subtrees {
                        tree.release(arena);
                    }
                    if walk.subtrees.capacity() > 0 {
                        self.recycle(walk.subtrees);
                    }
                    size -= 1;
                    continue;
                }
                // The first link is last, and takes the place of this walk.
                for link_index in (1..count).chain([0]) {
                    let link = self.nodes.at(node_index).link(link_index);
                    let target = if link_index == 0 {
                        index
                    } else {
                        if walks.len() >= MAX_ITERATOR_COUNT {
                            continue;
                        }
                        let Some(walk) = walks.get(index) else {
                            continue;
                        };
                        let mut subtrees = self.spare.pop().unwrap_or_default();
                        subtrees.extend_from_slice(&walk.subtrees);
                        for tree in &subtrees {
                            tree.retain(arena);
                        }
                        let copy = Walk {
                            node: walk.node,
                            subtree_count: walk.subtree_count,
                            is_pending: walk.is_pending,
                            subtrees,
                        };
                        walks.push(copy);
                        walks.len() - 1
                    };
                    let Some(walk) = walks.get_mut(target) else {
                        continue;
                    };
                    walk.node = link.node;
                    if link.subtree.is_null() {
                        walk.subtree_count += 1;
                        walk.is_pending = false;
                        continue;
                    }
                    if collect {
                        link.subtree.retain(arena);
                        walk.subtrees.push(link.subtree);
                    }
                    if !link.subtree.is_extra() {
                        walk.subtree_count += 1;
                        walk.is_pending &= link.is_pending;
                    }
                }
                index += 1;
            }
        }
        self.walks = walks;
        slices
    }

    /// `ts_stack_version_count`.
    pub(crate) fn version_count(&self) -> usize {
        self.heads.len()
    }

    /// `ts_stack_halted_version_count`.
    pub(crate) fn halted_version_count(&self) -> usize {
        (self.heads.iter())
            .filter(|head| head.status == Status::Halted)
            .count()
    }

    /// `ts_stack_state`.
    pub(crate) fn state(&self, version: Version) -> TSStateId {
        self.top(version).state
    }

    /// `ts_stack_position`.
    pub(crate) fn position(&self, version: Version) -> Length {
        self.top(version).position
    }

    /// `ts_stack_last_external_token`.
    pub(crate) fn last_external_token(&self, version: Version) -> Subtree {
        self.heads.at(version).last_external_token
    }

    /// `ts_stack_set_last_external_token`.
    pub(crate) fn set_last_external_token(
        &mut self,
        version: Version,
        token: Subtree,
        arena: &mut Arena,
    ) {
        token.retain(arena);
        let old = std::mem::replace(&mut self.heads.at_mut(version).last_external_token, token);
        old.release(arena);
    }

    /// `ts_stack_error_cost`.
    pub(crate) fn error_cost(&self, version: Version) -> u32 {
        let node = self.top(version);
        let is_new_error = node.state == ERROR_STATE && node.first.subtree.is_null();
        if self.heads.at(version).status == Status::Paused || is_new_error {
            node.error_cost + ERROR_COST_PER_RECOVERY
        } else {
            node.error_cost
        }
    }

    /// `ts_stack_node_count_since_error`.
    pub(crate) fn node_count_since_error(&mut self, version: Version) -> u32 {
        let count = self.top(version).node_count;
        let head = self.heads.at_mut(version);
        head.node_count_at_last_error = head.node_count_at_last_error.min(count);
        count - head.node_count_at_last_error
    }

    /// See [`Node::lex_state`].
    #[inline]
    pub(crate) fn lex_state(&self, version: Version) -> Option<TSStateId> {
        Some(self.top(version).lex_state).filter(|&state| state != 0)
    }

    pub(crate) fn set_lex_state(&mut self, version: Version, state: Option<TSStateId>) {
        let index = self.known_index(self.heads.at(version).node);
        self.nodes.at_mut(index).lex_state = state.unwrap_or(0);
    }

    /// The symbol of the last subtree that is no extra, or 0, and the state
    /// before it.
    pub(crate) fn before_top(&self, version: Version) -> (TSSymbol, TSStateId) {
        self.before_node(self.heads.at(version).node)
    }

    /// As [`Self::before_top`], for the node that [`Self::linear_entries`]
    /// found.
    pub(crate) fn before_node(&self, number: u32) -> (TSSymbol, TSStateId) {
        let mut number = number;
        loop {
            let tree;
            if number & FLAT != 0 {
                tree = self.flat.at((number & !FLAT) as usize).tree;
                number = number.wrapping_sub(1);
            } else {
                let first = self.nodes.at(number as usize).first;
                (tree, number) = (first.subtree, first.node);
            }
            if tree.is_null() {
                return (0, 0);
            }
            if !tree.is_extra() {
                return (tree.symbol(), self.place(number).1);
            }
        }
    }

    /// Note that there were other versions when the first token of the subtree
    /// on top was shifted.
    pub(crate) fn mark_rival(&mut self, version: Version) {
        let index = self.known_index(self.heads.at(version).node);
        self.nodes.at_mut(index).first.is_rival = true;
    }

    /// Note that other versions, which are gone, looked at the text up to
    /// `reach`. So what is on top of the only version depends on that too.
    pub(crate) fn extend_lookahead(&mut self, reach: u32, arena: &mut Arena) {
        let mut number = self.heads.at(0).node;
        loop {
            let index = self.index(number, arena);
            let end = self.nodes.at(index).position.bytes;
            let link_count = usize::from(self.nodes.at(index).link_count);
            if end >= reach || link_count == 0 {
                return;
            }
            for place in 0..link_count {
                let link = self.nodes.at_mut(index).link_mut(place);
                link.subtree = link.subtree.reaching(reach, end, arena);
            }
            // A reduction does not take the extras on top.
            let first = self.nodes.at(index).first;
            if first.subtree.is_null() || !first.subtree.is_extra() {
                return;
            }
            number = first.node;
        }
    }

    /// As [`Self::mark_rival`], for what is on the stack of the only version and
    /// begins behind `low`. Other versions, which are gone, made nodes from there on. Whether
    /// they could do so depends on what was on the stack below.
    pub(crate) fn mark_rivals(&mut self, low: u32) {
        // Mostly there is only one way down.
        let Some(number) = self.mark_entries(self.heads.at(0).node, low) else {
            return;
        };
        let mut pending = vec![number];
        let mut seen = HashSet::new();
        while let Some(number) = pending.pop() {
            if !seen.insert(number) {
                continue;
            }
            let node = self.known_index(number);
            for index in 0..usize::from(self.nodes.at(node).link_count) {
                let below = self.nodes.at(node).link(index).node;
                if self.is_behind(below, low) {
                    self.nodes.at_mut(node).link_mut(index).is_rival = true;
                    pending.extend(self.mark_entries(below, low));
                }
            }
        }
    }

    /// The part of [`Self::mark_rivals`] from this node down to the first one
    /// with several links, which it returns.
    fn mark_entries(&mut self, number: u32, low: u32) -> Option<u32> {
        let mut number = number;
        loop {
            let node = self.flat_node(number);
            let below = match node {
                Some(node) => match self.nodes.at(node).link_count {
                    0 => return None,
                    1 => self.nodes.at(node).first.node,
                    _ => return Some(number),
                },
                // An entry of the flat stack. The first one has a node.
                None => number - 1,
            };
            if !self.is_behind(below, low) {
                return None;
            }
            if let Some(node) = node {
                self.nodes.at_mut(node).first.is_rival = true;
            }
            if number & FLAT != 0 {
                self.flat.at_mut((number & !FLAT) as usize).is_rival = true;
            }
            number = below;
        }
    }

    /// Whether what is above this node begins behind `low`. An empty node can be
    /// between the two.
    #[inline]
    fn is_behind(&self, number: u32, low: u32) -> bool {
        let position = self.place(number).0.bytes;
        position > low
            || position == low
                && match self.flat_node(number) {
                    Some(node) => (self.nodes.at(node).links())
                        .any(|link| self.place(link.node).0.bytes == low),
                    None => {
                        let index = number & !FLAT;
                        index > 0 && self.place(number - 1).0.bytes == low
                    }
                }
    }

    /// The index of a node, or `None` for a flat entry that has none.
    fn flat_node(&self, number: u32) -> Option<usize> {
        if number & FLAT == 0 {
            return Some(number as usize);
        }
        let node = self.flat_nodes.get((number & !FLAT) as usize).copied();
        node.filter(|&node| node != NONE).map(|node| node as usize)
    }

    /// `ts_stack_push`. Takes over the reference to the subtree.
    pub(crate) fn push(
        &mut self,
        version: Version,
        subtree: Subtree,
        is_pending: bool,
        state: TSStateId,
    ) {
        let mut end = self.top(version).position;
        if !subtree.is_null() {
            end = end.plus(subtree.total_size());
        }
        let node = self.new_node(self.heads.at(version).node, subtree, end, is_pending, state);
        let head = self.heads.at_mut(version);
        if subtree.is_null() {
            head.node_count_at_last_error = self.nodes.at(node as usize).node_count;
        }
        head.node = node;
    }

    /// The subtree above the next node and the number of that node, if there is
    /// only one link. It makes no node for an entry of the flat stack.
    #[inline]
    fn only_link(&self, number: u32) -> Option<(Subtree, u32)> {
        let index = if number & FLAT == 0 {
            number
        } else {
            let index = number & !FLAT;
            if index == 0 {
                return None;
            }
            match self.flat_nodes.get(index as usize) {
                Some(&node) if node != NONE => node,
                _ => return Some((self.flat.at(index as usize).tree, number - 1)),
            }
        };
        let node = self.nodes.at(index as usize);
        (node.link_count == 1).then_some((node.first.subtree, node.first.node))
    }

    /// `ts_stack_pop_count`.
    pub(crate) fn pop_count(
        &mut self,
        version: Version,
        goal: u32,
        arena: &mut Arena,
    ) -> Vec<Slice> {
        // Mostly there is only one way down.
        let mut subtrees = self.empty_list();
        let mut number = self.heads.at(version).node;
        let mut count = 0;
        while count < goal {
            let Some((tree, next)) = self.only_link(number) else {
                break;
            };
            if tree.is_null() {
                count += 1;
            } else {
                subtrees.push(tree);
                count += u32::from(!tree.is_extra());
            }
            number = next;
        }
        if count == goal {
            for tree in &subtrees {
                tree.retain(arena);
            }
            subtrees.reverse();
            self.index(number, arena);
            let mut slices = std::mem::take(&mut self.spare_slices);
            self.add_slice(&mut slices, version, number, subtrees, arena);
            return slices;
        }
        let slices = self.pop_after_fork(version, number, goal - count, &subtrees, arena);
        self.recycle(subtrees);
        if let Some(slices) = slices {
            return slices;
        }
        self.walk(version, true, arena, |_, count, _, _| {
            if count == goal {
                Step::PopAndStop
            } else {
                Step::Continue
            }
        })
    }

    /// [`Self::pop_count`] if there is only one way down to the node `fork`, with
    /// the subtrees `above`, and one behind each of its links. None otherwise.
    fn pop_after_fork(
        &mut self,
        version: Version,
        fork: u32,
        goal: u32,
        above: &[Subtree],
        arena: &mut Arena,
    ) -> Option<Vec<Slice>> {
        let fork = self.index(fork, arena);
        let mut ways = std::mem::take(&mut self.walks);
        let mut is_known = self.nodes.at(fork).link_count > 1;
        for index in 0..usize::from(self.nodes.at(fork).link_count) {
            let link = self.nodes.at(fork).link(index);
            let mut subtrees = self.spare.pop().unwrap_or_default();
            subtrees.extend_from_slice(above);
            let (mut tree, mut node, mut count, mut steps) = (link.subtree, link.node, 0, 1);
            loop {
                if tree.is_null() {
                    count += 1;
                } else {
                    subtrees.push(tree);
                    count += u32::from(!tree.is_extra());
                }
                if count == goal {
                    break;
                }
                let Some(next) = self.only_link(node) else {
                    is_known = false;
                    break;
                };
                (tree, node) = next;
                steps += 1;
            }
            ways.push(Walk {
                node,
                subtree_count: steps,
                is_pending: false,
                subtrees,
            });
            if !is_known {
                break;
            }
        }
        if !is_known {
            for way in ways.drain(..) {
                self.recycle(way.subtrees);
            }
            self.walks = ways;
            return None;
        }
        // C goes down all ways at the same time, so a shorter one is done first.
        if !ways.is_sorted_by_key(|way| way.subtree_count) {
            ways.sort_by_key(|way| way.subtree_count);
        }
        let mut slices = std::mem::take(&mut self.spare_slices);
        for mut way in ways.drain(..) {
            for tree in &way.subtrees {
                tree.retain(arena);
            }
            way.subtrees.reverse();
            self.index(way.node, arena);
            self.add_slice(&mut slices, version, way.node, way.subtrees, arena);
        }
        self.walks = ways;
        Some(slices)
    }

    /// `ts_stack_pop_pending`.
    pub(crate) fn pop_pending(&mut self, version: Version, arena: &mut Arena) -> Vec<Slice> {
        let mut slices = self.walk(version, true, arena, |_, count, is_pending, _| {
            if count == 0 {
                Step::Continue
            } else if is_pending {
                Step::PopAndStop
            } else {
                Step::Stop
            }
        });
        if let Some(first) = slices.first().map(|slice| slice.version) {
            self.renumber_version(first, version, arena);
            // The head of the first one moved, and those behind it moved up.
            for slice in &mut slices {
                if slice.version == first {
                    slice.version = version;
                } else {
                    slice.version -= 1;
                }
            }
        }
        slices
    }

    /// `ts_stack_pop_error`.
    pub(crate) fn pop_error(&mut self, version: Version, arena: &mut Arena) -> Vec<Subtree> {
        let has_error = (self.top(version).links())
            .any(|link| !link.subtree.is_null() && link.subtree.is_error());
        if !has_error {
            return Vec::new();
        }
        let mut found = false;
        let mut slices = self.walk(version, true, arena, |_, _, _, subtrees| {
            let Some(first) = subtrees.first() else {
                return Step::Continue;
            };
            if !found && first.is_error() {
                found = true;
                Step::PopAndStop
            } else {
                Step::Stop
            }
        });
        let slice = slices.pop();
        self.recycle_slices(slices);
        slice.map_or_else(Vec::new, |slice| {
            self.renumber_version(slice.version, version, arena);
            slice.subtrees
        })
    }

    /// `ts_stack_pop_all`.
    pub(crate) fn pop_all(&mut self, version: Version, arena: &mut Arena) -> Vec<Slice> {
        // Mostly there is only one way down. A node for each entry of a deep
        // stack would take much memory.
        let mut subtrees = self.empty_list();
        let mut number = self.heads.at(version).node;
        while let Some((tree, next)) = self.only_link(number) {
            if !tree.is_null() {
                subtrees.push(tree);
            }
            number = next;
        }
        let index = self.index(number, arena);
        if self.nodes.at(index).link_count == 0 {
            for tree in &subtrees {
                tree.retain(arena);
            }
            subtrees.reverse();
            let mut slices = std::mem::take(&mut self.spare_slices);
            self.add_slice(&mut slices, version, number, subtrees, arena);
            return slices;
        }
        self.recycle(subtrees);
        self.walk(version, true, arena, |node, _, _, _| {
            if node.link_count == 0 {
                Step::Pop
            } else {
                Step::Continue
            }
        })
    }

    /// `ts_stack_record_summary`.
    pub(crate) fn record_summary(&mut self, version: Version, max_depth: u32, arena: &mut Arena) {
        let mut summary: Vec<SummaryEntry> = Vec::new();
        let slices = self.walk(version, false, arena, |node, depth, _, _| {
            if depth > max_depth {
                return Step::Stop;
            }
            let is_known = (summary.iter().rev())
                .take_while(|entry| entry.depth >= depth)
                .any(|entry| entry.depth == depth && entry.state == node.state);
            if !is_known {
                summary.push(SummaryEntry {
                    position: node.position,
                    depth,
                    state: node.state,
                });
            }
            Step::Continue
        });
        self.recycle_slices(slices);
        self.heads.at_mut(version).summary = Some(summary);
    }

    /// `ts_stack_get_summary`, one entry of it.
    pub(crate) fn summary_entry(&self, version: Version, index: usize) -> Option<SummaryEntry> {
        self.heads.at(version).summary.as_ref()?.get(index).copied()
    }

    /// `ts_stack_dynamic_precedence`.
    pub(crate) fn dynamic_precedence(&self, version: Version) -> i32 {
        self.top(version).dynamic_precedence
    }

    /// `ts_stack_has_advanced_since_error`.
    pub(crate) fn has_advanced_since_error(&mut self, version: Version, arena: &mut Arena) -> bool {
        let last_count = self.heads.at(version).node_count_at_last_error;
        let number = self.heads.at(version).node;
        if number == NONE {
            return self.has_flat_advanced(last_count);
        }
        let mut index = self.index(number, arena);
        if let Some(has_advanced) = self.has_segment_advanced(index, last_count) {
            return has_advanced;
        }
        loop {
            let node = self.nodes.at(index);
            let tree = node.first.subtree;
            if node.link_count == 0 || tree.is_null() {
                return false;
            }
            if tree.total_bytes() > 0 {
                return true;
            }
            if node.node_count <= last_count || tree.error_cost() != 0 {
                return false;
            }
            index = self.index(node.first.node, arena);
        }
    }

    /// The same for the segment above the node, which can be empty. None if what
    /// is below decides.
    fn has_segment_advanced(&self, index: usize, last_count: u32) -> Option<bool> {
        let below = self.nodes.at(index);
        let trees = || self.segment.iter().skip(1).map(|entry| entry.tree);
        let costs = trees().map(Subtree::error_cost);
        if costs.fold(below.error_cost, u32::wrapping_add) == 0 {
            return Some(true);
        }
        let counts = trees().map(node_count);
        let mut count = counts.fold(below.node_count, u32::wrapping_add);
        for tree in trees().rev() {
            if tree.total_bytes() > 0 {
                return Some(true);
            }
            if count <= last_count || tree.error_cost() != 0 {
                return Some(false);
            }
            count = count.wrapping_sub(node_count(tree));
        }
        None
    }

    /// The same while the stack is flat.
    fn has_flat_advanced(&mut self, last_count: u32) -> bool {
        self.sums.truncate(self.lowest);
        self.sum_up(self.flat.len() - 1);
        self.lowest = self.flat.len();
        if (self.sums.last()).is_none_or(|sums| sums.error_cost == 0) {
            return true;
        }
        for (entry, sums) in self.flat.iter().zip(self.sums.iter()).skip(1).rev() {
            if entry.tree.total_bytes() > 0 {
                return true;
            }
            if sums.node_count <= last_count || entry.tree.error_cost() != 0 {
                return false;
            }
        }
        false
    }

    /// `ts_stack_remove_version`.
    pub(crate) fn remove_version(&mut self, version: Version, arena: &mut Arena) {
        let head = self.heads.remove(version);
        self.delete_head(head, arena);
    }

    /// `ts_stack_renumber_version`.
    pub(crate) fn renumber_version(&mut self, from: Version, to: Version, arena: &mut Arena) {
        if from == to {
            return;
        }
        let mut source = self.heads.remove(from);
        let target = self.heads.at_mut(to);
        if source.summary.is_none() {
            source.summary = target.summary.take();
        }
        let old = std::mem::replace(target, source);
        self.delete_head(old, arena);
    }

    /// `ts_stack_swap_versions`.
    pub(crate) fn swap_versions(&mut self, first: Version, second: Version) {
        self.heads.swap(first, second);
    }

    /// `ts_stack_copy_version`.
    pub(crate) fn copy_version(&mut self, version: Version, arena: &mut Arena) -> Version {
        let head = self.heads.at(version);
        let copy = Head {
            node: head.node,
            node_count_at_last_error: head.node_count_at_last_error,
            last_external_token: head.last_external_token,
            lookahead_when_paused: head.lookahead_when_paused,
            summary: None,
            status: head.status,
        };
        copy.last_external_token.retain(arena);
        self.retain_node(copy.node);
        self.heads.push(copy);
        self.heads.len() - 1
    }

    /// `ts_stack_merge`.
    pub(crate) fn merge(&mut self, first: Version, second: Version, arena: &mut Arena) -> bool {
        if !self.can_merge(first, second) {
            return false;
        }
        self.merge_links(first, second, arena);
        self.remove_version(second, arena);
        true
    }

    fn merge_links(&mut self, first: Version, second: Version, arena: &mut Arena) {
        let (target, source) = (self.heads.at(first).node, self.heads.at(second).node);
        let source = self.known_index(source);
        for index in 0..usize::from(self.nodes.at(source).link_count) {
            let link = self.nodes.at(source).link(index);
            self.add_link(target, link, arena);
        }
        let node = self.nodes.at(self.known_index(target));
        if node.state == ERROR_STATE {
            self.heads.at_mut(first).node_count_at_last_error = node.node_count;
        }
    }

    /// `ts_stack_can_merge`.
    pub(crate) fn can_merge(&self, first: Version, second: Version) -> bool {
        let (head1, head2) = (self.heads.at(first), self.heads.at(second));
        let (node1, node2) = (self.top(first), self.top(second));
        head1.status == Status::Active
            && head2.status == Status::Active
            && node1.is_like(node2)
            && (head1.last_external_token).scanner_state_eq(head2.last_external_token)
    }

    /// `ts_stack_halt`.
    pub(crate) fn halt(&mut self, version: Version) {
        self.heads.at_mut(version).status = Status::Halted;
    }

    /// Halts a version whose new node was merged into another version by
    /// [`Self::put_node`]. C halts the version as it was before the reduction.
    /// Error recovery looks at the state and the position of all versions, also
    /// of halted ones. The position is the same, and `state` is the one before.
    /// Nothing else of a halted version is read until it is removed.
    pub(crate) fn halt_in(&mut self, version: Version, state: TSStateId) {
        // Only this version has the new node: merging shares the links only.
        let top = self.known_index(self.heads.at(version).node);
        self.nodes.at_mut(top).state = state;
        self.halt(version);
    }

    /// `ts_stack_pause`. Takes over the reference to the subtree.
    pub(crate) fn pause(&mut self, version: Version, lookahead: Subtree) {
        let count = self.top(version).node_count;
        let head = self.heads.at_mut(version);
        head.status = Status::Paused;
        head.lookahead_when_paused = lookahead;
        head.node_count_at_last_error = count;
    }

    /// `ts_stack_resume`.
    pub(crate) fn resume(&mut self, version: Version) -> Subtree {
        let head = self.heads.at_mut(version);
        head.status = Status::Active;
        std::mem::take(&mut head.lookahead_when_paused)
    }

    /// `ts_stack_is_active`.
    pub(crate) fn is_active(&self, version: Version) -> bool {
        self.heads.at(version).status == Status::Active
    }

    /// `ts_stack_is_halted`.
    pub(crate) fn is_halted(&self, version: Version) -> bool {
        self.heads.at(version).status == Status::Halted
    }

    /// `ts_stack_is_paused`.
    pub(crate) fn is_paused(&self, version: Version) -> bool {
        self.heads.at(version).status == Status::Paused
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, MAX_LINK_COUNT, Stack, Step};
    use crate::abi::{TSSymbol, TSSymbolMetadata};
    use crate::arena::Arena;
    use crate::length::Length;
    use crate::subtree::{Leaf, Subtree, flag};

    fn leaf(arena: &mut Arena, symbol: TSSymbol) -> Subtree {
        let leaf = Leaf {
            symbol,
            padding: Length::ZERO,
            size: Length::new(1, 0, 1),
            lookahead_bytes: 1,
            parse_state: 1,
            flags: 0,
        };
        let metadata = TSSymbolMetadata {
            visible: true,
            named: true,
            supertype: false,
        };
        Subtree::new_leaf(arena, leaf, metadata)
    }

    /// Two versions at the same place, in the states 5 and 6.
    fn two_versions(arena: &mut Arena) -> Stack {
        let mut stack = Stack::new();
        stack.copy_version(0, arena);
        for (version, state) in [(0, 5), (1, 6)] {
            let tree = leaf(arena, 2);
            stack.push(version, tree, false, state);
        }
        stack
    }

    fn versions(stack: &Stack) -> Vec<(u16, u32, bool, u8)> {
        (0..stack.version_count())
            .map(|version| {
                let links = stack.top(version).link_count;
                assert!(usize::from(links) <= MAX_LINK_COUNT);
                let (state, position) = (stack.state(version), stack.position(version));
                let links = if stack.is_active(version) {
                    links as u8
                } else {
                    0
                };
                (state, position.bytes, stack.is_active(version), links)
            })
            .collect()
    }

    /// A file of a million brackets has a stack as deep.
    #[test]
    fn the_end_of_a_deep_stack_makes_no_nodes() {
        let arena = &mut Arena::default();
        let mut stack = Stack::new();
        assert!(stack.flatten(arena));
        for count in 1..=1000 {
            let tree = leaf(arena, 2);
            stack.flat.push(Entry {
                tree,
                end: Length::new(count, 0, count),
                state: 5,
                is_extra: false,
                is_pending: false,
                is_rival: false,
            });
        }
        stack.unflatten(arena);
        let slices = stack.pop_all(0, arena);
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].subtrees.len(), 1000);
        assert!(stack.nodes.len() < 10);
    }

    /// Two ways lead to the top, and nodes stand on it. A segment above them
    /// takes what it needs, but nothing that has two ways down.
    #[test]
    fn a_segment_ends_where_there_are_two_ways_down() {
        let arena = &mut Arena::default();
        let mut stack = two_versions(arena);
        for version in [0, 1] {
            let tree = leaf(arena, 3 + version as u16);
            stack.push(version, tree, false, 7);
        }
        assert!(stack.merge(0, 1, arena));
        for state in [8, 9] {
            let tree = leaf(arena, 3);
            stack.push(0, tree, false, state);
        }
        let count = stack.node_count_since_error(0);
        assert!(!stack.flatten(arena));

        stack.begin_segment(arena);
        assert!(stack.has_in_segment(1, arena));
        let states: Vec<_> = stack.segment.iter().map(|entry| entry.state).collect();
        assert_eq!(states, [8, 9]);
        let tree = leaf(arena, 5);
        stack.segment.push(Entry {
            tree,
            end: Length::new(5, 0, 5),
            state: 10,
            is_extra: false,
            is_pending: false,
            is_rival: true,
        });
        assert!(stack.has_in_segment(3, arena));
        assert!(!stack.has_in_segment(4, arena));
        assert!(stack.has_advanced_since_error(0, arena));
        stack.end_segment();

        assert_eq!(stack.segment.len(), 1);
        assert_eq!((stack.state(0), stack.position(0).bytes), (10, 5));
        assert_eq!(stack.node_count_since_error(0), count + 1);
        let slices = stack.pop_count(0, 4, arena);
        assert_eq!(slices.len(), 2);
        for slice in &slices {
            for tree in &slice.subtrees {
                tree.release(arena);
            }
        }
        stack.clear(arena);
    }

    /// The two links of the top lead down over different numbers of extras. The
    /// short way gives the same slices in the same order as the general one.
    #[test]
    fn a_pop_behind_a_fork_is_like_the_general_one() {
        let arena = &mut Arena::default();
        for extras in [[0, 0], [2, 0], [0, 2], [1, 1]] {
            let mut stack = two_versions(arena);
            for (version, count) in extras.into_iter().enumerate() {
                for _ in 0..count {
                    let tree = leaf(arena, 4);
                    // SAFETY: `make_mut` gives the only reference.
                    let tree = unsafe { tree.make_mut(arena).with_flag(flag::EXTRA, true) };
                    stack.push(version, tree, false, 5 + version as u16);
                }
                // Both ways end at the same place.
                let rest = Leaf {
                    symbol: 3 + version as u16,
                    padding: Length::new(2 - count, 0, 2 - count),
                    size: Length::new(1, 0, 1),
                    lookahead_bytes: 1,
                    parse_state: 1,
                    flags: 0,
                };
                let metadata = TSSymbolMetadata {
                    visible: true,
                    named: true,
                    supertype: false,
                };
                let tree = Subtree::new_leaf(arena, rest, metadata);
                stack.push(version, tree, false, 7);
            }
            assert!(stack.merge(0, 1, arena));
            let tree = leaf(arena, 2);
            stack.push(0, tree, false, 8);

            let expected = stack.walk(0, true, arena, |_, count, _, _| {
                if count == 3 {
                    Step::PopAndStop
                } else {
                    Step::Continue
                }
            });
            let (above, fork) = stack.only_link(stack.heads.at(0).node).expect("one link");
            let slices = (stack.pop_after_fork(0, fork, 2, &[above], arena)).expect("two ways");
            assert_eq!((slices.len(), expected.len()), (2, 2));
            for (slice, expected) in slices.iter().zip(&expected) {
                assert!(slice.subtrees == expected.subtrees);
                let node = |version| stack.heads.at(version).node;
                assert_eq!(node(slice.version), node(expected.version));
            }
            for slice in slices.iter().chain(&expected) {
                for tree in &slice.subtrees {
                    tree.release(arena);
                }
            }
            stack.clear(arena);
        }
    }

    /// A reduction of one subtree changes the node in place, but not one that
    /// another version has too.
    #[test]
    fn a_reduction_of_one_subtree_changes_only_an_own_node() {
        let arena = &mut Arena::default();
        let mut stack = two_versions(arena);
        stack.copy_version(0, arena);
        assert!(stack.own_top(0).is_none());
        stack.remove_version(2, arena);

        let (mut entry, below) = stack.own_top(0).expect("only this version has it");
        assert_eq!((entry.state, entry.end.bytes), (5, 1));
        entry.tree.release(arena);
        entry.tree = leaf(arena, 3);
        entry.state = 9;
        assert!(!stack.change_top(0, entry, arena));
        assert_eq!(stack.own_top(0).map(|(_, below)| below), Some(below));

        let (mut entry, _) = stack.own_top(0).expect("only this version has it");
        entry.tree.release(arena);
        entry.tree = leaf(arena, 4);
        entry.state = 6;
        assert!(stack.change_top(0, entry, arena));
        stack.halt_in(0, 9);
        assert_eq!(versions(&stack), [(9, 1, false, 0), (6, 1, true, 2)]);
        stack.clear(arena);
    }

    /// A reduction whose result goes into another version leaves a halted
    /// version, and error recovery compares the state of that one too. So it has
    /// to be the state before the reduction, as in `ts_parser__reduce`.
    #[test]
    fn a_merged_reduction_in_place_is_like_the_one_of_c() {
        let arena = &mut Arena::default();

        let mut expected = two_versions(arena);
        let slices = expected.pop_count(1, 1, arena);
        assert_eq!(slices.len(), 1);
        for tree in &slices[0].subtrees {
            tree.release(arena);
        }
        let tree = leaf(arena, 3);
        expected.push(2, tree, false, 5);
        assert!(expected.merge(0, 2, arena));
        expected.halt(1);

        let mut stack = two_versions(arena);
        let mut entries: Vec<Entry> = Vec::new();
        let state = stack.state(1);
        let below = (stack.linear_entries(1, 1, &mut entries, arena)).expect("one way down");
        stack.take_entries(1, &entries, arena);
        for entry in &mut entries {
            entry.tree.release(arena);
            entry.tree = leaf(arena, 3);
            entry.state = 5;
        }
        assert!(stack.put_node(1, below, &entries, 1, arena));
        stack.halt_in(1, state);

        assert_eq!(versions(&stack), versions(&expected));
        assert_eq!(versions(&stack), [(5, 1, true, 2), (6, 1, false, 0)]);
        stack.clear(arena);
        expected.clear(arena);
    }
}
