//! Runs a query on a tree.
//!
//! The results and their order are those of Tree-sitter's `TSQueryCursor`. Most
//! nodes of a tree change nothing: no pattern begins with them, and no state
//! waits for a node at their depth. The cursor tells them by a table for the
//! symbols and by [`Waiting`], and goes on at once.

use super::walk::{Move, Walker, has_field};
use super::*;
use crate::subtree::Subtree;

/// The progress callback comes after this much work, see `work_count`.
const WORK_PER_CALLBACK: u32 = 1000;
/// No list of captures, no match id.
const NO_ID: u32 = u32::MAX;
/// If a state can split forever, and no limit of captures ends that, a node can
/// split it this often. Tree-sitter never stops then.
const MAX_ENDLESS_SPLITS: usize = 64;

const WHOLE: TSRange = TSRange {
    start_point: TSPoint { row: 0, column: 0 },
    end_point: TSPoint {
        row: u32::MAX,
        column: u32::MAX,
    },
    start_byte: 0,
    end_byte: u32::MAX,
};

/// Facts about a [`State`]. The names are those of `QueryState`.
mod status {
    pub const SEEKING_IMMEDIATE_MATCH: u8 = 1;
    pub const HAS_IN_PROGRESS_ALTERNATIVES: u8 = 1 << 1;
    pub const DEAD: u8 = 1 << 2;
    pub const NEEDS_PARENT: u8 = 1 << 3;
    pub const SKIPPED_QUANTIFIER: u8 = 1 << 4;
}

/// `QueryState`: a match that is not complete, or one that nobody took yet.
#[derive(Clone, Copy)]
struct State {
    id: u32,
    /// List in the [`CapturePool`], or [`NO_ID`].
    captures: u32,
    /// Order among the finished states.
    order: u32,
    /// Number of captures that `ts_query_cursor_next_capture` returned.
    consumed: u32,
    /// Depth of the node that the next step can match, or `u32::MAX`.
    goal: u32,
    /// C has sixteen bits for it, and loses matches below.
    start_depth: u32,
    step: u16,
    pattern: u16,
    status: u8,
}

impl State {
    fn has(&self, flag: u8) -> bool {
        self.status & flag != 0
    }

    fn set(&mut self, flag: u8, on: bool) {
        self.status = (self.status & !flag) | (flag * u8::from(on));
    }

    fn set_step(&mut self, index: u16, steps: &[Step]) {
        self.step = index;
        let depth = step_at(steps, index).depth;
        self.goal = if depth == PATTERN_DONE {
            u32::MAX
        } else {
            // A pattern for a child of the root can begin above the root. No
            // node is there, and the largest number has a meaning.
            (self.start_depth)
                .saturating_add(depth.into())
                .min(u32::MAX - 1)
        };
    }

    fn is_done(&self) -> bool {
        self.goal == u32::MAX
    }

    /// The step that waits for a node.
    fn step<'a>(&self, query: &'a TSQuery) -> &'a Step {
        step_at(&query.steps, self.step)
    }

    /// Whether both can only be two readings of one match.
    fn is_sibling(&self, other: &Self) -> bool {
        self.start_depth == other.start_depth && self.pattern == other.pattern
    }
}

/// `CaptureListPool`: lists of captures, used again and again.
#[derive(Default)]
struct CapturePool {
    lists: Vec<Vec<TSQueryCapture>>,
    is_used: Vec<bool>,
    free: Vec<u32>,
    limit: u32,
}

impl CapturePool {
    /// `capture_list_pool_reset`.
    fn reset(&mut self) {
        self.is_used.fill(false);
        self.free.clear();
        self.free.extend(0..self.lists.len() as u32);
    }

    /// `capture_list_pool_get`.
    #[inline]
    fn get(&self, id: u32) -> &[TSQueryCapture] {
        self.lists.get(id as usize).map_or(&[], Vec::as_slice)
    }

    /// `capture_list_pool_is_empty`.
    fn is_empty(&self) -> bool {
        self.free.is_empty() && self.lists.len() >= self.limit as usize
    }

    /// `capture_list_pool_acquire`.
    #[inline]
    fn acquire(&mut self) -> Option<u32> {
        if let Some(id) = self.free.pop() {
            if let Some(list) = self.lists.get_mut(id as usize) {
                list.clear();
            }
            if let Some(is_used) = self.is_used.get_mut(id as usize) {
                *is_used = true;
            }
            return Some(id);
        }
        if self.lists.len() >= self.limit as usize {
            return None;
        }
        self.lists.push(Vec::with_capacity(4));
        self.is_used.push(true);
        Some((self.lists.len() - 1) as u32)
    }

    /// `capture_list_pool_release`. The captures stay until somebody else
    /// needs the list.
    #[inline]
    fn release(&mut self, id: u32) {
        if let Some(is_used) = self.is_used.get_mut(id as usize)
            && *is_used
        {
            *is_used = false;
            self.free.push(id);
        }
    }
}

/// Which depths the states wait for. It can say yes where the answer is no.
#[derive(Clone, Copy, Default)]
struct Waiting {
    /// One bit for each depth, modulo 64.
    depths: u64,
    /// Leaving a node above this depth ends a state.
    deepest: u32,
}

impl Waiting {
    #[inline]
    fn add(&mut self, state: &State) {
        if state.is_done() {
            self.deepest = self.deepest.max(state.start_depth);
        } else {
            self.depths |= 1 << (state.goal % 64);
            self.deepest = self.deepest.max(state.goal);
        }
    }

    #[inline]
    fn for_depth(self, depth: u32) -> bool {
        self.depths >> (depth % 64) & 1 != 0
    }
}

/// How a pattern treats the nodes of some kinds. Tree-sitter has only the first
/// way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Passing {
    /// Like all others.
    #[default]
    Never,
    /// As if they were not among the children of a node.
    Children,
    /// The same, and no match begins with one.
    Always,
}

/// The nodes that some patterns pass over.
#[derive(Default)]
pub(crate) struct Passed {
    /// By symbol.
    pub(crate) kinds: Vec<bool>,
    /// By pattern.
    pub(crate) patterns: Vec<Passing>,
}

impl Passed {
    /// Whether a pattern passes over a node that one of its steps of this depth
    /// would look at.
    fn is_over(&self, pattern: u16, depth: u16) -> bool {
        match self.patterns.get(usize::from(pattern)) {
            Some(Passing::Always) => true,
            Some(Passing::Children) => depth > 0,
            Some(Passing::Never) | None => false,
        }
    }
}

/// `TSQueryCursor`.
pub struct TSQueryCursor {
    query: *const TSQuery,
    walker: Walker,
    /// `TSQuery::symbols`, or the same for the language of the tree if that is
    /// another one.
    symbols: Vec<SymbolInfo>,
    /// Sorted by start depth and pattern.
    states: Vec<State>,
    waiting: Waiting,
    /// Whether any state has `HAS_IN_PROGRESS_ALTERNATIVES`.
    has_alternatives: bool,
    /// Whether the states changed since `compare_states`.
    is_stale: bool,
    finished: Vec<State>,
    /// Those of `finished` before this place are taken. Not used with a heap.
    first_finished: usize,
    /// States to finish at the end of `enter`, the last one first.
    late: Vec<State>,
    /// How many of the finished states are in the order of a heap.
    heap_size: usize,
    pool: CapturePool,
    depth: u32,
    max_start_depth: u32,
    pub(crate) passed: Passed,
    included_range: TSRange,
    containing_range: TSRange,
    /// Whether both ranges are [`WHOLE`] and no position in the tree can
    /// deceive.
    is_unlimited: bool,
    next_state_id: u32,
    next_finished_id: u32,
    options: *const TSQueryCursorOptions,
    progress: TSQueryCursorState,
    work_count: u32,
    on_visible_node: bool,
    is_ascending: bool,
    is_halted: bool,
    did_exceed_match_limit: bool,
}

fn start_byte(node: &TSNode) -> u32 {
    let [bytes, ..] = node.context;
    bytes
}

fn end_byte(node: &TSNode) -> u32 {
    start_byte(node).wrapping_add(subtree(node).size().bytes)
}

fn start_point(node: &TSNode) -> TSPoint {
    let [_, row, column, _] = node.context;
    TSPoint { row, column }
}

fn end_point(node: &TSNode) -> TSPoint {
    start_point(node).plus(subtree(node).size().extent)
}

fn subtree(node: &TSNode) -> Subtree {
    // SAFETY: the cursor made this node from a slot of the tree.
    unsafe { *node.id.cast::<Subtree>() }
}

fn range_of(node: &TSNode) -> TSRange {
    TSRange {
        start_point: start_point(node),
        end_point: end_point(node),
        start_byte: start_byte(node),
        end_byte: end_byte(node),
    }
}

/// `range_intersects`.
fn intersects(a: &TSRange, b: &TSRange) -> bool {
    let is_empty = a.start_byte == a.end_byte;
    (a.end_byte > b.start_byte || is_empty && a.end_byte == b.start_byte)
        && (a.end_point > b.start_point || is_empty && a.end_point == b.start_point)
        && a.start_byte < b.end_byte
        && a.start_point < b.end_point
}

/// `range_within`.
fn is_within(a: &TSRange, b: &TSRange) -> bool {
    a.start_byte >= b.start_byte
        && a.start_point >= b.start_point
        && a.end_byte <= b.end_byte
        && a.end_point <= b.end_point
}

/// The earliest capture of the states in progress.
struct FirstCapture {
    state: usize,
    byte: u32,
    pattern: u16,
    is_definite: bool,
}

/// The node that the cursor enters, with facts that are only looked up when a
/// pattern asks for them.
struct Visit {
    info: SymbolInfo,
    node: TSNode,
    tree: Subtree,
    is_error: bool,
    /// Whether some patterns pass over the node.
    is_passed: bool,
    field: Option<(TSFieldId, bool)>,
    supertypes: Option<([TSSymbol; 8], usize)>,
    has_later_sibling: Option<bool>,
    has_later_named_sibling: Option<bool>,
}

impl Visit {
    fn field(&mut self, walker: &Walker) -> TSFieldId {
        self.field.get_or_insert_with(|| walker.field()).0
    }

    fn has_later_sibling_with_field(&mut self, walker: &Walker) -> bool {
        self.field.get_or_insert_with(|| walker.field()).1
    }

    fn supertypes(&mut self, walker: &Walker) -> &[TSSymbol] {
        let (supertypes, count) = self.supertypes.get_or_insert_with(|| walker.supertypes());
        supertypes.get(..*count).unwrap_or(supertypes)
    }

    fn has_later_sibling(&mut self, walker: &Walker) -> bool {
        let value = &mut self.has_later_sibling;
        *value.get_or_insert_with(|| walker.has_later_sibling(false))
    }

    fn has_later_named_sibling(&mut self, walker: &Walker) -> bool {
        let value = &mut self.has_later_named_sibling;
        *value.get_or_insert_with(|| walker.has_later_sibling(true))
    }
}

/// Where the current node lies.
#[derive(Clone, Copy)]
struct Place {
    in_included_range: bool,
    parent_in_included_range: bool,
    in_containing_range: bool,
    within_containing_range: bool,
}

const ANYWHERE: Place = Place {
    in_included_range: true,
    parent_in_included_range: true,
    in_containing_range: true,
    within_containing_range: true,
};

impl TSQueryCursor {
    fn new() -> Self {
        Self {
            query: null(),
            walker: Walker::new(),
            symbols: Vec::new(),
            states: Vec::with_capacity(8),
            waiting: Waiting::default(),
            has_alternatives: false,
            is_stale: false,
            finished: Vec::with_capacity(8),
            late: Vec::new(),
            first_finished: 0,
            heap_size: 0,
            pool: CapturePool {
                limit: u32::MAX,
                ..CapturePool::default()
            },
            depth: 0,
            max_start_depth: u32::MAX,
            passed: Passed::default(),
            included_range: WHOLE,
            containing_range: WHOLE,
            is_unlimited: true,
            next_state_id: 0,
            next_finished_id: 0,
            options: null(),
            progress: TSQueryCursorState {
                payload: null_mut(),
                current_byte_offset: 0,
            },
            work_count: 0,
            on_visible_node: true,
            is_ascending: false,
            is_halted: true,
            did_exceed_match_limit: false,
        }
    }

    /// `ts_query_cursor_exec`.
    ///
    /// # Safety
    ///
    /// The query and the node are null or stay valid while the cursor runs.
    unsafe fn start(&mut self, query: *const TSQuery, node: TSNode) {
        self.states.clear();
        self.waiting = Waiting::default();
        self.has_alternatives = false;
        self.is_stale = false;
        self.finished.clear();
        self.first_finished = 0;
        self.heap_size = 0;
        // SAFETY: see above.
        unsafe { self.walker.reset(node) };
        self.pool.reset();
        self.on_visible_node = true;
        self.next_state_id = 0;
        self.next_finished_id = 0;
        self.depth = 0;
        self.is_ascending = false;
        self.query = query;
        self.is_halted = query.is_null() || self.walker.tree.is_null();
        self.did_exceed_match_limit = false;
        self.work_count = 0;
        self.options = null();
        self.progress = TSQueryCursorState {
            payload: null_mut(),
            current_byte_offset: 0,
        };
        self.symbols.clear();
        // SAFETY: see above.
        if let Some(query) = unsafe { query.as_ref() }
            && !self.is_halted
            && query.language != self.walker.language
        {
            self.symbols = query.symbol_infos(self.walker.language);
        }
        self.check_ranges();
    }

    /// Set `is_unlimited`. Callers may put any points into an edit and into the
    /// included ranges, so only trees without them have sizes to rely on.
    fn check_ranges(&mut self) {
        self.is_unlimited = self.included_range == WHOLE
            && self.containing_range == WHOLE
            // SAFETY: the tree is null or valid as long as the cursor runs.
            && unsafe { self.walker.tree.as_ref() }.is_some_and(|tree| {
                tree.included_ranges.len() <= 1 && !tree.root.has_changes()
            });
    }

    /// `ts_query_cursor__push_finished_state`.
    fn push_finished(&mut self, mut state: State) {
        state.order = self.next_finished_id;
        self.next_finished_id = self.next_finished_id.wrapping_add(1);
        self.finished.push(state);
    }

    /// Find out again what the states wait for.
    fn update_waiting(&mut self) {
        let mut waiting = Waiting::default();
        for state in &self.states {
            waiting.add(state);
        }
        self.waiting = waiting;
    }

    /// Note that states are gone. That can end the wait of others.
    fn note_removal(&mut self) {
        self.is_stale |= self.has_alternatives;
    }

    /// `ts_query_cursor__first_in_progress_capture`. `only_fallible` leaves out
    /// states that are sure to match.
    fn first_capture(&mut self, query: &TSQuery, only_fallible: bool) -> Option<FirstCapture> {
        let mut result: Option<FirstCapture> = None;
        for (index, state) in self.states.iter_mut().enumerate() {
            if state.has(status::DEAD) {
                continue;
            }
            let captures = self.pool.get(state.captures);
            while let Some(capture) = captures.get(state.consumed as usize)
                && is_before(&capture.node, &self.included_range)
            {
                state.consumed += 1;
            }
            let Some(capture) = captures.get(state.consumed as usize) else {
                continue;
            };
            let byte = start_byte(&capture.node);
            if (result.as_ref())
                .is_some_and(|first| (first.byte, first.pattern) <= (byte, state.pattern))
            {
                continue;
            }
            let step = state.step(query);
            let is_guaranteed = step.has(flag::ROOT_GUARANTEED);
            if only_fallible && is_guaranteed {
                continue;
            }
            result = Some(FirstCapture {
                state: index,
                byte,
                pattern: state.pattern,
                is_definite: is_guaranteed && !step.has(flag::IMMEDIATE),
            });
        }
        result
    }

    /// `ts_query_cursor__compare_captures`: whether the left state has all
    /// captures of the right one, and the other way round.
    fn compare_captures(&self, left: &State, right: &State) -> (bool, bool) {
        let (left, right) = (self.pool.get(left.captures), self.pool.get(right.captures));
        let (mut left_has_all, mut right_has_all) = (true, true);
        let (mut i, mut j) = (0, 0);
        loop {
            match (left.get(i), right.get(j)) {
                (Some(a), Some(b)) => {
                    if a.node.id == b.node.id && a.index == b.index {
                        (i, j) = (i + 1, j + 1);
                        continue;
                    }
                    match compare_nodes(&a.node, &b.node) {
                        std::cmp::Ordering::Less => {
                            right_has_all = false;
                            i += 1;
                        }
                        std::cmp::Ordering::Greater => {
                            left_has_all = false;
                            j += 1;
                        }
                        std::cmp::Ordering::Equal => {
                            (left_has_all, right_has_all) = (false, false);
                            (i, j) = (i + 1, j + 1);
                        }
                    }
                }
                (Some(_), None) => return (left_has_all, false),
                (None, Some(_)) => return (false, right_has_all),
                (None, None) => return (left_has_all, right_has_all),
            }
        }
    }

    /// `ts_query_cursor__state_precedes`.
    fn precedes(&self, a: &State, b: &State) -> bool {
        let (a_place, b_place) = ((a.start_depth, a.pattern), (b.start_depth, b.pattern));
        if a_place != b_place {
            return a_place < b_place;
        }
        let first = |state: &State| {
            let capture = self.pool.get(state.captures).first();
            capture.map(|capture| start_byte(&capture.node))
        };
        // Those without captures come first.
        first(a) < first(b)
    }

    /// `ts_query_cursor__sort_states_by_capture`. Returns the first place with
    /// a change.
    fn sort_states(&mut self, from: usize) -> usize {
        let mut first = from;
        for index in from.max(1)..self.states.len() {
            let Some((state, before)) =
                (self.states.get(..=index)).and_then(|states| states.split_last())
            else {
                break;
            };
            let count = (before.iter().rev())
                .take_while(|other| self.precedes(state, other))
                .count();
            if count > 0
                && let Some(moved) = self.states.get_mut(index - count..=index)
            {
                moved.rotate_right(1);
                first = first.min(index - count);
            }
        }
        first
    }

    /// `ts_query_cursor__add_state`. Returns the place of the new state.
    fn add_state(&mut self, query: &TSQuery, entry: PatternEntry) -> Option<usize> {
        let step = query.first_step(&entry);
        let start_depth = self.depth.wrapping_sub(step.depth.into());
        let mut index = self.states.len();
        for previous in self.states.iter().rev() {
            let previous_depth = previous.start_depth;
            if previous_depth < start_depth {
                break;
            }
            if previous_depth == start_depth {
                if previous.pattern == entry.pattern_index && previous.step == entry.step_index {
                    return None;
                }
                if previous.pattern <= entry.pattern_index {
                    break;
                }
            }
            index -= 1;
        }
        let mut state = State {
            id: NO_ID,
            captures: NO_ID,
            order: u32::MAX,
            consumed: 0,
            goal: 0,
            start_depth,
            step: 0,
            pattern: entry.pattern_index,
            status: status::SEEKING_IMMEDIATE_MATCH
                | (status::NEEDS_PARENT * u8::from(step.depth == 1)),
        };
        state.set_step(entry.step_index, &query.steps);
        self.states.insert(index, state);
        Some(index)
    }

    /// `ts_query_cursor__prepare_to_capture` for a state without a list. If
    /// there is none left, the state with the earliest capture dies for it,
    /// but never the one at `preserve`.
    fn acquire_list(&mut self, query: &TSQuery, preserve: usize) -> Option<u32> {
        if let Some(list) = self.pool.acquire() {
            return Some(list);
        }
        self.did_exceed_match_limit = true;
        let first = self.first_capture(query, true)?;
        if first.state == preserve {
            return None;
        }
        let other = self.states.get_mut(first.state)?;
        let list = std::mem::replace(&mut other.captures, NO_ID);
        other.set(status::DEAD, true);
        self.pool.lists.get_mut(list as usize)?.clear();
        // `compare_states` takes the dead state out.
        self.is_stale = true;
        Some(list)
    }

    /// `ts_query_cursor__capture`.
    fn capture(&mut self, query: &TSQuery, index: usize, step: &Step, node: TSNode) {
        let Some(state) = self
            .states
            .get(index)
            .filter(|state| !state.has(status::DEAD))
        else {
            return;
        };
        let mut list = state.captures;
        if list == NO_ID {
            let new = self.acquire_list(query, usize::MAX);
            if let Some(state) = self.states.get_mut(index) {
                state.captures = new.unwrap_or(NO_ID);
                state.set(status::DEAD, new.is_none());
            }
            let Some(new) = new else { return };
            list = new;
        }
        self.add_captures(list, step, node);
    }

    #[inline]
    fn add_captures(&mut self, list: u32, step: &Step, node: TSNode) {
        let Some(captures) = self.pool.lists.get_mut(list as usize) else {
            return;
        };
        for capture in step.captures.iter().take_while(|capture| **capture != NONE) {
            captures.push(TSQueryCapture {
                node,
                index: (*capture).into(),
            });
        }
    }

    /// `ts_query_cursor__copy_state`: put a copy of the state behind it. Returns
    /// whether that was possible.
    fn copy_state(&mut self, query: &TSQuery, index: usize) -> bool {
        let Some(&(mut copy)) = self.states.get(index) else {
            return false;
        };
        if copy.captures != NO_ID {
            let Some(list) = self.acquire_list(query, index) else {
                return false;
            };
            let from = copy.captures;
            if let Ok([source, target]) =
                (self.pool.lists).get_disjoint_mut([from as usize, list as usize])
            {
                target.extend_from_slice(source);
            }
            copy.captures = list;
        }
        self.states.insert(index + 1, copy);
        true
    }

    fn remove_state(&mut self, index: usize) {
        let state = self.states.remove(index);
        self.pool.release(state.captures);
    }

    /// `ts_query_cursor__should_descend`.
    fn should_descend(&self, query: &TSQuery, in_included_range: bool) -> bool {
        if in_included_range && self.depth < self.max_start_depth {
            return true;
        }
        if self.waiting.deepest > self.depth
            && (self.states.iter()).any(|state| !state.is_done() && state.goal > self.depth)
        {
            return true;
        }
        if self.depth >= self.max_start_depth {
            return false;
        }
        if self.on_visible_node {
            return false;
        }
        // A pattern with several roots can begin in a hidden node and end
        // behind it. Repetitions can be long, so only go into those where that
        // can happen.
        let tree = self.walker.current().tree();
        !tree.is_repetition()
            || (query.repeat_symbols_with_rootless_patterns)
                .binary_search(&tree.symbol())
                .is_ok()
    }

    /// Where the current node lies, as far as a query needs to know.
    fn place(&self) -> Place {
        let range = range_of(&self.walker.node());
        let parent = self.walker.parent_node();
        let parent_in_included_range =
            parent.is_none_or(|parent| intersects(&range_of(&parent), &self.included_range));
        Place {
            in_included_range: parent_in_included_range && intersects(&range, &self.included_range),
            parent_in_included_range,
            in_containing_range: intersects(&range, &self.containing_range),
            within_containing_range: is_within(&range, &self.containing_range),
        }
    }

    /// `ts_query_cursor__advance`: walk until a match is finished. Returns
    /// whether there is one.
    fn advance(&mut self, stop_on_definite_step: bool) -> bool {
        // SAFETY: the query is null or valid as long as the cursor runs.
        let Some(query) = (unsafe { self.query.as_ref() }) else {
            return false;
        };
        // SAFETY: the options are null or valid as long as the cursor runs.
        let callback =
            (unsafe { self.options.as_ref() }).and_then(|options| options.progress_callback);
        let mut did_match = false;
        loop {
            if self.is_halted {
                while let Some(state) = self.states.pop() {
                    self.pool.release(state.captures);
                }
                return did_match;
            }
            if did_match {
                return true;
            }
            if let Some(callback) = callback {
                let work = 1 + self.states.len() as u32;
                self.work_count = self.work_count.wrapping_add(work);
                if self.work_count >= WORK_PER_CALLBACK {
                    self.work_count = 0;
                    self.progress.current_byte_offset = self.walker.current().position.bytes;
                    // SAFETY: the caller vouches for the callback.
                    if unsafe { callback(&raw mut self.progress) } {
                        self.is_halted = true;
                        continue;
                    }
                }
            }
            if self.is_ascending {
                if self.on_visible_node && (self.waiting.deepest > self.depth || self.depth == 0) {
                    did_match |= self.leave(query);
                }
                match self.walker.next_sibling() {
                    Move::Visible => {
                        if !self.on_visible_node {
                            self.depth = self.depth.wrapping_add(1);
                            self.on_visible_node = true;
                        }
                        self.is_ascending = false;
                    }
                    Move::Hidden => {
                        if self.on_visible_node {
                            self.depth = self.depth.wrapping_sub(1);
                            self.on_visible_node = false;
                        }
                        self.is_ascending = false;
                    }
                    Move::None => {
                        if self.walker.parent() {
                            self.depth = self.depth.wrapping_sub(1);
                        } else {
                            self.is_halted = true;
                        }
                    }
                }
                continue;
            }
            let place = if self.is_unlimited {
                ANYWHERE
            } else {
                self.place()
            };
            if self.on_visible_node && place.within_containing_range {
                did_match |= self.enter(query, place, stop_on_definite_step);
            }
            if place.in_containing_range && self.should_descend(query, place.in_included_range) {
                match self.walker.first_child() {
                    Move::Visible => {
                        self.depth = self.depth.wrapping_add(1);
                        self.on_visible_node = true;
                        continue;
                    }
                    Move::Hidden => {
                        self.on_visible_node = false;
                        continue;
                    }
                    Move::None => {}
                }
            }
            self.is_ascending = true;
        }
    }

    /// Leave a visible node. States that need a node below it have failed, and
    /// those that only waited for a longer match are finished. Returns whether
    /// there are any of these.
    fn leave(&mut self, query: &TSQuery) -> bool {
        let mut did_match = false;
        let mut kept = 0;
        let mut index = 0;
        while let Some(&state) = self.states.get(index) {
            index += 1;
            if state.step(query).depth == PATTERN_DONE {
                if state.start_depth > self.depth || self.depth == 0 {
                    self.push_finished(state);
                    did_match = true;
                    continue;
                }
            } else if state.goal > self.depth {
                self.pool.release(state.captures);
                continue;
            }
            if let Some(place) = self.states.get_mut(kept) {
                *place = state;
            }
            kept += 1;
        }
        if kept < self.states.len() {
            self.states.truncate(kept);
            self.note_removal();
        }
        self.update_waiting();
        did_match
    }

    /// Enter a visible node: begin new states, and advance those that wait for
    /// it. Returns whether that finishes any, or with `stop_on_definite_step`,
    /// whether a match is sure.
    fn enter(&mut self, query: &TSQuery, place: Place, stop_on_definite_step: bool) -> bool {
        let symbols = if self.symbols.is_empty() {
            &query.symbols
        } else {
            &self.symbols
        };
        let entry = self.walker.current();
        let tree = entry.tree();
        let symbol = if entry.alias != 0 {
            entry.alias
        } else {
            tree.symbol()
        };
        // The last one is for an error.
        let Some(&info) = symbols.get(usize::from(symbol)).or(symbols.last()) else {
            return false;
        };
        let is_waited_for = self.waiting.for_depth(self.depth);
        if !info.is_interesting && !is_waited_for && !self.is_stale {
            return false;
        }
        let mut visit = Visit {
            info,
            node: self.walker.node(),
            tree,
            is_error: info.symbol == SYM_ERROR,
            is_passed: (self.passed.kinds.get(usize::from(symbol))).is_some_and(|passed| *passed),
            field: None,
            supertypes: None,
            has_later_sibling: None,
            has_later_named_sibling: None,
        };
        let mut did_match = false;
        // The states for simple patterns would come behind all others, and be
        // finished at once.
        let is_simple = info.is_simple
            && self.pool.limit == u32::MAX
            && (self.states.last()).is_none_or(|state| state.start_depth < self.depth);
        if is_simple && !is_waited_for && !self.is_stale {
            return self.finish_simple_patterns(query, place, &mut visit, false);
        }
        let mut changed = if is_simple {
            usize::MAX
        } else {
            self.add_states(query, place, &mut visit)
        };
        if is_waited_for || changed != usize::MAX {
            did_match |=
                self.advance_states(query, &mut visit, stop_on_definite_step, &mut changed);
        }
        if is_simple {
            // They need their lists now, before the other states release any. A
            // cursor can use all lists again that it ever had, even if the
            // limit gets lower, so that their number can be seen.
            did_match |= self.finish_simple_patterns(query, place, &mut visit, true);
        }
        if self.is_stale {
            changed = 0;
        }
        if changed < self.states.len() {
            did_match |= self.compare_states(query, changed);
        } else if self.states.is_empty() {
            self.has_alternatives = false;
            self.is_stale = false;
        }
        self.update_waiting();
        while let Some(state) = self.late.pop() {
            self.push_finished(state);
        }
        did_match
    }

    /// [`Self::enter`], if all patterns for this node consist of it alone, and
    /// no other state has anything to do with it. `is_late` puts the states into
    /// `late`, for [`Self::enter`] to finish them.
    fn finish_simple_patterns(
        &mut self,
        query: &TSQuery,
        place: Place,
        visit: &mut Visit,
        is_late: bool,
    ) -> bool {
        if !place.in_included_range || self.depth > self.max_start_depth {
            return false;
        }
        let mut did_match = false;
        for entry in query.entries_for(&visit.info) {
            let step = query.first_step(entry);
            if step.field != 0 && visit.field(&self.walker) != step.field {
                continue;
            }
            let mut captures = NO_ID;
            if step.is_captured()
                && let Some(list) = self.pool.acquire()
            {
                self.add_captures(list, step, visit.node);
                captures = list;
            }
            let state = State {
                id: NO_ID,
                captures,
                order: 0,
                consumed: 0,
                goal: u32::MAX,
                start_depth: self.depth,
                step: entry.step_index,
                pattern: entry.pattern_index,
                status: 0,
            };
            if is_late {
                self.late.push(state);
            } else {
                self.push_finished(state);
            }
            did_match = true;
        }
        // `enter` takes the last one first.
        self.late.reverse();
        did_match
    }

    /// Begin the patterns that can begin with this node. Returns the first
    /// place with a new state.
    fn add_states(&mut self, query: &TSQuery, place: Place, visit: &mut Visit) -> usize {
        let wildcards = if visit.is_error {
            &[]
        } else {
            query.wildcard_entries()
        };
        let others = query.entries_for(&visit.info);
        // For all entries that are no wildcards, Tree-sitter takes the depth of
        // the first one.
        let others_depth = (others.first()).map_or(0, |entry| query.first_step(entry).depth);
        let mut first = usize::MAX;
        for (index, entry) in wildcards.iter().chain(others).enumerate() {
            let step = query.first_step(entry);
            let is_wildcard = index < wildcards.len();
            let depth = if is_wildcard {
                step.depth
            } else {
                others_depth
            };
            let start_depth = self.depth.wrapping_sub(depth.into());
            let is_in_range = if entry.is_rooted {
                place.in_included_range
            } else {
                place.parent_in_included_range && !self.parent_is_error()
            };
            if is_in_range
                && !(visit.is_passed && self.passed.is_over(entry.pattern_index, step.depth))
                && (step.field == 0 || step.field == visit.field(&self.walker))
                && (step.supertype == 0
                    || !is_wildcard
                    || !visit.supertypes(&self.walker).is_empty())
                && start_depth <= self.max_start_depth
                && let Some(index) = self.add_state(query, *entry)
            {
                first = first.min(index);
            }
        }
        first
    }

    fn parent_is_error(&self) -> bool {
        self.walker.parent_node().is_some_and(|parent| {
            let symbol = match parent.context {
                [.., 0] => subtree(&parent).symbol(),
                [.., alias] => alias as TSSymbol,
            };
            self.walker.language.public_symbol(symbol) == SYM_ERROR
        })
    }

    /// Whether this node is what the step asks for, and whether a later sibling
    /// can be too.
    fn check_step(
        &self,
        query: &TSQuery,
        state: &State,
        step: &Step,
        visit: &mut Visit,
    ) -> (bool, bool) {
        let walker = &self.walker;
        let is_named = visit.info.is_named;
        let mut matches = if step.symbol == WILDCARD {
            if step.has(flag::MISSING) {
                visit.tree.is_missing()
            } else {
                !visit.is_error && (is_named || !step.has(flag::NAMED))
            }
        } else {
            visit.info.symbol == step.symbol
                && (!step.has(flag::MISSING) || visit.tree.is_missing())
        };
        let must_be_adjacent =
            step.has(flag::IMMEDIATE) && is_named && !state.has(status::SKIPPED_QUANTIFIER);
        let mut later_can_match = !must_be_adjacent && !state.has(status::SEEKING_IMMEDIATE_MATCH);
        if matches && step.has(flag::LAST_CHILD) {
            matches = !visit.has_later_named_sibling(walker);
        }
        if matches && step.supertype != 0 {
            matches = visit.supertypes(walker).contains(&step.supertype);
        }
        if step.field != 0 && (matches || later_can_match) {
            if step.field == visit.field(walker) {
                later_can_match = later_can_match && visit.has_later_sibling_with_field(walker);
            } else {
                matches = false;
            }
        }
        if matches && step.negated_fields != 0 {
            let fields = query.negated_fields.get(step.negated_fields.into()..);
            let fields = fields.unwrap_or_default().iter();
            matches = !(fields.take_while(|field| **field != 0))
                .any(|field| has_field(walker.language, visit.tree, *field));
        }
        // If the node matches, only steps of this kind need to know it.
        later_can_match = later_can_match
            && (!matches || step.has(flag::CONTAINS_CAPTURES | flag::FALLIBLE))
            && visit.has_later_sibling(walker);
        (matches, later_can_match)
    }

    /// Advance the states that wait for this node. `first_change` is the first
    /// place with a change, before and after this. Returns whether a match is
    /// sure, if `stop_on_definite_step` is set.
    fn advance_states(
        &mut self,
        query: &TSQuery,
        visit: &mut Visit,
        stop_on_definite_step: bool,
        first_change: &mut usize,
    ) -> bool {
        let mut is_definite = false;
        let mut index = 0;
        while let Some(&state) = self.states.get(index) {
            if state.goal != self.depth {
                index += 1;
                continue;
            }
            let step = *state.step(query);
            if visit.is_passed && self.passed.is_over(state.pattern, step.depth) {
                index += 1;
                continue;
            }
            let (matches, later_can_match) = self.check_step(query, &state, &step, visit);
            if !matches {
                if later_can_match {
                    index += 1;
                } else {
                    self.remove_state(index);
                    self.note_removal();
                    if index < *first_change && *first_change != usize::MAX {
                        *first_change -= 1;
                    }
                }
                continue;
            }
            *first_change = index.min(*first_change);
            let mut copies = 0;
            // The pattern can also match with a later sibling, so keep a state
            // for that.
            if later_can_match && self.copy_state(query, index) {
                copies += 1;
            }
            if state.has(status::NEEDS_PARENT) {
                self.capture_parent(query, index);
            }
            if step.is_captured() {
                self.capture(query, index, &step, visit.node);
            }
            if (self.states.get(index)).is_none_or(|state| state.has(status::DEAD)) {
                self.states.remove(index);
                self.note_removal();
                index += copies;
                continue;
            }

            let next_index = state.step.wrapping_add(1);
            let next_step = step_at(&query.steps, next_index);
            // After a wildcard that takes any node, an anchor counts nodes
            // without a name too.
            let is_seeking =
                step.symbol == WILDCARD && !step.has(flag::NAMED) && next_step.has(flag::IMMEDIATE);
            if let Some(state) = self.states.get_mut(index) {
                state.set_step(next_index, &query.steps);
                state.set(status::SEEKING_IMMEDIATE_MATCH, is_seeking);
                state.set(status::SKIPPED_QUANTIFIER, false);
            }
            is_definite |= stop_on_definite_step && next_step.has(flag::ROOT_GUARANTEED);
            copies += self.follow_alternatives(query, index, visit);
            index += 1 + copies;
        }
        is_definite
    }

    /// The pattern begins with a wildcard that the cursor skipped. Check that
    /// the node has a parent, and capture it if the pattern says so.
    fn capture_parent(&mut self, query: &TSQuery, index: usize) {
        let Some(state) = self.states.get_mut(index) else {
            return;
        };
        let Some(parent) = self.walker.parent_node() else {
            state.set(status::DEAD, true);
            return;
        };
        state.set(status::NEEDS_PARENT, false);
        let steps = query.steps.get(..usize::from(state.step));
        let wildcard = (steps.unwrap_or_default().iter().rev())
            .find(|step| !step.has(flag::DEAD_END | flag::PASS_THROUGH) && step.depth == 0);
        if let Some(step) = wildcard
            && step.is_captured()
        {
            self.capture(query, index, step, parent);
        }
    }

    /// Split a state that reached a step with alternatives. Returns the number
    /// of new states behind it.
    fn follow_alternatives(&mut self, query: &TSQuery, start: usize, visit: &mut Visit) -> usize {
        let steps = &query.steps;
        let has_list = || (self.states.get(start)).is_some_and(|state| state.captures != NO_ID);
        let max_splits = if !query.has_endless_splits {
            usize::MAX
        } else if self.pool.limit == u32::MAX || !has_list() {
            MAX_ENDLESS_SPLITS
        } else {
            // Each new state takes a list from the pool, or from a state that can
            // still fail. This ends when states that are sure to match have all
            // lists, and one way around makes at least one of these.
            let lists = self.pool.lists.len().max(self.pool.limit as usize);
            (lists + self.states.len())
                .saturating_mul(query.steps.len())
                .clamp(MAX_ENDLESS_SPLITS, 1 << 16)
        };
        let mut copies = 0;
        let mut index = start;
        while index <= start + copies
            && let Some(state) = self.states.get_mut(index)
        {
            let step = step_at(steps, state.step);
            if step.alternative == NONE {
                index += 1;
                continue;
            }
            // Only a jump.
            if step.has(flag::DEAD_END) {
                state.set_step(step.alternative, steps);
                continue;
            }
            // Nothing to match here: one state goes on, one goes back.
            let is_pass_through = step.has(flag::PASS_THROUGH);
            let mut before = state.step.wrapping_sub(1);
            if is_pass_through {
                before = state.step;
                state.set_step(state.step.wrapping_add(1), steps);
            }
            let source = index;
            if !is_pass_through {
                index += 1;
            }
            // The last child must also be the last one if the steps behind it
            // match nothing.
            if step.has(flag::ALTERNATIVE_IS_SKIP)
                && step.has(flag::LAST_CHILD)
                && visit.has_later_named_sibling(&self.walker)
            {
                continue;
            }
            if copies >= max_splits || !self.copy_state(query, source) {
                continue;
            }
            copies += 1;
            let Some(copy) = self.states.get_mut(source + 1) else {
                break;
            };
            copy.set_step(step.alternative, steps);
            if is_pass_through {
                copy.set(status::SEEKING_IMMEDIATE_MATCH, true);
            }
            if step.has(flag::ALTERNATIVE_IS_SKIP) {
                if !step.has(flag::IMMEDIATE) {
                    // An anchor behind the steps that match nothing says
                    // nothing.
                    let target = step_at(steps, step.alternative);
                    copy.set(status::SKIPPED_QUANTIFIER, target.depth == step.depth);
                } else if (steps.get(usize::from(before)))
                    .is_some_and(|before| before.depth < step.depth)
                {
                    // The skipped step had to be the first child, so now the
                    // next one has to be.
                    copy.set(status::SEEKING_IMMEDIATE_MATCH, true);
                }
            }
        }
        copies
    }

    /// Of several states for one match, keep the longer ones, and take out
    /// those that are finished. Returns whether there are any. Only states from
    /// `first_change` on have changed.
    fn compare_states(&mut self, query: &TSQuery, first_change: usize) -> bool {
        let mut start = first_change;
        while start > 0
            && let Some([before, state]) = self.states.get(start - 1..=start)
            && before.is_sibling(state)
        {
            start -= 1;
        }
        if self.sort_states(start) < start {
            // The states that begin at one depth are in another order now.
            start = 0;
        }
        for state in self.states.iter_mut().skip(start) {
            state.set(status::HAS_IN_PROGRESS_ALTERNATIVES, false);
        }
        let mut did_match = false;
        let mut did_remove = false;
        let mut index = start;
        'states: while let Some(&(mut a)) = self.states.get(index) {
            if a.has(status::DEAD) {
                self.states.remove(index);
                did_remove = true;
                continue;
            }
            let mut other = index + 1;
            while let Some(&b) = self.states.get(other) {
                if !a.is_sibling(&b) {
                    break;
                }
                // All others begin behind the end of this one.
                let (a_captures, b_captures) =
                    (self.pool.get(a.captures), self.pool.get(b.captures));
                if let (Some(last), Some(first)) = (a_captures.last(), b_captures.first())
                    && start_byte(&first.node) >= end_byte(&last.node)
                {
                    break;
                }
                let (a_has_all, b_has_all) = self.compare_captures(&a, &b);
                let is_same_step = a.step == b.step;
                let (a_seeks, b_seeks) = (
                    a.has(status::SEEKING_IMMEDIATE_MATCH),
                    b.has(status::SEEKING_IMMEDIATE_MATCH),
                );
                if a_has_all {
                    if is_same_step && (b_seeks || !a_seeks) {
                        self.remove_state(other);
                        did_remove = true;
                        continue;
                    }
                    if let Some(other) = self.states.get_mut(other) {
                        other.set(status::HAS_IN_PROGRESS_ALTERNATIVES, true);
                    }
                }
                if b_has_all {
                    if is_same_step && (a_seeks || !b_seeks) {
                        self.remove_state(index);
                        did_remove = true;
                        continue 'states;
                    }
                    a.set(status::HAS_IN_PROGRESS_ALTERNATIVES, true);
                    if let Some(state) = self.states.get_mut(index) {
                        *state = a;
                    }
                }
                other += 1;
            }
            if a.is_done() && !a.has(status::HAS_IN_PROGRESS_ALTERNATIVES) {
                self.push_finished(a);
                self.states.remove(index);
                did_match = true;
                did_remove = true;
                continue;
            }
            index += 1;
        }
        debug_assert!(
            self.states
                .iter()
                .all(|state| { state.is_done() == (state.step(query).depth == PATTERN_DONE) })
        );
        let has_alternatives = (self.states.iter().skip(start))
            .any(|state| state.has(status::HAS_IN_PROGRESS_ALTERNATIVES));
        self.has_alternatives = has_alternatives || start > 0 && self.has_alternatives;
        self.is_stale = did_remove && self.has_alternatives;
        did_match
    }

    /// Give the next match.
    fn next_match(&mut self) -> Option<TSQueryMatch> {
        let state = self.next_finished()?;
        Some(self.take_match(state))
    }

    /// [`Self::next_match`] for a caller in this crate: the number of the
    /// pattern and all captures, also if there are more than the public type
    /// can count.
    pub(crate) fn next_captures(&mut self) -> Option<(u16, &[TSQueryCapture])> {
        let state = self.next_finished()?;
        Some((state.pattern, self.pool.get(state.captures)))
    }

    /// Take the next finished state. Its captures stay until the next call.
    fn next_finished(&mut self) -> Option<State> {
        if self.first_finished == self.finished.len() {
            self.finished.clear();
            self.first_finished = 0;
            if !self.advance(false) {
                return None;
            }
        }
        let index = if self.heap_size > 0 {
            self.heapify();
            let states = self.finished.iter().enumerate();
            states.min_by_key(|(_, state)| state.order)?.0
        } else {
            self.first_finished
        };
        let state = *self.finished.get(index)?;
        self.pool.release(state.captures);
        if self.heap_size > 0 {
            self.remove_from_heap(index);
        } else {
            self.first_finished += 1;
        }
        Some(state)
    }

    /// The match of a state. It gets an id if it has none.
    fn take_match(&mut self, state: State) -> TSQueryMatch {
        let id = if state.id == NO_ID {
            self.next_state_id = self.next_state_id.wrapping_add(1);
            self.next_state_id.wrapping_sub(1)
        } else {
            state.id
        };
        let captures = self.pool.get(state.captures);
        TSQueryMatch {
            id,
            pattern_index: state.pattern,
            capture_count: captures.len() as u16,
            captures: if captures.is_empty() {
                null()
            } else {
                captures.as_ptr()
            },
        }
    }

    /// Give the next capture in the order of the text, as the match that it is
    /// part of and its place there.
    fn next_capture(&mut self) -> Option<(TSQueryMatch, u32)> {
        // SAFETY: the query is null or valid as long as the cursor runs.
        let query = unsafe { self.query.as_ref() }?;
        loop {
            self.heapify();
            // A capture of a finished match can be returned if none of an
            // unfinished match comes before it.
            let unfinished = self.first_capture(query, false);
            let limit = (unfinished.as_ref()).map_or((u32::MAX, u32::MAX), |first| {
                (first.byte, first.pattern.into())
            });
            let mut is_finished = false;
            while let Some(state) = self.finished.first_mut() {
                let captures = self.pool.get(state.captures);
                let Some(capture) = captures.get(state.consumed as usize) else {
                    self.pool.release(state.captures);
                    self.finished.swap_remove(0);
                    self.heap_size = self.finished.len();
                    self.sift_down(0);
                    continue;
                };
                if is_before(&capture.node, &self.included_range)
                    || is_behind(&capture.node, &self.included_range)
                {
                    state.consumed += 1;
                    self.sift_down(0);
                    continue;
                }
                is_finished = (start_byte(&capture.node), state.pattern.into()) < limit;
                break;
            }
            // The state that the capture comes from.
            let state = if is_finished {
                self.finished.first()
            } else {
                (unfinished.as_ref())
                    .filter(|first| first.is_definite)
                    .and_then(|first| self.states.get(first.state))
            };
            if let Some(&state) = state {
                let result = self.take_match(state);
                let target = match &unfinished {
                    Some(first) if !is_finished => self.states.get_mut(first.state),
                    _ => self.finished.first_mut(),
                };
                if let Some(target) = target {
                    target.id = result.id;
                    target.consumed += 1;
                }
                if is_finished {
                    self.sift_down(0);
                }
                return Some((result, state.consumed));
            }
            if self.pool.is_empty()
                && let Some(first) = unfinished
            {
                self.remove_state(first.state);
                self.note_removal();
            }
            if !self.advance(true) && self.finished.is_empty() {
                return None;
            }
        }
    }

    /// `ts_query_cursor_remove_match`.
    fn remove_match(&mut self, id: u32) {
        if self.heap_size > 0 {
            self.heapify();
        }
        let mut finished = self.finished.iter().enumerate().skip(self.first_finished);
        if let Some((index, state)) = finished.find(|(_, state)| state.id == id) {
            self.pool.release(state.captures);
            if self.heap_size > 0 {
                self.remove_from_heap(index);
            } else {
                self.finished.remove(index);
            }
        } else if let Some(index) = self.states.iter().position(|state| state.id == id) {
            self.remove_state(index);
            self.note_removal();
        }
    }
}

/// The heap of finished states: the one with the earliest capture comes first.
/// The functions follow those of `FinishedStateHeap` in Tree-sitter, because
/// states with equal places come in the order that the heap gives.
impl TSQueryCursor {
    /// `finished_state_precedes`.
    fn is_earlier(&self, a: usize, b: usize) -> bool {
        let key = |index: usize| {
            let state = self.finished.get(index)?;
            let capture = self.pool.get(state.captures).get(state.consumed as usize)?;
            Some((start_byte(&capture.node), state.pattern, state.order))
        };
        match (key(a), key(b)) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(a), Some(b)) => a < b,
        }
    }

    /// `ts_query_cursor__heapify_finished_states`.
    fn heapify(&mut self) {
        if self.first_finished > 0 {
            self.finished.drain(..self.first_finished);
            self.first_finished = 0;
        }
        while self.heap_size < self.finished.len() {
            self.sift_up(self.heap_size);
            self.heap_size += 1;
        }
    }

    /// `finished_state_sift_up`.
    fn sift_up(&mut self, mut index: usize) {
        while index > 0 {
            let parent = (index - 1) / 2;
            if !self.is_earlier(index, parent) {
                break;
            }
            self.finished.swap(index, parent);
            index = parent;
        }
    }

    /// `finished_state_sift_down`.
    fn sift_down(&mut self, mut index: usize) {
        loop {
            let mut first = index;
            for child in [2 * index + 1, 2 * index + 2] {
                if child < self.finished.len() && self.is_earlier(child, first) {
                    first = child;
                }
            }
            if first == index {
                break;
            }
            self.finished.swap(index, first);
            index = first;
        }
    }

    /// `finished_state_erase`.
    fn remove_from_heap(&mut self, index: usize) {
        self.finished.swap_remove(index);
        if index < self.finished.len() {
            if index > 0 && self.is_earlier(index, (index - 1) / 2) {
                self.sift_up(index);
            } else {
                self.sift_down(index);
            }
        }
        self.heap_size = self.finished.len();
    }
}

/// Whether the node ends before the range.
fn is_before(node: &TSNode, range: &TSRange) -> bool {
    end_byte(node) <= range.start_byte || end_point(node) <= range.start_point
}

/// Whether the node begins behind the range.
fn is_behind(node: &TSNode, range: &TSRange) -> bool {
    start_byte(node) >= range.end_byte || start_point(node) >= range.end_point
}

/// `ts_query_cursor__compare_nodes`: which node comes first on a walk through
/// the tree.
fn compare_nodes(left: &TSNode, right: &TSNode) -> std::cmp::Ordering {
    if left.id == right.id {
        return std::cmp::Ordering::Equal;
    }
    (start_byte(left).cmp(&start_byte(right))).then_with(|| end_byte(right).cmp(&end_byte(left)))
}

/// `ts_query_cursor_new`.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub extern "C" fn ts_query_cursor_new() -> *mut TSQueryCursor {
    Box::into_raw(Box::new(TSQueryCursor::new()))
}

/// `ts_query_cursor_delete`.
///
/// # Safety
///
/// The pointer is null or comes from `ts_query_cursor_new`, and nobody uses the
/// cursor any more.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_delete(self_: *mut TSQueryCursor) {
    if !self_.is_null() {
        // SAFETY: see above.
        drop(unsafe { Box::from_raw(self_) });
    }
}

/// `ts_query_cursor_exec`.
///
/// # Safety
///
/// The first pointer is null or leads to a cursor that nobody else uses. The
/// query and the tree of the node stay valid while the cursor runs.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_exec(
    self_: *mut TSQueryCursor,
    query: *const TSQuery,
    node: TSNode,
) {
    // SAFETY: see above.
    unsafe {
        if let Some(cursor) = self_.as_mut() {
            cursor.start(query, node);
        }
    }
}

/// `ts_query_cursor_exec_with_options`.
///
/// # Safety
///
/// As for [`ts_query_cursor_exec`]. The options are null or stay valid while
/// the cursor runs.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_exec_with_options(
    self_: *mut TSQueryCursor,
    query: *const TSQuery,
    node: TSNode,
    options: *const TSQueryCursorOptions,
) {
    // SAFETY: see above.
    unsafe {
        let Some(cursor) = self_.as_mut() else { return };
        cursor.start(query, node);
        if let Some(values) = options.as_ref() {
            cursor.options = options;
            cursor.progress.payload = values.payload;
        }
    }
}

/// `ts_query_cursor_did_exceed_match_limit`.
///
/// # Safety
///
/// The pointer is null or leads to a valid cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_did_exceed_match_limit(
    self_: *const TSQueryCursor,
) -> bool {
    // SAFETY: see above.
    unsafe { self_.as_ref() }.is_some_and(|cursor| cursor.did_exceed_match_limit)
}

/// `ts_query_cursor_match_limit`.
///
/// # Safety
///
/// The pointer is null or leads to a valid cursor.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_match_limit(self_: *const TSQueryCursor) -> u32 {
    // SAFETY: see above.
    unsafe { self_.as_ref() }.map_or(u32::MAX, |cursor| cursor.pool.limit)
}

/// `ts_query_cursor_set_match_limit`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_set_match_limit(self_: *mut TSQueryCursor, limit: u32) {
    // SAFETY: see above.
    if let Some(cursor) = unsafe { self_.as_mut() } {
        cursor.pool.limit = limit;
    }
}

/// The range from `start` to `end`, where an end of zero means no end.
fn checked<T: Ord + Default>(start: T, end: T, max: T) -> Option<(T, T)> {
    let end = if end == T::default() { max } else { end };
    (start <= end).then_some((start, end))
}

/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
unsafe fn set_byte_range(
    cursor: *mut TSQueryCursor,
    (start, end): (u32, u32),
    range: impl FnOnce(&mut TSQueryCursor) -> &mut TSRange,
) -> bool {
    // SAFETY: see above.
    let cursor = unsafe { cursor.as_mut() };
    let (Some(cursor), Some((start, end))) = (cursor, checked(start, end, u32::MAX)) else {
        return false;
    };
    let range = range(cursor);
    (range.start_byte, range.end_byte) = (start, end);
    cursor.check_ranges();
    true
}

/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
unsafe fn set_point_range(
    cursor: *mut TSQueryCursor,
    (start, end): (TSPoint, TSPoint),
    range: impl FnOnce(&mut TSQueryCursor) -> &mut TSRange,
) -> bool {
    // SAFETY: see above.
    let cursor = unsafe { cursor.as_mut() };
    let (Some(cursor), Some((start, end))) = (cursor, checked(start, end, WHOLE.end_point)) else {
        return false;
    };
    let range = range(cursor);
    (range.start_point, range.end_point) = (start, end);
    cursor.check_ranges();
    true
}

/// `ts_query_cursor_set_byte_range`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_set_byte_range(
    self_: *mut TSQueryCursor,
    start_byte: u32,
    end_byte: u32,
) -> bool {
    // SAFETY: see above.
    unsafe { set_byte_range(self_, (start_byte, end_byte), |c| &mut c.included_range) }
}

/// `ts_query_cursor_set_point_range`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_set_point_range(
    self_: *mut TSQueryCursor,
    start_point: TSPoint,
    end_point: TSPoint,
) -> bool {
    // SAFETY: see above.
    unsafe { set_point_range(self_, (start_point, end_point), |c| &mut c.included_range) }
}

/// `ts_query_cursor_set_containing_byte_range`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_set_containing_byte_range(
    self_: *mut TSQueryCursor,
    start_byte: u32,
    end_byte: u32,
) -> bool {
    // SAFETY: see above.
    unsafe { set_byte_range(self_, (start_byte, end_byte), |c| &mut c.containing_range) }
}

/// `ts_query_cursor_set_containing_point_range`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_set_containing_point_range(
    self_: *mut TSQueryCursor,
    start_point: TSPoint,
    end_point: TSPoint,
) -> bool {
    // SAFETY: see above.
    unsafe { set_point_range(self_, (start_point, end_point), |c| &mut c.containing_range) }
}

/// `ts_query_cursor_next_match`.
///
/// # Safety
///
/// The first pointer is null or leads to a cursor that nobody else uses.
/// `match_` can be written.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_next_match(
    self_: *mut TSQueryCursor,
    match_: *mut TSQueryMatch,
) -> bool {
    // SAFETY: see above.
    unsafe {
        let next = self_.as_mut().and_then(TSQueryCursor::next_match);
        next.is_some_and(|next| {
            store(match_, next);
            true
        })
    }
}

/// `ts_query_cursor_remove_match`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_remove_match(self_: *mut TSQueryCursor, match_id: u32) {
    // SAFETY: see above.
    if let Some(cursor) = unsafe { self_.as_mut() } {
        cursor.remove_match(match_id);
    }
}

/// `ts_query_cursor_next_capture`.
///
/// # Safety
///
/// As for [`ts_query_cursor_next_match`]. `capture_index` can be written.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_next_capture(
    self_: *mut TSQueryCursor,
    match_: *mut TSQueryMatch,
    capture_index: *mut u32,
) -> bool {
    // SAFETY: see above.
    unsafe {
        let next = self_.as_mut().and_then(TSQueryCursor::next_capture);
        next.is_some_and(|(next, index)| {
            store(match_, next);
            store(capture_index, index);
            true
        })
    }
}

/// `ts_query_cursor_set_max_start_depth`.
///
/// # Safety
///
/// The pointer is null or leads to a cursor that nobody else uses.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_query_cursor_set_max_start_depth(
    self_: *mut TSQueryCursor,
    max_start_depth: u32,
) {
    // SAFETY: see above.
    if let Some(cursor) = unsafe { self_.as_mut() } {
        cursor.max_start_depth = max_start_depth;
    }
}
