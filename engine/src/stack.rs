//! The parse stack while several readings of the text are open, as in
//! Tree-sitter's `stack.c`.
//!
//! Each reading, a version, has a head that points to its top node. Versions
//! share the nodes below the place where they parted.

use crate::abi::{SYM_ERROR_REPEAT, TSStateId};
use crate::arena::Arena;
use crate::length::Length;
use crate::subtree::{ERROR_COST_PER_RECOVERY, Subtree};

/// The state in which the parser skips tokens.
pub(crate) const ERROR_STATE: TSStateId = 0;
const MAX_LINK_COUNT: usize = 8;
const MAX_ITERATOR_COUNT: usize = 64;
/// No node.
const NONE: u32 = u32::MAX;

/// The index of a head.
pub(crate) type Version = usize;

/// `StackLink`. The link owns one reference to the node and one to the
/// subtree.
#[derive(Clone, Copy)]
struct Link {
    node: u32,
    is_pending: bool,
    subtree: Subtree,
}

const NO_LINK: Link = Link {
    node: NONE,
    is_pending: false,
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
    more: [Link; MAX_LINK_COUNT - 1],
}

impl Node {
    fn link(&self, index: usize) -> Link {
        if index == 0 {
            self.first
        } else {
            self.more[index - 1]
        }
    }

    fn link_mut(&mut self, index: usize) -> &mut Link {
        if index == 0 {
            &mut self.first
        } else {
            &mut self.more[index - 1]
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

/// `Stack`.
pub(crate) struct Stack {
    heads: Vec<Head>,
    nodes: Vec<Node>,
    free: Vec<u32>,
    walks: Vec<Walk>,
    /// Empty vectors, kept for their memory.
    spare: Vec<Vec<Subtree>>,
    spare_slices: Vec<Slice>,
    base: u32,
}

/// `stack__subtree_node_count`.
fn node_count(tree: Subtree) -> u32 {
    tree.visible_descendant_count()
        + u32::from(tree.is_visible())
        + u32::from(tree.symbol() == SYM_ERROR_REPEAT)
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
        let mut stack = Self {
            heads: Vec::with_capacity(4),
            nodes: Vec::new(),
            free: Vec::new(),
            walks: Vec::new(),
            spare: Vec::new(),
            spare_slices: Vec::new(),
            base: 0,
        };
        stack.base = stack.new_node(NONE, Subtree::NULL, false, 1);
        stack.push_base_head();
        stack
    }

    fn push_base_head(&mut self) {
        self.nodes[self.base as usize].ref_count += 1;
        self.heads.push(Head {
            node: self.base,
            node_count_at_last_error: 0,
            last_external_token: Subtree::NULL,
            lookahead_when_paused: Subtree::NULL,
            summary: None,
            status: Status::Active,
        });
    }

    /// `ts_stack_clear`.
    pub(crate) fn clear(&mut self, arena: &mut Arena) {
        while let Some(head) = self.heads.pop() {
            self.delete_head(head, arena);
        }
        self.push_base_head();
    }

    /// An empty vector, with memory if possible.
    pub(crate) fn empty_list(&mut self) -> Vec<Subtree> {
        self.spare.pop().unwrap_or_default()
    }

    /// Keep the memory of a vector.
    pub(crate) fn recycle(&mut self, mut list: Vec<Subtree>) {
        list.clear();
        self.spare.push(list);
    }

    /// Keep the memory of the result of a pop.
    pub(crate) fn recycle_slices(&mut self, mut slices: Vec<Slice>) {
        while let Some(slice) = slices.pop() {
            self.recycle(slice.subtrees);
        }
        self.spare_slices = slices;
    }

    fn top(&self, version: Version) -> &Node {
        &self.nodes[self.heads[version].node as usize]
    }

    /// `stack_node_new`. Takes over the references to both.
    fn new_node(
        &mut self,
        previous: u32,
        subtree: Subtree,
        is_pending: bool,
        state: TSStateId,
    ) -> u32 {
        let index = self.free.pop().unwrap_or_else(|| {
            self.nodes.push(Node {
                first: NO_LINK,
                position: Length::ZERO,
                ref_count: 0,
                error_cost: 0,
                node_count: 0,
                dynamic_precedence: 0,
                link_count: 0,
                state: 0,
                more: [NO_LINK; MAX_LINK_COUNT - 1],
            });
            self.nodes.len() as u32 - 1
        });
        let (mut position, mut error_cost, mut count, mut dynamic) = (Length::ZERO, 0u32, 0u32, 0);
        if previous != NONE {
            let before = &self.nodes[previous as usize];
            position = before.position;
            error_cost = before.error_cost;
            count = before.node_count;
            dynamic = before.dynamic_precedence;
            if !subtree.is_null() {
                position = position.plus(subtree.total_size());
                error_cost = error_cost.wrapping_add(subtree.error_cost());
                count = count.wrapping_add(node_count(subtree));
                dynamic += subtree.dynamic_precedence();
            }
        }
        let node = &mut self.nodes[index as usize];
        node.first = Link {
            node: previous,
            is_pending,
            subtree,
        };
        node.position = position;
        node.ref_count = 1;
        node.error_cost = error_cost;
        node.node_count = count;
        node.dynamic_precedence = dynamic;
        node.link_count = u16::from(previous != NONE);
        node.state = state;
        index
    }

    /// `stack_node_release`.
    fn release_node(&mut self, index: u32, arena: &mut Arena) {
        let mut index = index;
        while index != NONE {
            let node = &mut self.nodes[index as usize];
            node.ref_count -= 1;
            if node.ref_count > 0 {
                return;
            }
            let (count, first) = (node.link_count, node.first);
            for other in 1..usize::from(count) {
                let link = self.nodes[index as usize].link(other);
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
    fn last_external_token_before(&self, index: u32) -> Subtree {
        let mut node = &self.nodes[index as usize];
        while node.link_count > 0 {
            if has_external(node.first.subtree) {
                return node.first.subtree.last_external_token();
            }
            node = &self.nodes[node.first.node as usize];
        }
        Subtree::NULL
    }

    /// `stack_node_add_link`.
    fn add_link(&mut self, target: u32, link: Link, arena: &mut Arena) {
        if link.node == target {
            return;
        }
        let from = &self.nodes[link.node as usize];
        let link_precedence = from.dynamic_precedence + precedence(link.subtree);
        for index in 0..usize::from(self.nodes[target as usize].link_count) {
            let existing = self.nodes[target as usize].link(index);
            if !is_equivalent(existing.subtree, link.subtree) {
                continue;
            }
            // Two links between the same nodes: keep the better one.
            if existing.node == link.node {
                if precedence(link.subtree) > precedence(existing.subtree) {
                    link.subtree.retain(arena);
                    existing.subtree.release(arena);
                    let node = &mut self.nodes[target as usize];
                    node.link_mut(index).subtree = link.subtree;
                    node.dynamic_precedence = link_precedence;
                }
                return;
            }
            let ours = &self.nodes[existing.node as usize];
            let theirs = &self.nodes[link.node as usize];
            if ours.state == theirs.state
                && ours.position.bytes == theirs.position.bytes
                && ours.error_cost == theirs.error_cost
                && (!has_external(existing.subtree) && !has_external(link.subtree)
                    || (self.last_external_token_before(existing.node))
                        .scanner_state_eq(self.last_external_token_before(link.node)))
            {
                for other in 0..usize::from(theirs.link_count) {
                    let link = self.nodes[link.node as usize].link(other);
                    self.add_link(existing.node, link, arena);
                }
                // The walk may have changed the precedence of that node.
                let from = &self.nodes[link.node as usize];
                let link_precedence = from.dynamic_precedence + precedence(link.subtree);
                let node = &mut self.nodes[target as usize];
                node.dynamic_precedence = node.dynamic_precedence.max(link_precedence);
                return;
            }
        }
        let count = usize::from(self.nodes[target as usize].link_count);
        if count == MAX_LINK_COUNT {
            return;
        }
        let from = &mut self.nodes[link.node as usize];
        from.ref_count += 1;
        let mut new_count = from.node_count;
        if !link.subtree.is_null() {
            link.subtree.retain(arena);
            new_count = new_count.wrapping_add(node_count(link.subtree));
        }
        let node = &mut self.nodes[target as usize];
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
        let same = (slices.iter()).rposition(|slice| self.heads[slice.version].node == node);
        if let Some(index) = same {
            let version = slices[index].version;
            slices.insert(index + 1, Slice { subtrees, version });
            return;
        }
        let head = &self.heads[original];
        let head = Head {
            node,
            node_count_at_last_error: head.node_count_at_last_error,
            last_external_token: head.last_external_token,
            lookahead_when_paused: Subtree::NULL,
            summary: None,
            status: Status::Active,
        };
        head.last_external_token.retain(arena);
        self.nodes[node as usize].ref_count += 1;
        self.heads.push(head);
        let version = self.heads.len() - 1;
        slices.push(Slice { subtrees, version });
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
            node: self.heads[version].node,
            subtree_count: 0,
            is_pending: true,
            subtrees: self.empty_list(),
        };
        walks.push(first);
        while !walks.is_empty() {
            let mut index = 0;
            let mut size = walks.len();
            while index < size {
                let walk = &mut walks[index];
                let node_index = walk.node;
                let node = &self.nodes[node_index as usize];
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
                    self.add_slice(&mut slices, version, node_index, subtrees, arena);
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
                    let link = self.nodes[node_index as usize].link(link_index);
                    let target = if link_index == 0 {
                        index
                    } else {
                        if walks.len() >= MAX_ITERATOR_COUNT {
                            continue;
                        }
                        let mut subtrees = self.spare.pop().unwrap_or_default();
                        let walk = &walks[index];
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
                    let walk = &mut walks[target];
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
        self.heads[version].last_external_token
    }

    /// `ts_stack_set_last_external_token`.
    pub(crate) fn set_last_external_token(
        &mut self,
        version: Version,
        token: Subtree,
        arena: &mut Arena,
    ) {
        token.retain(arena);
        let old = std::mem::replace(&mut self.heads[version].last_external_token, token);
        old.release(arena);
    }

    /// `ts_stack_error_cost`.
    pub(crate) fn error_cost(&self, version: Version) -> u32 {
        let node = self.top(version);
        let is_new_error = node.state == ERROR_STATE && node.first.subtree.is_null();
        if self.heads[version].status == Status::Paused || is_new_error {
            node.error_cost + ERROR_COST_PER_RECOVERY
        } else {
            node.error_cost
        }
    }

    /// `ts_stack_node_count_since_error`.
    pub(crate) fn node_count_since_error(&mut self, version: Version) -> u32 {
        let count = self.top(version).node_count;
        let head = &mut self.heads[version];
        head.node_count_at_last_error = head.node_count_at_last_error.min(count);
        count - head.node_count_at_last_error
    }

    /// `ts_stack_push`. Takes over the reference to the subtree.
    pub(crate) fn push(
        &mut self,
        version: Version,
        subtree: Subtree,
        is_pending: bool,
        state: TSStateId,
    ) {
        let node = self.new_node(self.heads[version].node, subtree, is_pending, state);
        let head = &mut self.heads[version];
        if subtree.is_null() {
            head.node_count_at_last_error = self.nodes[node as usize].node_count;
        }
        head.node = node;
    }

    /// `ts_stack_pop_count`.
    pub(crate) fn pop_count(
        &mut self,
        version: Version,
        goal: u32,
        arena: &mut Arena,
    ) -> Vec<Slice> {
        self.walk(version, true, arena, |_, count, _, _| {
            if count == goal {
                Step::PopAndStop
            } else {
                Step::Continue
            }
        })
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
        self.heads[version].summary = Some(summary);
    }

    /// `ts_stack_get_summary`, one entry of it.
    pub(crate) fn summary_entry(&self, version: Version, index: usize) -> Option<SummaryEntry> {
        self.heads[version].summary.as_ref()?.get(index).copied()
    }

    /// `ts_stack_dynamic_precedence`.
    pub(crate) fn dynamic_precedence(&self, version: Version) -> i32 {
        self.top(version).dynamic_precedence
    }

    /// `ts_stack_has_advanced_since_error`.
    pub(crate) fn has_advanced_since_error(&self, version: Version) -> bool {
        let head = &self.heads[version];
        let mut node = self.top(version);
        if node.error_cost == 0 {
            return true;
        }
        while node.link_count > 0 && !node.first.subtree.is_null() {
            let tree = node.first.subtree;
            if tree.total_bytes() > 0 {
                return true;
            }
            if node.node_count <= head.node_count_at_last_error || tree.error_cost() != 0 {
                break;
            }
            node = &self.nodes[node.first.node as usize];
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
        let target = &mut self.heads[to];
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
        let head = &self.heads[version];
        let copy = Head {
            node: head.node,
            node_count_at_last_error: head.node_count_at_last_error,
            last_external_token: head.last_external_token,
            lookahead_when_paused: head.lookahead_when_paused,
            summary: None,
            status: head.status,
        };
        copy.last_external_token.retain(arena);
        self.nodes[copy.node as usize].ref_count += 1;
        self.heads.push(copy);
        self.heads.len() - 1
    }

    /// `ts_stack_merge`.
    pub(crate) fn merge(&mut self, first: Version, second: Version, arena: &mut Arena) -> bool {
        if !self.can_merge(first, second) {
            return false;
        }
        let (target, source) = (self.heads[first].node, self.heads[second].node);
        for index in 0..usize::from(self.nodes[source as usize].link_count) {
            let link = self.nodes[source as usize].link(index);
            self.add_link(target, link, arena);
        }
        let node = &self.nodes[target as usize];
        if node.state == ERROR_STATE {
            self.heads[first].node_count_at_last_error = node.node_count;
        }
        self.remove_version(second, arena);
        true
    }

    /// `ts_stack_can_merge`.
    pub(crate) fn can_merge(&self, first: Version, second: Version) -> bool {
        let (head1, head2) = (&self.heads[first], &self.heads[second]);
        let (node1, node2) = (self.top(first), self.top(second));
        head1.status == Status::Active
            && head2.status == Status::Active
            && node1.state == node2.state
            && node1.position.bytes == node2.position.bytes
            && node1.error_cost == node2.error_cost
            && (head1.last_external_token).scanner_state_eq(head2.last_external_token)
    }

    /// `ts_stack_halt`.
    pub(crate) fn halt(&mut self, version: Version) {
        self.heads[version].status = Status::Halted;
    }

    /// `ts_stack_pause`. Takes over the reference to the subtree.
    pub(crate) fn pause(&mut self, version: Version, lookahead: Subtree) {
        let count = self.top(version).node_count;
        let head = &mut self.heads[version];
        head.status = Status::Paused;
        head.lookahead_when_paused = lookahead;
        head.node_count_at_last_error = count;
    }

    /// `ts_stack_resume`.
    pub(crate) fn resume(&mut self, version: Version) -> Subtree {
        let head = &mut self.heads[version];
        head.status = Status::Active;
        std::mem::take(&mut head.lookahead_when_paused)
    }

    /// `ts_stack_is_active`.
    pub(crate) fn is_active(&self, version: Version) -> bool {
        self.heads[version].status == Status::Active
    }

    /// `ts_stack_is_halted`.
    pub(crate) fn is_halted(&self, version: Version) -> bool {
        self.heads[version].status == Status::Halted
    }

    /// `ts_stack_is_paused`.
    pub(crate) fn is_paused(&self, version: Version) -> bool {
        self.heads[version].status == Status::Paused
    }
}
