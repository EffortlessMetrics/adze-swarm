//! The parser, as in Tree-sitter's `parser.c`.

use crate::abi::*;
use crate::arena::{Arena, SharedArena};
use crate::changed_ranges::{included_range_differences, ranges_intersect};
use crate::flat::{Action, Fragile, action_of, new_parent};
use crate::generated::{GeneratedLanguage, LexTable};
use crate::language::{Lang, TableEntry};
use crate::length::Length;
use crate::lexer::Lexer;
use crate::memo::{self, Memo, Probe};
use crate::reuse::ReusableNode;
use crate::shape;
use crate::stack::{ERROR_STATE, Entry, Slice, Stack, Version};
use crate::subtree::*;
use crate::tables::Tables;
use crate::tree::Edits;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::Arc;

const MAX_VERSION_COUNT: usize = 6;
const MAX_VERSION_COUNT_OVERFLOW: usize = 4;
const MAX_SUMMARY_DEPTH: u32 = 16;
const MAX_COST_DIFFERENCE: u32 = 18 * ERROR_COST_PER_SKIPPED_TREE;
const OP_COUNT_PER_CALLBACK_CHECK: u32 = 100;
/// The lex state at the end of an extra rule, where no token is read.
const NO_LEX_STATE: u16 = u16::MAX;

/// `TokenCache`.
#[derive(Default)]
pub(crate) struct TokenCache {
    pub(crate) token: Subtree,
    last_external_token: Subtree,
    pub(crate) byte_index: u32,
}

/// `ErrorStatus`.
#[derive(Clone, Copy)]
struct ErrorStatus {
    cost: u32,
    node_count: u32,
    dynamic_precedence: i32,
    is_in_error: bool,
}

/// `ErrorComparison`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Comparison {
    TakeLeft,
    PreferLeft,
    None,
    PreferRight,
    TakeRight,
}

/// `ReduceAction`, for recovery.
#[derive(Clone, Copy)]
struct CandidateReduction {
    count: u32,
    symbol: TSSymbol,
    dynamic_precedence: i32,
    production_id: u16,
}

/// How to reduce.
#[derive(Clone, Copy)]
struct Reduction {
    symbol: TSSymbol,
    count: u32,
    dynamic_precedence: i32,
    production_id: u16,
    is_fragile: bool,
    end_of_non_terminal_extra: bool,
}

/// What is to do next in the only version.
pub(crate) struct Pending {
    pub(crate) lookahead: Subtree,
    /// The lookahead has to be read first.
    pub(crate) needs_lex: bool,
    /// The lookahead comes from the old tree.
    pub(crate) did_reuse: bool,
    /// The actions for the lookahead.
    pub(crate) entry: TableEntry,
    /// Where to read the lookahead, if that is not the state on the stack.
    pub(crate) lex_state: Option<TSStateId>,
}

/// Where a parse after an edit was when the caller stopped it.
struct Paused {
    version: Version,
    allow_node_reuse: bool,
    /// The position of the version before the step.
    before: u32,
    pending: Pending,
}

/// The mode without the external scanner.
fn lex_only(mode: TSLexerMode) -> TSLexerMode {
    TSLexerMode {
        external_lex_state: 0,
        ..mode
    }
}

/// What [`TSParser::reduce_linear`] did.
enum Reduced {
    /// This version has the new node, and this is its state.
    Done(Version, TSStateId),
    /// The result was merged into another version.
    Merged,
    /// Nothing, because there are several ways down the stack.
    NotLinear,
}

/// Deeper parts of a repetition are taken apart, so that many edits cannot
/// make one ever deeper.
const MAX_LIST_DEPTH: u32 = 48;

/// A node on the right edge of a node from the old tree.
#[derive(Clone, Copy)]
struct EdgeNode {
    tree: Subtree,
    /// The state behind its last child, where the parser reduces it.
    end_state: TSStateId,
    /// Whether it joins two stretches of a repetition.
    is_join: bool,
}

/// What [`TSParser::settle_top`] did.
enum Settled {
    Unchanged,
    /// The parts of the node are on the stack.
    Parts,
    /// The version is at an earlier place.
    WentBack,
}

/// What is before a node: a symbol, and the state before that.
type Before = (TSSymbol, TSStateId);

/// The state of a version, and the one in which to read its next token.
struct States {
    state: TSStateId,
    lex_state: TSStateId,
    /// That token, if it had to be read to compare it with one of the old tree.
    /// Nobody may read it twice: some external scanners keep more in mind than
    /// they save.
    token: Subtree,
}

/// A parse stopped before its end, because the caller wants that or because
/// the external scanner failed.
pub(crate) struct Stopped;

pub(crate) const NO_ENTRY: TableEntry = TableEntry {
    actions: null(),
    count: 0,
    is_reusable: false,
};

const NO_OPTIONS: TSParseOptions = TSParseOptions {
    payload: null_mut(),
    progress_callback: None,
};

/// `TSParser`. A caller sees only the pointer.
pub struct TSParser {
    pub(crate) lexer: Lexer,
    pub(crate) stack: Stack,
    language: Option<Arc<Tables>>,
    reduce_actions: Vec<CandidateReduction>,
    pub(crate) finished_tree: Subtree,
    trailing_extras: Vec<Subtree>,
    trailing_extras2: Vec<Subtree>,
    pub(crate) token_cache: TokenCache,
    memo: Memo,
    /// Whether `memo` can be used for this text.
    can_remember: bool,
    pub(crate) reusable_node: ReusableNode,
    /// Whether stretches of repetitions are taken over as a whole. C does not,
    /// because it calls all repetitions fragile: one edit in a list makes it
    /// shift every element behind it again.
    is_list_on: bool,
    /// Scratch space for [`Self::settle_top`].
    edge: Vec<EdgeNode>,
    parts: Vec<Entry>,
    /// See [`ts_parser_set_exact_reuse`].
    exact_reuse: bool,
    /// Whether the external scanner ran after it read the state of a token.
    did_scan: bool,
    /// The lexer and the one for keywords as tables, if the language has them.
    lex_tables: (Option<&'static LexTable>, Option<&'static LexTable>),

    /// The state of the external scanner, if there is a scanner.
    scanner: Option<*mut c_void>,
    /// The furthest place of any version.
    pub(crate) last_position: u32,
    /// Hashes of what `check_memory` looked at with this language.
    checked_changes: Box<[u64; 1024]>,
    /// The token with the state that `check_scanner` looked at last.
    checked_state: Subtree,
    /// The hash of the state that `deserialize_scanner` read last.
    last_state: u64,
    /// Whether `check_memory` saw a change that was new to it.
    has_new_change: bool,
    /// How often the scanner ran during this parse.
    scan_count: u32,
    /// Up to this count the scans are early ones, see [`Self::check_memory`].
    early_scans: u32,
    /// How many of these `check_memory` repeated.
    check_count: u32,
    /// Whether `check_memory` found something.
    did_miss_memory: bool,
    /// Scratch space for what the scanner saved.
    saved_state: Vec<u8>,

    /// Whether the way back in the old tree was not found. Then the tree is made
    /// again from the start.
    is_lost: bool,
    /// The end of the text that the versions looked at while there were several.
    fork_reach: u32,
    /// What changed in the text since the old tree.
    edits: Edits,
    /// The lowest place to which a reduction went down the stack while there are
    /// several versions.
    fork_low: u32,
    /// What the parser was about to do when the caller stopped it.
    pub(crate) stopped_at: Option<Pending>,
    paused: Option<Paused>,
    /// Whether this is a parse after an edit in the default way.
    is_after_edit: bool,
    /// See [`TSTree::is_from_start`].
    is_from_start: bool,
    scanner_buffer: Box<[u8; TREE_SITTER_SERIALIZATION_BUFFER_SIZE]>,
    accept_count: usize,
    operation_count: u32,
    old_tree: Subtree,
    included_range_differences: Vec<TSRange>,
    included_range_difference_index: usize,
    pub(crate) options: TSParseOptions,
    parse_state: TSParseState,
    /// The nodes that are still to balance.
    balance_stack: Vec<ToBalance>,
    /// Scratch space for a reduction.
    entries: Vec<Entry>,
    canceled_balancing: bool,
    /// What was left to do for the last node to balance at a stop.
    balance_rest: Option<u32>,
    has_error: bool,
    /// What `ts_parser_set_wasm_store` got.
    wasm_store: *mut c_void,
}

macro_rules! log {
    ($self:ident, $($message:tt)+) => {
        if $self.lexer.logger.log.is_some() {
            $self.lexer.log(LOG_PARSE, &format!($($message)+));
        }
    };
}

/// A hash of the state of a scanner that goes on with another one.
#[inline]
fn hash_of(hash: u64, bytes: &[u8]) -> u64 {
    let mix = |hash: u64, word: u64| {
        let hash = (hash ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        hash ^ hash >> 32
    };
    // The last word can have some bytes of the one before it.
    let rest = if let Some(rest) = bytes.last_chunk() {
        u64::from_le_bytes(*rest)
    } else if let (Some(first), Some(last)) = (bytes.first_chunk(), bytes.last_chunk()) {
        u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << 32
    } else if let [first, .., last] = bytes {
        let middle = bytes.get(1).unwrap_or(last);
        u64::from(u32::from_le_bytes([*first, *middle, *last, 0]))
    } else {
        bytes.first().copied().unwrap_or_default().into()
    };
    let words = bytes.as_chunks::<8>().0.iter();
    let hash = words.fold(hash, |hash, word| mix(hash, u64::from_le_bytes(*word)));
    mix(hash ^ (bytes.len() as u64) << 56, rest)
}

/// How many scans of a parse [`TSParser::check_memory`] repeats at most, and one
/// in how many after that.
const MAX_CHECKS: u32 = 4096;
const CHECK_ONE_IN: u32 = 64;
/// Of the scans that read more bytes than this, it repeats one of each kind.
const LONG_SCAN: u32 = 1024;
/// Of those with a change that is new to it, it repeats one in so many.
const CHECK_ONE_NEW_IN: u32 = 8;

/// `ts_language_symbol_name`.
fn symbol_name<'a>(language: &Tables, symbol: TSSymbol) -> std::borrow::Cow<'a, str> {
    match symbol {
        SYM_ERROR => "ERROR".into(),
        SYM_ERROR_REPEAT => "_ERROR".into(),
        _ if u32::from(symbol) < language.symbol_count() + language.alias_count() => {
            // SAFETY: the language is valid and has a name for each symbol.
            unsafe {
                let names = (&raw const (*language.as_ptr()).symbol_names).read();
                CStr::from_ptr(names.add(usize::from(symbol)).read()).to_string_lossy()
            }
        }
        _ => "(null)".into(),
    }
}

/// `ts_subtree_compare`.
fn compare(left: Subtree, right: Subtree) -> std::cmp::Ordering {
    let mut pending = vec![(left, right)];
    while let Some((left, right)) = pending.pop() {
        let key = |tree: Subtree| (tree.symbol(), tree.child_count());
        let order = key(left).cmp(&key(right));
        if order.is_ne() {
            return order;
        }
        let children = left.children().iter().zip(right.children());
        pending.extend(children.rev().map(|(&left, &right)| (left, right)));
    }
    std::cmp::Ordering::Equal
}

/// An element of a repetition.
struct Element {
    tree: Subtree,
    state: TSStateId,
    /// The extras before it.
    extras: Vec<Subtree>,
}

/// A node with the shape that it has in a parse from the start, before
/// `ts_parser__balance_subtree`. Parts of the old tree have another one.
#[derive(Clone)]
enum Shape {
    /// A node, and the state in which it begins.
    Node(Subtree, TSStateId),
    /// The first elements of a repetition with this symbol, at least two. Each
    /// but the first one was joined with all before it.
    Stretch(TSSymbol, Rc<Vec<Element>>, usize),
}

impl Shape {
    /// If this is a repetition, take it as one.
    fn unfold(self, language: &Tables) -> Self {
        let Self::Node(root, state) = self else {
            return self;
        };
        if !is_join(language, root, state) {
            return self;
        }
        let mut elements = Vec::new();
        let mut extras = Vec::new();
        let mut pending = vec![(root, state)];
        while let Some((tree, state)) = pending.pop() {
            if tree.is_extra() {
                extras.push(tree);
            } else if is_join(language, tree, state) {
                let parts: Vec<_> = with_states(language, tree, state).collect();
                pending.extend(parts.into_iter().rev());
            } else {
                let extras = std::mem::take(&mut extras);
                elements.push(Element {
                    tree,
                    state,
                    extras,
                });
            }
        }
        let count = elements.len();
        Self::Stretch(root.symbol(), Rc::new(elements), count)
    }

    /// The symbol, and the number of children.
    fn key(&self) -> (TSSymbol, usize) {
        match self {
            Self::Node(tree, _) => (tree.symbol(), tree.child_count() as usize),
            Self::Stretch(symbol, elements, count) => {
                let last = elements.get(count - 1);
                (*symbol, 2 + last.map_or(0, |last| last.extras.len()))
            }
        }
    }

    fn children(&self, language: &Tables) -> Vec<Self> {
        match self {
            Self::Node(tree, state) => with_states(language, *tree, *state)
                .map(|(child, state)| Self::Node(child, state))
                .collect(),
            Self::Stretch(symbol, elements, count) => {
                let before = match elements.first() {
                    Some(first) if *count == 2 => Self::Node(first.tree, first.state),
                    _ => Self::Stretch(*symbol, elements.clone(), count - 1),
                };
                let mut children = vec![before];
                if let Some(last) = elements.get(count - 1) {
                    children.extend(last.extras.iter().map(|&tree| Self::Node(tree, last.state)));
                    children.push(Self::Node(last.tree, last.state));
                }
                children
            }
        }
    }
}

/// [`compare`] for nodes that begin in this state and can have parts of the old
/// tree in them.
fn compare_shapes(
    language: &Tables,
    state: TSStateId,
    left: Subtree,
    right: Subtree,
) -> std::cmp::Ordering {
    let mut pending = vec![(Shape::Node(left, state), Shape::Node(right, state))];
    while let Some((left, right)) = pending.pop() {
        if let (Shape::Node(left, _), Shape::Node(right, _)) = (&left, &right)
            && left == right
        {
            continue;
        }
        let (left, right) = (left.unfold(language), right.unfold(language));
        let order = left.key().cmp(&right.key());
        if order.is_ne() {
            return order;
        }
        let children = (left.children(language).into_iter()).zip(right.children(language));
        pending.extend(children.rev());
    }
    std::cmp::Ordering::Equal
}

/// `ts_parser__compare_versions`.
fn compare_versions(a: ErrorStatus, b: ErrorStatus) -> Comparison {
    if !a.is_in_error && b.is_in_error {
        return if a.cost < b.cost {
            Comparison::TakeLeft
        } else {
            Comparison::PreferLeft
        };
    }
    if a.is_in_error && !b.is_in_error {
        return if b.cost < a.cost {
            Comparison::TakeRight
        } else {
            Comparison::PreferRight
        };
    }
    let is_far = |less: ErrorStatus, more: ErrorStatus| {
        (more.cost - less.cost).wrapping_mul(1 + less.node_count) > MAX_COST_DIFFERENCE
    };
    if a.cost < b.cost {
        return if is_far(a, b) {
            Comparison::TakeLeft
        } else {
            Comparison::PreferLeft
        };
    }
    if b.cost < a.cost {
        return if is_far(b, a) {
            Comparison::TakeRight
        } else {
            Comparison::PreferRight
        };
    }
    match a.dynamic_precedence.cmp(&b.dynamic_precedence) {
        std::cmp::Ordering::Greater => Comparison::PreferLeft,
        std::cmp::Ordering::Less => Comparison::PreferRight,
        std::cmp::Ordering::Equal => Comparison::None,
    }
}

/// `ts_subtree_array_remove_trailing_extras`.
fn remove_trailing_extras(trees: &mut Vec<Subtree>, extras: &mut Vec<Subtree>) {
    extras.clear();
    let is_extra = |tree: &&Subtree| tree.is_extra();
    let count = trees.iter().rev().take_while(is_extra).count();
    extras.extend(trees.drain(trees.len() - count..));
}

fn release_all(trees: &mut Vec<Subtree>, arena: &mut Arena) {
    for tree in trees.drain(..) {
        tree.release(arena);
    }
}

/// `ts_subtree_new_error_node`.
fn new_error_node(
    arena: &mut Arena,
    children: &[Subtree],
    is_extra: bool,
    language: &Tables,
) -> Subtree {
    let tree = Subtree::new_node(arena, SYM_ERROR, children, 0, language.lang());
    // SAFETY: the node is new, and the caller has the lock.
    unsafe { tree.with_flag(flag::EXTRA, is_extra) }
}

impl TSParser {
    /// The same as [`ts_parser_set_language`] for a language that Adze
    /// generated. The parser then runs the lexer from its tables, which is
    /// faster than a call for each character.
    ///
    /// # Safety
    ///
    /// Adze's generator made the language with all that it points to, and nobody
    /// changed it. The tables of the lexers do the same as its functions.
    pub unsafe fn set_generated_language(&mut self, language: &'static GeneratedLanguage) -> bool {
        // SAFETY: the parser is valid, and the language lives forever.
        let did_set = unsafe { ts_parser_set_language(self, &language.language) };
        if did_set {
            self.lex_tables = (Some(language.lexer), language.keyword_lexer);
        }
        did_set
    }

    /// Choose how a parse after an edit uses the old tree. Set it before the
    /// first parse, for it also decides what a token is said to depend on.
    ///
    /// By default the new tree is in all respects, parse states included, the
    /// one that C gives for a parse of the new text from the start. So
    /// `ts_tree_get_changed_ranges` gives the ranges that C finds between two
    /// trees that were both parsed from the start, and a few more where C does
    /// not see that a visible node came or went. Long lists are taken over in
    /// whole stretches, which makes it fast.
    ///
    /// With `true` the parser takes the same steps as C and gives the tree that
    /// C gives after the edit. That takes longer the longer a list is. Some
    /// nodes then have the parse state of another place, and rarely, for
    /// instance after mistakes in the text, the nodes themselves are not those
    /// of a parse from the start.
    pub fn set_exact_reuse(&mut self, exact: bool) {
        self.exact_reuse = exact;
    }

    /// `ts_parser_new`.
    fn new() -> Self {
        Self {
            lexer: Lexer::new(),
            stack: Stack::new(),
            language: None,
            reduce_actions: Vec::new(),
            finished_tree: Subtree::NULL,
            trailing_extras: Vec::new(),
            trailing_extras2: Vec::new(),
            token_cache: TokenCache::default(),
            memo: Memo::new(),
            can_remember: false,
            reusable_node: ReusableNode::default(),
            is_list_on: false,
            edge: Vec::new(),
            parts: Vec::new(),
            exact_reuse: false,
            did_scan: false,
            lex_tables: (None, None),

            scanner: None,
            last_position: 0,
            checked_changes: Box::new([0; 1024]),
            checked_state: Subtree::NULL,
            last_state: 0,
            has_new_change: false,
            scan_count: 0,
            early_scans: 0,
            check_count: 0,
            did_miss_memory: false,
            saved_state: Vec::new(),

            is_lost: false,
            fork_reach: 0,
            edits: Edits::default(),
            fork_low: u32::MAX,
            stopped_at: None,
            paused: None,
            is_after_edit: false,
            is_from_start: true,
            scanner_buffer: Box::new([0; TREE_SITTER_SERIALIZATION_BUFFER_SIZE]),
            accept_count: 0,
            operation_count: 0,
            old_tree: Subtree::NULL,
            included_range_differences: Vec::new(),
            included_range_difference_index: 0,
            options: NO_OPTIONS,
            parse_state: TSParseState {
                payload: null_mut(),
                current_byte_offset: 0,
                has_error: false,
            },
            balance_stack: Vec::new(),
            entries: Vec::new(),
            canceled_balancing: false,
            balance_rest: None,
            has_error: false,
            wasm_store: null_mut(),
        }
    }

    /// `ts_parser__is_empty_node`.
    fn is_empty_rule(language: &Tables, symbol: TSSymbol) -> bool {
        (language.token_count()..language.symbol_count()).contains(&symbol.into())
    }

    /// `ts_parser__breakdown_top_of_stack`.
    fn breakdown_top_of_stack(&mut self, language: &Tables, version: Version) -> bool {
        let mut did_break_down = false;
        loop {
            let slices = self.stack.pop_pending(version, self.lexer.hold.get());
            if slices.is_empty() {
                self.stack.recycle_slices(slices);
                return did_break_down;
            }
            did_break_down = true;
            let mut is_pending = false;
            for slice in &slices {
                let Some((&parent, others)) = slice.subtrees.split_first() else {
                    continue;
                };
                let mut state = self.stack.state(slice.version);
                for &child in parent.children() {
                    // An empty node is at the end of the text, and so is all
                    // that follows. It would end the breakdown too early.
                    if child.child_count() == 0 && Self::is_empty_rule(language, child.symbol()) {
                        break;
                    }
                    is_pending = child.child_count() > 0;
                    if child.is_error() {
                        state = ERROR_STATE;
                    } else if !child.is_extra() {
                        state = language.next_state(state, child.symbol());
                    }
                    child.retain(self.lexer.hold.get());
                    self.stack.push(slice.version, child, is_pending, state);
                }
                for &tree in others {
                    self.stack.push(slice.version, tree, false, state);
                }
                log!(
                    self,
                    "breakdown_top_of_stack tree:{}",
                    symbol_name(language, parent.symbol())
                );
                parent.release(self.lexer.hold.get());
            }
            self.stack.recycle_slices(slices);
            if !is_pending {
                return did_break_down;
            }
        }
    }

    /// `ts_parser__breakdown_lookahead`.
    fn breakdown_lookahead(
        &mut self,
        language: &Tables,
        lookahead: Subtree,
        state: TSStateId,
    ) -> Subtree {
        let mut did_descend = false;
        let mut tree = self.reusable_node.tree();
        let is_list_on = self.is_list_on;
        let state_of = |tree: Subtree| {
            if is_list_on {
                tree.list_state()
            } else {
                tree.parse_state()
            }
        };
        while !tree.is_null() && tree.child_count() > 0 && state_of(tree) != state {
            log!(
                self,
                "state_mismatch sym:{}",
                symbol_name(language, tree.symbol())
            );
            self.reusable_node.descend();
            tree = self.reusable_node.tree();
            did_descend = true;
        }
        if !did_descend {
            return lookahead;
        }
        self.replace_lookahead(lookahead, tree)
    }

    /// Use the first part of the lookahead in its place.
    fn replace_lookahead(&mut self, lookahead: Subtree, part: Subtree) -> Subtree {
        let arena = self.lexer.hold.get();
        part.retain(arena);
        let part = if self.exact_reuse || part.is_null() {
            part
        } else {
            part.with_leaf_state(lookahead.leaf_parse_state(), arena)
        };
        lookahead.release(arena);
        part
    }

    /// `ts_parser__version_status`.
    fn version_status(&mut self, version: Version) -> ErrorStatus {
        let is_paused = self.stack.is_paused(version);
        let extra_cost = ERROR_COST_PER_SKIPPED_TREE * u32::from(is_paused);
        ErrorStatus {
            cost: self.stack.error_cost(version) + extra_cost,
            node_count: self.stack.node_count_since_error(version),
            dynamic_precedence: self.stack.dynamic_precedence(version),
            is_in_error: is_paused || self.stack.state(version) == ERROR_STATE,
        }
    }

    /// `ts_parser__better_version_exists`, for a version that is not in an
    /// error.
    fn better_version_exists(&mut self, version: Version, cost: u32) -> bool {
        if !self.finished_tree.is_null() && self.finished_tree.error_cost() <= cost {
            return true;
        }
        let position = self.stack.position(version).bytes;
        let status = ErrorStatus {
            cost,
            is_in_error: false,
            dynamic_precedence: self.stack.dynamic_precedence(version),
            node_count: self.stack.node_count_since_error(version),
        };
        for other in 0..self.stack.version_count() {
            if other == version
                || !self.stack.is_active(other)
                || self.stack.position(other).bytes < position
            {
                continue;
            }
            match compare_versions(status, self.version_status(other)) {
                Comparison::TakeRight => return true,
                Comparison::PreferRight if self.stack.can_merge(other, version) => return true,
                _ => {}
            }
        }
        false
    }

    /// `ts_parser__external_scanner_create`.
    fn create_scanner(&mut self, language: &Tables) {
        let functions = language.external_scanner();
        if let (false, Some(create)) = (functions.states.is_null(), functions.create) {
            // SAFETY: the language is valid, see `Lang`.
            self.scanner = Some(unsafe { create() });
        }
    }

    /// `ts_parser__external_scanner_destroy`.
    fn destroy_scanner(&mut self) {
        let language = self.language.as_ref();
        let destroy = language.and_then(|it| it.external_scanner().destroy);
        if let (Some(scanner), Some(destroy)) = (self.scanner.take(), destroy)
            && !scanner.is_null()
        {
            // SAFETY: `create` of the same language made this.
            unsafe { destroy(scanner) };
        }
    }

    fn scanner_payload(&self) -> *mut c_void {
        self.scanner.unwrap_or(null_mut())
    }

    /// `ts_parser__external_scanner_serialize`.
    fn serialize_scanner(&mut self, language: &Tables) -> usize {
        let Some(serialize) = language.external_scanner().serialize else {
            return 0;
        };
        let buffer = self.scanner_buffer.as_mut_ptr().cast::<c_char>();
        // SAFETY: the buffer has the size that the interface promises.
        let length = unsafe { serialize(self.scanner_payload(), buffer) };
        (length as usize).min(TREE_SITTER_SERIALIZATION_BUFFER_SIZE)
    }

    /// `ts_parser__external_scanner_deserialize`.
    #[inline(always)]
    fn deserialize_scanner(&mut self, language: &Tables, token: Subtree) {
        let Some(deserialize) = language.external_scanner().deserialize else {
            return;
        };
        // The same state again tells nothing new, and neither does a change that
        // `check_memory` has seen before.
        let is_sure = self.exact_reuse
            || token == self.checked_state
            || self.has_pure_scanner()
            || self.scan_count >= self.early_scans
                && !self.has_new_change
                && self.stack.version_count() == 1;
        if !is_sure && !self.is_known_change(token) {
            self.deserialize_and_check(language, deserialize, token);
            return;
        }
        self.checked_state = token;
        let bytes = token.scanner_state().map(ScannerState::bytes);
        let (data, length) = bytes.map_or((null(), 0), |bytes| (bytes.as_ptr(), bytes.len()));
        // SAFETY: the bytes come from `serialize` of the same scanner.
        unsafe { deserialize(self.scanner_payload(), data.cast(), length as u32) };
        self.did_scan = false;
    }

    /// Whether the scanner went from the last state to this one before.
    fn is_known_change(&mut self, token: Subtree) -> bool {
        if self.scan_count < self.early_scans {
            return false;
        }
        let mut is_known = !std::mem::take(&mut self.has_new_change);
        if self.stack.version_count() > 1 {
            let bytes = token.scanner_state().map(ScannerState::bytes);
            let hash = hash_of(0, bytes.unwrap_or_default());
            let change = self.last_state.rotate_left(21) ^ hash;
            self.last_state = hash;
            is_known &= !self.is_new(change);
        }
        is_known
    }

    /// The rest of [`Self::deserialize_scanner`].
    #[cold]
    fn deserialize_and_check(
        &mut self,
        language: &Tables,
        deserialize: unsafe extern "C" fn(*mut c_void, *const c_char, u32),
        token: Subtree,
    ) {
        let bytes = token.scanner_state().map(ScannerState::bytes);
        let (data, length) = bytes.map_or((null(), 0), |bytes| (bytes.as_ptr(), bytes.len()));
        self.checked_state = token;
        self.saved_state.clear();
        self.saved_state.extend(bytes.unwrap_or_default());
        // SAFETY: the bytes come from `serialize` of the same scanner.
        unsafe { deserialize(self.scanner_payload(), data.cast(), length as u32) };
        self.did_scan = false;
        // That of reStructuredText writes to them instead.
        let now = token.scanner_state().map(ScannerState::bytes);
        if now.unwrap_or_default() != self.saved_state {
            self.lexer.hold.get().has_forgetful_scanner = true;
            return;
        }
        self.check_scanner(language, token);
        // That of XML drops what it saves.
        // SAFETY: as above.
        unsafe { deserialize(self.scanner_payload(), data.cast(), length as u32) };
    }

    /// See whether the scanner knows more than it has read from this token. For
    /// instance, that of Bash finds the heredocs again that it had before.
    fn check_scanner(&mut self, language: &Tables, token: Subtree) {
        let length = self.serialize_scanner(language);
        let saved = token.scanner_state().map(ScannerState::bytes);
        if saved.is_some() && saved == self.scanner_buffer.get(..length) {
            return;
        }
        // Not each scanner saves the same again. What does a new one do?
        // Zeros, to notice a scanner that does not write all that it counts.
        let mut buffer = [0; TREE_SITTER_SERIALIZATION_BUFFER_SIZE];
        let Some(other) = with_new_scanner(language, token, &mut buffer, |_| true) else {
            return;
        };
        if buffer.get(..other) != self.scanner_buffer.get(..length) {
            self.lexer.hold.get().has_forgetful_scanner = true;
        }
    }

    /// Whether a check with this hash is a new one. Remembers it.
    #[inline]
    fn is_new(&mut self, hash: u64) -> bool {
        (self.checked_changes.get_mut(hash as usize % 1024))
            .is_none_or(|entry| std::mem::replace(entry, hash) != hash)
    }

    /// See whether the scanner did what it just did only because it remembers
    /// what it did not save. That of OCaml does so for the names of quoted
    /// strings, and that of Agda for tokens that it has yet to give. A new
    /// scanner has to do the same.
    ///
    /// That takes as long as the scan. So look at each kind of token with each
    /// state of the scanner before and after it, at all tokens of a parse after
    /// an edit and of the first parses with a language, and then at some.
    /// `length` is that of the new state if the scanner found a token.
    #[inline(always)]
    fn check_memory(
        &mut self,
        language: &Tables,
        mode: TSLexerMode,
        last: Subtree,
        place: (Length, Option<u32>),
        length: Option<usize>,
    ) {
        self.scan_count = self.scan_count.wrapping_add(1);
        let is_early = self.scan_count < self.early_scans;
        // Some scans read up to the end of the text, and there can be many.
        let is_long = self.lexer.position().bytes.wrapping_sub(place.0.bytes) > LONG_SCAN;
        let mut must_check = !is_long
            && (self.scan_count.is_multiple_of(CHECK_ONE_IN)
                || is_early && self.scan_count <= MAX_CHECKS);
        // That of YAML saves the place in the text, so each of its changes is a
        // new one.
        let can_check = is_early || self.check_count <= self.scan_count / CHECK_ONE_NEW_IN;
        if can_check && !must_check && (is_long || length.is_some()) {
            must_check = self.is_new_scan(mode, last, length);
        }
        if must_check {
            self.has_new_change = true;
            self.check_count += 1;
            if !self.has_forgetful_scanner() {
                self.scan_again(language, mode, last, place, length);
            }
        }
    }

    /// Whether the scanner did not find this token in this state before.
    fn is_new_scan(&mut self, mode: TSLexerMode, last: Subtree, length: Option<usize>) -> bool {
        let old = last.scanner_state().map(ScannerState::bytes);
        let new = length.and_then(|length| self.scanner_buffer.get(..length));
        let symbol = length.map_or(TSSymbol::MAX, |_| self.lexer.data.result_symbol);
        let first = u64::from(symbol) << 48
            | u64::from(mode.external_lex_state) << 32
            | length.unwrap_or_default() as u64;
        let hash = hash_of(first, old.unwrap_or_default());
        self.is_new(hash_of(hash, new.unwrap_or_default()))
    }

    /// The rest of [`Self::check_memory`].
    #[cold]
    fn scan_again(
        &mut self,
        language: &Tables,
        mode: TSLexerMode,
        last: Subtree,
        place: (Length, Option<u32>),
        length: Option<usize>,
    ) {
        let Some(scan) = language.external_scanner().scan else {
            return;
        };
        let lexer = &mut self.lexer;
        let (start, end) = (lexer.token_start(), lexer.token_end());
        let (symbol, did_get_column) = (lexer.data.result_symbol, lexer.did_get_column);
        let logger = lexer.logger;
        lexer.logger.log = None;
        lexer.reset(place.0);
        lexer.set_column(place.1);
        lexer.start();
        let valid = language.enabled_external_tokens(mode.external_lex_state);
        // Zeros, to notice a scanner that does not write all that it counts.
        let mut buffer = [0; TREE_SITTER_SERIALIZATION_BUFFER_SIZE];
        let other = with_new_scanner(language, last, &mut buffer, |payload| {
            // SAFETY: as in `scan`.
            unsafe { scan(payload, (&raw mut *lexer).cast(), valid) }
        });
        lexer.finish(0);
        let is_same = lexer.data.result_symbol == symbol && lexer.token_end().bytes == end.bytes;
        let other = other.and_then(|other| buffer.get(..other));
        let new = length.and_then(|length| self.scanner_buffer.get(..length));
        self.did_miss_memory |= other != new || new.is_some() && !is_same;
        lexer.set_token(start, end, symbol);
        lexer.did_get_column = did_get_column;
        lexer.logger = logger;
    }

    /// `ts_parser__external_scanner_scan`.
    fn scan(&mut self, language: &Tables, external_lex_state: u16) -> bool {
        let Some(scan) = language.external_scanner().scan else {
            return false;
        };
        self.did_scan = true;
        let valid = language.enabled_external_tokens(external_lex_state);
        let payload = self.scanner_payload();
        let lexer = (&raw mut self.lexer).cast::<TSLexer>();
        // SAFETY: the scanner gets the whole lexer, and nobody else uses it
        // during the call.
        unsafe { scan(payload, lexer, valid) }
    }

    fn external_symbol(&self, language: &Tables) -> TSSymbol {
        let map = language.external_scanner().symbol_map;
        let index = usize::from(self.lexer.data.result_symbol);
        // SAFETY: the scanner gave the index of one of its tokens.
        unsafe { map.add(index).read() }
    }

    /// `ts_parser__can_reuse_first_leaf`.
    fn can_reuse_first_leaf(
        language: &Tables,
        state: TSStateId,
        tree: Subtree,
        entry: TableEntry,
    ) -> bool {
        let leaf_symbol = tree.leaf_symbol();
        let mode = language.lex_mode(state);
        let leaf_mode = language.lex_mode(tree.leaf_parse_state());
        // At the end of an extra rule the lexer reads nothing.
        if mode.lex_state == NO_LEX_STATE {
            return false;
        }
        let is_word = leaf_symbol == language.keyword_capture_token();
        // The token was read in a state with the same tokens.
        if entry.count > 0
            && leaf_mode == mode
            && (!is_word || !tree.is_keyword() && tree.parse_state() == state)
        {
            return true;
        }
        // Empty tokens depend on what else could be there.
        if tree.size().bytes == 0 && leaf_symbol != SYM_END {
            return false;
        }
        mode.external_lex_state == 0
            && entry.is_reusable
            && (!is_word || leaf_mode.reserved_word_set_id == mode.reserved_word_set_id)
    }

    /// `ts_parser__lex`. Null at the end of an extra rule.
    fn lex(&mut self, language: &Tables, version: Version, parse_state: TSStateId) -> Subtree {
        let position = self.stack.position(version);
        self.lex_at(language, version, parse_state, position)
    }

    /// The same at a given position. The version is that of the stack, which
    /// may be flat.
    pub(crate) fn lex_at(
        &mut self,
        language: &Tables,
        version: Version,
        parse_state: TSStateId,
        start_position: Length,
    ) -> Subtree {
        let mut mode = language.lex_mode(parse_state);
        if mode.lex_state == NO_LEX_STATE {
            log!(self, "no_lookahead_after_non_terminal_extra");
            return Subtree::NULL;
        }
        let external_token = self.stack.last_external_token(version);
        let mut error_mode = parse_state == ERROR_STATE;
        let mut skipped: Option<(Length, Length, i32)> = None;
        let mut called_get_column = false;
        // Over an empty token of the external scanner.
        let mut did_pass = false;
        let mut lookahead_end = 0;
        // Length of the state of the scanner, and whether it changed.
        let mut external: Option<(usize, bool)> = None;
        let mut probe = None;
        // The same as `lookahead_end`, without what a scanner with data read.
        let mut own_end = 0;
        let has_pure_scanner = self.has_pure_scanner();
        if !error_mode && (mode.external_lex_state == 0 || has_pure_scanner) {
            if let Some(token) = self.remembered(language, parse_state, mode, start_position.bytes)
            {
                return token;
            }
            probe = self.probe(mode, start_position.bytes);
        }
        self.lexer.reset(start_position);
        loop {
            let position = self.lexer.position();
            let column = self.lexer.column();
            if mode.external_lex_state != 0 {
                log!(
                    self,
                    "lex_external state:{}, row:{}, column:{}",
                    mode.external_lex_state,
                    position.extent.row,
                    position.extent.column
                );
                self.lexer.start();
                self.deserialize_scanner(language, external_token);
                let mut found = self.scan(language, mode.external_lex_state);
                called_get_column |= self.lexer.did_get_column;
                lookahead_end = self.lexer.finish(lookahead_end);
                let length = found.then(|| self.serialize_scanner(language));
                if !self.exact_reuse && !has_pure_scanner {
                    self.check_memory(language, mode, external_token, (position, column), length);
                }
                if let Some(length) = length {
                    let old = external_token.scanner_state().map(ScannerState::bytes);
                    let new = self.scanner_buffer.get(..length);
                    let changed = !is_same_state(old.unwrap_or_default(), new.unwrap_or_default());
                    // An empty token that changes nothing would come again and
                    // again.
                    if self.lexer.token_end().bytes <= position.bytes && !changed {
                        let symbol = self.external_symbol(language);
                        let next_state = language.next_state(parse_state, symbol);
                        if error_mode
                            || !self
                                .stack
                                .has_advanced_since_error(version, self.lexer.hold.get())
                            || next_state == parse_state
                        {
                            log!(
                                self,
                                "ignore_empty_external_token symbol:{}",
                                symbol_name(language, symbol)
                            );
                            found = false;
                            did_pass = true;
                            // Another parse state could take it.
                            probe = None;
                        }
                    }
                    if found {
                        external = Some((length, changed));
                        break;
                    }
                }
                if !error_mode && !called_get_column && !has_pure_scanner && !did_pass {
                    let mode = lex_only(mode);
                    if let Some(token) =
                        (self.remembered(language, parse_state, mode, position.bytes))
                            .and_then(|token| token.looking_ahead_to(lookahead_end, position.bytes))
                    {
                        return token;
                    }
                    probe = self.probe(mode, position.bytes);
                }
                self.lexer.reset(position);
                self.lexer.set_column(column);
            }
            log!(
                self,
                "lex_internal state:{}, row:{}, column:{}",
                mode.lex_state,
                position.extent.row,
                position.extent.column
            );
            self.lexer.start();
            let found = self.call_lexer(language.lex_fn(), self.lex_tables.0, mode.lex_state);
            own_end = self
                .lexer
                .finish(if has_pure_scanner { lookahead_end } else { 0 });
            lookahead_end = own_end.max(lookahead_end);
            if found {
                break;
            }
            if !error_mode {
                error_mode = true;
                mode = language.lex_mode(ERROR_STATE);
                self.lexer.reset(start_position);
                continue;
            }
            let (error_start, error_end, character) = skipped.unwrap_or_else(|| {
                log!(self, "skip_unrecognized_character");
                let start = self.lexer.token_start();
                (start, start, self.lexer.data.lookahead)
            });
            skipped = Some((error_start, error_end, character));
            if self.lexer.position().bytes == error_end.bytes {
                if self.lexer.is_at_end() {
                    self.lexer.data.result_symbol = SYM_ERROR;
                    break;
                }
                let lexer = (&raw mut self.lexer).cast::<TSLexer>();
                // SAFETY: the pointer leads to the whole lexer.
                unsafe { (self.lexer.data.advance)(lexer, false) };
            }
            skipped = Some((error_start, self.lexer.position(), character));
        }
        let result = if let Some((error_start, error_end, character)) = skipped {
            let lookahead_bytes = lookahead_end.wrapping_sub(error_end.bytes);
            Subtree::new_error(
                self.lexer.hold.get(),
                character,
                error_start.minus(start_position),
                error_end.minus(error_start),
                lookahead_bytes,
                parse_state,
            )
        } else {
            let token = self.new_token(
                language,
                parse_state,
                start_position,
                lookahead_end,
                (flag::DEPENDS_ON_COLUMN * u16::from(called_get_column))
                    | (flag::RIVAL * u16::from(did_pass)),
                external,
            );
            if let (Some(probe), false) = (probe, error_mode || called_get_column)
                && external.is_none()
            {
                let reach = own_end.wrapping_sub(start_position.bytes);
                self.remember(
                    language,
                    &probe,
                    start_position.bytes,
                    mode.lex_state,
                    token,
                    reach,
                );
            }
            token
        };
        if self.lexer.logger.log.is_some() {
            let name = symbol_name(language, result.symbol());
            let text = escape(&name);
            let size = result.total_size().bytes;
            log!(self, "lexed_lookahead sym:{text}, size:{size}");
        }
        result
    }

    fn call_lexer(
        &mut self,
        function: Option<LexFn>,
        table: Option<&LexTable>,
        state: u16,
    ) -> bool {
        if let Some(table) = table
            && self.lexer.logger.log.is_none()
        {
            return self.lexer.run(table, state);
        }
        let Some(function) = function else {
            return false;
        };
        let lexer = (&raw mut self.lexer).cast::<TSLexer>();
        // SAFETY: the function gets the whole lexer, and nobody else uses it
        // during the call.
        unsafe { function(lexer, state) }
    }

    /// The end of `ts_parser__lex`: make the token that the lexer found.
    /// The token at a position, if a token with the same text was there before.
    #[inline]
    pub(crate) fn remembered(
        &self,
        language: &Tables,
        parse_state: TSStateId,
        mode: TSLexerMode,
        position: u32,
    ) -> Option<Subtree> {
        let text = self.text_to_remember(position)?;
        // SAFETY: the text is long enough.
        let entry = unsafe { (self.memo).find(text, mode.lex_state, mode.external_lex_state) }?;
        let keyword = entry.keyword_symbol;
        let is_keyword = keyword != 0
            && (language.has_actions(parse_state, keyword)
                || language.is_reserved_word(parse_state, keyword));
        let token = if is_keyword {
            entry.keyword
        } else {
            entry.token
        };
        Some(Subtree::from_template(token, parse_state))
    }

    /// The text at a position if it can be looked up. At the start there can be
    /// a byte order mark.
    #[inline]
    fn text_to_remember(&self, position: u32) -> Option<*const u8> {
        if !self.can_remember || position == 0 {
            return None;
        }
        self.lexer.text_at(position, memo::MARGIN)
    }

    /// What to look up for the next token with this text.
    fn probe(&self, mode: TSLexerMode, position: u32) -> Option<Probe> {
        let text = self.text_to_remember(position)?;
        // SAFETY: the text is long enough.
        unsafe { (self.memo).probe(text, mode.lex_state, mode.external_lex_state) }
    }

    /// Whether the scanner has no data, so that its answers can be remembered.
    #[inline]
    pub(crate) fn has_pure_scanner(&self) -> bool {
        self.scanner_payload().is_null()
    }

    /// Remember the token that [`Self::new_token`] has just made.
    fn remember(
        &mut self,
        language: &Tables,
        probe: &Probe,
        start: u32,
        lex_state: u16,
        token: Subtree,
        reach: u32,
    ) {
        if probe.has_newline() && token.padding().bytes < probe.space {
            self.memo.set_newline_tokens(lex_state);
            return;
        }
        let end = token.total_size().bytes;
        let Some(mut template) = token.template(reach.wrapping_sub(end)) else {
            return;
        };
        let word = language.keyword_capture_token();
        // The lexer for keywords may have read more.
        let reach = reach.max(
            self.lexer
                .position()
                .bytes
                .wrapping_add(1)
                .wrapping_sub(start),
        );
        let mut keyword = None;
        if token.is_keyword() {
            let symbol = self.lexer.data.result_symbol;
            if word > 255 || symbol > 255 {
                return;
            }
            // SAFETY: an inline token is a value.
            unsafe {
                template = template.with_symbol(word, language.lang());
                if self.lexer.token_end().bytes == start.wrapping_add(end) && symbol != 0 {
                    keyword = Some((template.with_symbol(symbol, language.lang()), symbol));
                }
            }
        }
        let tree_bytes = || self.lexer.hold.get().size();
        (self.memo).insert(probe, reach, template, keyword, tree_bytes);
    }

    fn new_token(
        &mut self,
        language: &Tables,
        parse_state: TSStateId,
        start_position: Length,
        lookahead_end: u32,
        flags: u16,
        external: Option<(usize, bool)>,
    ) -> Subtree {
        let (start, end) = (self.lexer.token_start(), self.lexer.token_end());
        let mut symbol = self.lexer.data.result_symbol;
        let mut flags = flags;
        if external.is_some() {
            symbol = self.external_symbol(language);
            flags |= flag::EXTERNAL_TOKENS;
        } else if symbol == language.keyword_capture_token() && symbol != 0 {
            self.lexer.reset(start);
            self.lexer.start();
            if self.call_lexer(language.keyword_lex_fn(), self.lex_tables.1, 0) {
                flags |= flag::KEYWORD;
                let keyword = self.lexer.data.result_symbol;
                if self.lexer.token_end().bytes == end.bytes
                    && (language.has_actions(parse_state, keyword)
                        || language.is_reserved_word(parse_state, keyword))
                {
                    symbol = keyword;
                }
            }
        }
        let leaf = Leaf {
            symbol,
            padding: start.minus(start_position),
            size: end.minus(start),
            lookahead_bytes: lookahead_end.wrapping_sub(end.bytes),
            parse_state,
            flags,
        };
        let arena = self.lexer.hold.get();
        let result = Subtree::new_leaf(arena, leaf, language.symbol_metadata(symbol));
        if let Some((length, changed)) = external {
            let bytes = self.scanner_buffer.get(..length);
            let scanner = ScannerState::new(arena, bytes.unwrap_or_default());
            // SAFETY: a token of the scanner is never inline. This one is new.
            unsafe {
                result.header_mut().detail = Detail { scanner };
                return result.with_flag(flag::SCANNER_STATE_CHANGE, changed);
            }
        }
        result
    }

    /// `ts_parser__get_cached_token`.
    pub(crate) fn cached_token(
        &mut self,
        language: &Tables,
        state: TSStateId,
        position: u32,
        last_external_token: Subtree,
        entry: &mut TableEntry,
    ) -> Subtree {
        let token = self.token_cache.token;
        if !token.is_null()
            && self.token_cache.byte_index == position
            && (self.token_cache.last_external_token).scanner_state_eq(last_external_token)
        {
            *entry = language.table_entry(state, token.symbol());
            if Self::can_reuse_first_leaf(language, state, token, *entry) {
                token.retain(self.lexer.hold.get());
                return token;
            }
        }
        Subtree::NULL
    }

    /// `ts_parser__set_cached_token`.
    pub(crate) fn set_cached_token(
        &mut self,
        byte_index: u32,
        last_external_token: Subtree,
        token: Subtree,
    ) {
        let arena = self.lexer.hold.get();
        token.retain(arena);
        last_external_token.retain(arena);
        self.token_cache.token.release(arena);
        self.token_cache.last_external_token.release(arena);
        self.token_cache = TokenCache {
            token,
            last_external_token,
            byte_index,
        };
    }

    /// `ts_parser__has_included_range_difference`.
    fn has_range_difference(&self, start: u32, end: u32) -> bool {
        let first = self.included_range_difference_index;
        ranges_intersect(&self.included_range_differences, first, start, end)
    }

    /// Whether the nodes in this one can be others in a parse from the start,
    /// though the text is the same.
    fn is_fragile(&self, tree: Subtree) -> bool {
        // C also asks this of the first and the last child. But if there was only
        // one version before this node, and only one thing to do at its end, all
        // that happened between depends on its own text. What the token behind it
        // had to do with that is the matter of `settle_top`.
        if self.exact_reuse || tree.child_count() == 0 {
            tree.is_fragile()
        } else {
            tree.parse_state() == STATE_NONE || tree.is_rival()
        }
    }

    /// Whether an edit changed text that this node of the old tree, which begins
    /// at `start`, depends on.
    fn has_changes(&self, tree: Subtree, start: u32) -> bool {
        // The lexer counts only the first byte of the character behind a token,
        // and an edit can begin inside of that.
        const REST_OF_CHARACTER: u32 = 3;
        let reach = || {
            let end = start.saturating_add(tree.total_bytes());
            end.saturating_add(tree.reach())
                .saturating_add(REST_OF_CHARACTER)
        };
        tree.has_changes() || !self.exact_reuse && self.edits.touch(start, reach())
    }

    /// Whether to take over the next node of the old tree, a part of a
    /// repetition, as a whole.
    fn can_reuse_list(&self, language: &Tables, tree: Subtree, start: u32) -> bool {
        !self.has_changes(tree, start)
            && !tree.is_rival()
            && tree.error_cost() == 0
            && tree.repeat_depth() <= MAX_LIST_DEPTH
            && !Self::is_empty_rule(language, tree.leaf_symbol())
    }

    /// Whether the first token of a node from the old tree is the one that a
    /// parse from the start has at this place, which it reads in `state`. Returns
    /// the parse state that the token has then.
    ///
    /// C takes over more tokens, and so its trees can differ from a parse from
    /// the start, for the state can also decide where white space belongs.
    fn fresh_first_token(
        &mut self,
        language: &Tables,
        version: Version,
        states: &mut States,
        tree: Subtree,
    ) -> Option<TSStateId> {
        let state = states.lex_state;
        let position = self.stack.position(version).bytes;
        let last_external_token = self.stack.last_external_token(version);
        let leaf = first_leaf(tree);
        // Another version may have read it already.
        let mut token = self.cached_token(
            language,
            state,
            position,
            last_external_token,
            &mut NO_ENTRY.clone(),
        );
        if token.is_null() {
            let symbol = tree.leaf_symbol();
            let is_word = symbol == language.keyword_capture_token();
            let mode = language.lex_mode(state);
            if mode.lex_state == NO_LEX_STATE {
                return None;
            }
            // Just after a mistake, the lexer passes over empty tokens of the
            // external scanner.
            let arena = self.lexer.hold.get();
            let has_same_past = if leaf.total_bytes() > 0 {
                !leaf.is_rival()
            } else {
                self.stack.has_advanced_since_error(version, arena) && !has_passed_over(tree)
            };
            // The same token can change the state of the scanner at one place only.
            let has_same_past = has_same_past
                && (leaf.scanner_state().is_none()
                    || leaf.has_scanner_state_change()
                        != leaf.scanner_state_eq(last_external_token));
            if !has_same_past && (leaf == tree || leaf.total_bytes() == 0) {
                return None;
            }
            // A keyword that could not be one at its place became a word.
            let is_same = if !has_same_past {
                false
            } else if tree.leaf_parse_state() == state {
                !is_word || !leaf.is_keyword()
            } else {
                !is_word
                    && language.lex_mode(tree.leaf_parse_state()) == mode
                    && language.table_entry(state, symbol).count > 0
            };
            if is_same {
                // Another version may find it there.
                let arena = self.lexer.hold.get();
                leaf.retain(arena);
                let token = leaf.with_leaf_state(state, arena);
                self.set_cached_token(position, last_external_token, token);
                token.release(self.lexer.hold.get());
                return Some(state);
            }
            if leaf == tree {
                return None;
            }
            token = self.lex(language, version, state);
            if token.is_null() {
                return None;
            }
            self.set_cached_token(position, last_external_token, token);
        }
        let facts = |tree: Subtree| {
            (
                tree.symbol(),
                tree.padding(),
                tree.size(),
                tree.is_keyword(),
                // What a later edit changes.
                (tree.lookahead_bytes(), tree.reach()),
                tree.depends_on_column(),
                tree.has_scanner_state_change(),
            )
        };
        let is_same = facts(token) == facts(leaf)
            && token.scanner_state_eq(leaf)
            && !token.is_error()
            && (!token.is_rival() || leaf.is_rival());
        if is_same {
            let token_state = token.parse_state();
            token.release(self.lexer.hold.get());
            return Some(token_state);
        }
        states.token = token;
        None
    }

    /// Use the first token of a node from the old tree in its place.
    fn only_first_leaf(&mut self, lookahead: Subtree) -> Subtree {
        while self.reusable_node.tree().child_count() > 0 {
            self.reusable_node.descend();
        }
        let leaf = self.reusable_node.tree();
        self.replace_lookahead(lookahead, leaf)
    }

    /// After a node from the old tree, look what the next token has to do with
    /// it. A parse from the start would have the last tokens of the node on the
    /// stack now, and go up its right edge with one reduction after the other. If
    /// the token leads to something else at one of these nodes, put the parts of
    /// that node on the stack in its place.
    ///
    /// But a node there can come from several ways to the same place, or from a
    /// time with several versions. Its parts do not tell what else there was. Then
    /// go back to a place where there was only one way.
    ///
    /// C takes the node apart only when there is nothing to do for the token.
    fn settle_top(&mut self, language: &Tables, version: Version, token: TSSymbol) -> Settled {
        let arena = self.lexer.hold.get();
        let Some(mut below) =
            (self.stack).linear_entries_rarely(version, 1, &mut self.entries, arena)
        else {
            return Settled::Unchanged;
        };
        let Some(node) = self.entries.first().map(|entry| entry.tree) else {
            return Settled::Unchanged;
        };
        let state = self.stack.place(below).1;
        let before = self.stack.before_node(below);
        let Some(leaf_state) = right_edge(language, state, before, node, &mut self.edge) else {
            return Settled::Unchanged;
        };

        let simple = |state| action_of(language.table_entry(state, token).as_slice());
        if let (Action::Shift { is_extra: true, .. }, Action::Shift { is_extra: true, .. }) =
            (simple(leaf_state), simple(self.stack.state(version)))
        {
            // The token behind that one decides.
            return Settled::Unchanged;
        }
        let is_same = |number: usize, node: &EdgeNode| match simple(node.end_state) {
            Action::Reduce { action, fragile } => {
                // The last reduction of a repetition is of another kind, which an
                // alias can make visible.
                let is_inner = (number.checked_sub(1))
                    .and_then(|parent| self.edge.get(parent))
                    .is_some_and(|parent| parent.is_join);
                let is_list = fragile == Fragile::Repetition;
                (is_inner || !node.is_join || node.tree.is_list() == is_list)
                    && is_reduction_to(node.tree, action, fragile)
            }
            _ => false,
        };
        let last = (self.edge.iter().enumerate())
            .rev()
            .find_map(|(number, node)| (!is_same(number, node)).then_some(number));
        let Some(last) = last else {
            self.stack.set_lex_state(version, None);
            return Settled::Unchanged;
        };
        let mut way_back = way_back(self.edge.get(..=last).unwrap_or_default());
        // A stretch of a repetition joins the one before it.
        if (self.edge.first()).is_some_and(|node| node.is_join)
            && is_stretch(language, before, node.symbol())
        {
            let other = (self.stack).linear_entries_rarely(version, 2, &mut self.entries, arena);
            if let Some(other) = other {
                below = other;
            } else {
                // There are several ways to that one.
                (self.stack).linear_entries_rarely(version, 1, &mut self.entries, arena);
                way_back = Some((0, 0));
            }
        }
        self.stack
            .take_entries_rarely(version, &self.entries, arena);
        let mut parts = std::mem::take(&mut self.parts);
        let index = (self.entries.iter().rposition(|entry| !entry.is_extra)).unwrap_or(0);
        parts.extend(self.entries.iter().take(index));
        let (level_count, part_count) = way_back.unwrap_or((last + 1, usize::MAX));
        for (number, level) in self.edge.iter().take(level_count).enumerate() {
            let children = level.tree.children();
            let end = if number + 1 == level_count {
                part_count
            } else {
                children.len() - 1
            };
            for (place, &child) in children.iter().take(end).enumerate() {
                child.retain(arena);
                let (position, state) = (parts.last())
                    .map_or_else(|| self.stack.place(below), |part| (part.end, part.state));
                let is_extra = child.is_extra();
                let mut part = Entry {
                    tree: child,
                    end: position.plus(child.total_size()),
                    state,
                    is_extra,
                    is_pending: false,
                    // For a token inside nobody knows any more.
                    is_rival: if child.child_count() > 0 {
                        child.is_rival()
                    } else {
                        place > 0 || level.tree.is_rival()
                    },
                };
                if !is_extra {
                    part.state = language.next_state(state, child.symbol());
                }
                parts.push(part);
                if place > 0 || !level.is_join {
                    continue;
                }
                let first = (parts.split_last())
                    .and_then(|(_, others)| others.iter().rposition(|part| !part.is_extra));
                if let Some(first) = first
                    && let Some((others, stretch)) = parts.split_at_checked(first)
                    && let Some(left) = stretch.first()
                {
                    let start = (others.last())
                        .map_or_else(|| self.stack.place(below), |part| (part.end, part.state));
                    let symbol = level.tree.symbol();
                    if !is_stretch(language, (left.tree.symbol(), start.1), symbol) {
                        continue;
                    }
                    let action = ReduceAction {
                        kind: ACTION_REDUCE,
                        child_count: 2,
                        symbol,
                        dynamic_precedence: 0,
                        production_id: level.tree.production_id(),
                    };
                    let repetition = Fragile::Repetition;
                    let joined =
                        new_parent(language, arena, action, stretch, start, repetition, false);
                    parts.truncate(first);
                    parts.push(joined);
                }
            }
        }
        log!(
            self,
            "breakdown_top_of_stack tree:{}",
            symbol_name(language, node.symbol())
        );
        let arena = self.lexer.hold.get();
        let target = way_back.and_then(|(parents, place)| {
            let parent = parents.checked_sub(1).map(|parent| self.edge.get(parent));
            parent.map_or(Some(node), |parent| {
                parent?.tree.children().get(place).copied()
            })
        });
        let extras = self.entries.iter().skip(index + 1);
        if target.is_some() {
            extras.for_each(|extra| extra.tree.release(arena));
        } else {
            let state = parts.last().map_or(state, |part| part.state);
            parts.extend(extras.map(|&extra| Entry { state, ..extra }));
        }
        self.stack
            .put_node_rarely(version, below, &parts, version, arena);
        parts.clear();
        self.parts = parts;
        if let Some(target) = target {
            self.go_back(version, target);
        }
        node.release(self.lexer.hold.get());
        if target.is_some() {
            Settled::WentBack
        } else {
            Settled::Parts
        }
    }

    /// The only version ends where this node from the old tree begins now. Read
    /// the tokens of the node again.
    fn go_back(&mut self, version: Version, target: Subtree) {
        let position = self.stack.position(version).bytes;
        self.reusable_node.reset(self.old_tree);
        self.is_lost |= !self.reusable_node.go_to(target, position);
        let arena = self.lexer.hold.get();
        let token = self.reusable_node.last_external_token;
        self.stack.set_last_external_token(version, token, arena);
        self.last_position = position;
        let ranges = &self.included_range_differences;
        self.included_range_difference_index = ranges
            .iter()
            .take_while(|range| range.end_byte <= position)
            .count();
        // The first token is read in the state that it had.
        (self.stack).set_lex_state(version, Some(target.leaf_parse_state()));
    }

    /// Whether what comes next depends on a node from the old tree.
    pub(crate) fn has_old_node_on_top(&self) -> bool {
        self.stack.lex_state(0).is_some()
    }

    /// The state in which a parse from the start reads the token behind this
    /// node, which is the next one to shift, if that is not the state of the
    /// version.
    fn lex_state_after(
        &mut self,
        language: &Tables,
        version: Version,
        tree: Subtree,
        is_extra: bool,
        did_reuse: bool,
    ) -> Option<TSStateId> {
        let lex_state = if self.exact_reuse {
            None
        } else if is_extra {
            // The state stays as it was.
            self.stack.lex_state(version)
        } else if did_reuse && tree.child_count() > 0 {
            {
                let (state, before) = (self.stack.state(version), self.stack.before_top(version));
                right_edge(language, state, before, tree, &mut self.edge)
            }
        } else {
            None
        };
        lex_state.filter(|&state| language.lex_mode(state).lex_state != NO_LEX_STATE)
    }

    /// Whether the text has another start than that of the old tree. At the start
    /// the lexer passes over a byte order mark, but elsewhere that is a part of a
    /// token.
    fn has_new_start(&self) -> bool {
        let mut tree = self.old_tree;
        while let Some(&child) = (!tree.is_null()).then(|| tree.children().first()).flatten() {
            tree = child;
        }
        !tree.is_null() && self.has_changes(tree, 0)
    }

    /// `ts_parser__reuse_node`.
    fn reuse_node(
        &mut self,
        language: &Tables,
        version: Version,
        states: &mut States,
        position: u32,
        last_external_token: Subtree,
        entry: &mut TableEntry,
    ) -> Subtree {
        loop {
            let tree = self.reusable_node.tree();
            if tree.is_null() {
                return tree;
            }
            let name = || symbol_name(language, tree.symbol());
            let byte_offset = self.reusable_node.byte_offset();
            let mut end_byte_offset = byte_offset.wrapping_add(tree.total_bytes());
            // A change of the ranges further on can move the end.
            if tree.is_eof() {
                end_byte_offset = u32::MAX;
            }
            if byte_offset > position {
                log!(self, "before_reusable_node symbol:{}", name());
                return Subtree::NULL;
            }
            if byte_offset < position {
                log!(self, "past_reusable_node symbol:{}", name());
                if end_byte_offset <= position || !self.reusable_node.descend() {
                    self.reusable_node.advance();
                }
                continue;
            }
            if !(self.reusable_node.last_external_token).scanner_state_eq(last_external_token) {
                log!(
                    self,
                    "reusable_node_has_different_external_scanner_state symbol:{}",
                    name()
                );
                // C passes over the whole node, which can be the rest of the
                // text. The state can be the same again after one of its tokens.
                if self.exact_reuse || !self.reusable_node.descend() {
                    self.reusable_node.advance();
                }
                continue;
            }
            let range_end = if tree.is_eof() {
                end_byte_offset
            } else {
                end_byte_offset.wrapping_add(tree.reach())
            };
            let is_list = self.is_list_on
                && tree.is_list()
                && self.can_reuse_list(language, tree, byte_offset);
            let reason = if is_list {
                ""
            } else if self.has_changes(tree, byte_offset) {
                "has_changes"
            } else if tree.is_error() {
                "is_error"
            } else if tree.is_missing() {
                "is_missing"
            } else if self.is_fragile(tree) {
                "is_fragile"
            } else if self.has_range_difference(byte_offset, range_end) {
                "contains_different_included_range"
            } else if tree.error_cost() > 0 && !self.exact_reuse {
                "has_mistakes"
            } else if byte_offset == 0 && !self.exact_reuse && self.has_new_start() {
                "is_first_now"
            } else {
                ""
            };
            if !reason.is_empty() {
                log!(self, "cant_reuse_node_{reason} tree:{}", name());
                let did_descend = self.reusable_node.descend();
                if !did_descend {
                    self.reusable_node.advance();
                }
                if self.exact_reuse && (!did_descend || tree.is_extra()) {
                    self.breakdown_top_of_stack(language, version);
                    states.state = self.stack.state(version);
                    states.lex_state = states.state;
                }
                continue;
            }
            let leaf_symbol = tree.leaf_symbol();
            // An empty rule is at the end of the text, where the parser finds
            // it again.
            if Self::is_empty_rule(language, leaf_symbol) {
                log!(self, "cant_reuse_empty_node tree:{}", name());
                self.reusable_node.advance();
                continue;
            }
            *entry = language.table_entry(states.state, leaf_symbol);
            let leaf_state = if self.exact_reuse {
                Self::can_reuse_first_leaf(language, states.state, tree, *entry).then_some(0)
            } else {
                self.fresh_first_token(language, version, states, tree)
            };
            let Some(leaf_state) = leaf_state else {
                log!(
                    self,
                    "cant_reuse_node symbol:{}, first_leaf_symbol:{}",
                    name(),
                    symbol_name(language, leaf_symbol)
                );
                if self.exact_reuse && tree.is_extra() {
                    // A parse from the start reads this extra before it reduces
                    // the node before it.
                    self.breakdown_top_of_stack(language, version);
                    states.state = self.stack.state(version);
                    states.lex_state = states.state;
                }
                self.reusable_node.advance_past_leaf();
                return Subtree::NULL;
            };
            if self.did_scan && !self.exact_reuse {
                // A parse from the start would begin to read this node now.
                self.deserialize_scanner(language, last_external_token);
            }
            log!(self, "reuse_node symbol:{}", name());
            tree.retain(self.lexer.hold.get());
            if self.exact_reuse {
                return tree;
            }
            return tree.with_leaf_state(leaf_state, self.lexer.hold.get());
        }
    }

    /// `ts_parser__select_tree`: whether the right one is better.
    /// Both begin in this state.
    fn select_tree(
        &mut self,
        language: &Tables,
        state: TSStateId,
        left: Subtree,
        right: Subtree,
    ) -> bool {
        if left.is_null() {
            return true;
        }
        if right.is_null() {
            return false;
        }
        let name = |tree: Subtree| symbol_name(language, tree.symbol());
        let costs = (left.error_cost(), right.error_cost());
        if costs.0 != costs.1 {
            let take_right = costs.1 < costs.0;
            let (best, other) = if take_right {
                (right, left)
            } else {
                (left, right)
            };
            log!(
                self,
                "select_smaller_error symbol:{}, over_symbol:{}",
                name(best),
                name(other)
            );
            return take_right;
        }
        let precedences = (left.dynamic_precedence(), right.dynamic_precedence());
        if precedences.0 != precedences.1 {
            let take_right = precedences.1 > precedences.0;
            let (best, other) = if take_right {
                (right, left)
            } else {
                (left, right)
            };
            log!(
                self,
                "select_higher_precedence symbol:{}, prec:{}, over_symbol:{}, other_prec:{}",
                name(best),
                best.dynamic_precedence(),
                name(other),
                other.dynamic_precedence()
            );
            return take_right;
        }
        if costs.0 > 0 {
            return true;
        }
        let order = if self.is_after_edit {
            compare_shapes(language, state, left, right)
        } else {
            compare(left, right)
        };
        let (message, best, other) = match order {
            std::cmp::Ordering::Less => ("existing_earlier", left, right),
            std::cmp::Ordering::Equal => ("existing", left, right),
            std::cmp::Ordering::Greater => ("new_earlier", right, left),
        };
        log!(
            self,
            "select_{message} symbol:{}, over_symbol:{}",
            name(best),
            name(other)
        );
        best != left
    }

    /// `ts_parser__select_children`.
    fn select_children(
        &mut self,
        language: &Tables,
        state: TSStateId,
        left: Subtree,
        children: &[Subtree],
    ) -> bool {
        let arena = self.lexer.hold.get();
        let scratch = Subtree::new_node(arena, left.symbol(), children, 0, language.lang());
        let result = self.select_tree(language, state, left, scratch);
        // SAFETY: the node is new and nobody has it. It did not take over the
        // references to its children.
        unsafe { scratch.free_alone(self.lexer.hold.get()) };
        result
    }

    /// `ts_parser__shift`. Takes over the reference to the lookahead.
    fn shift(&mut self, version: Version, state: TSStateId, lookahead: Subtree, is_extra: bool) {
        let is_leaf = lookahead.child_count() == 0;
        let position = self.stack.position(version).bytes;
        let is_rival = self.stack.version_count() > 1 || self.is_behind(position);
        let mut tree = lookahead;
        let arena = self.lexer.hold.get();
        if is_leaf && is_extra != tree.is_extra() {
            // SAFETY: `make_mut` gives the only reference.
            tree = unsafe { tree.make_mut(arena).with_flag(flag::EXTRA, is_extra) };
        }
        if is_rival && !is_leaf && !tree.is_rival() {
            // SAFETY: `make_mut` gives the only reference.
            unsafe {
                tree = tree.make_mut(arena);
                tree.header_mut().flags |= flag::RIVAL;
            }
        }
        self.stack.push(version, tree, !is_leaf, state);
        if is_rival || !is_leaf && tree.is_rival() {
            self.stack.mark_rival(version);
        }
        if tree.has_external_tokens() {
            (self.stack).set_last_external_token(version, tree.last_external_token(), arena);
        }
    }

    /// Whether [`Self::reduce_linear`] may be tried. Otherwise there can be too
    /// many versions, or somebody wants to know each step.
    #[inline]
    fn can_reduce_linearly(&self) -> bool {
        self.stack.version_count() <= MAX_VERSION_COUNT && self.lexer.logger.log.is_none()
    }

    /// [`Self::reduce`] if there is only one way down the stack. For the only
    /// action of the version, the result takes the place of the version. If that
    /// was merged into another version, the caller has to halt this one.
    #[inline]
    fn reduce_linear(
        &mut self,
        language: &Tables,
        version: Version,
        action: ReduceAction,
        fragile: Fragile,
        lookahead: Subtree,
        is_only_action: bool,
    ) -> Reduced {
        let arena = self.lexer.hold.get();
        let count = action.child_count.into();
        let has_competitors = self.stack.version_count() > 1 || !self.finished_tree.is_null();
        let entries = &mut self.entries;
        let fragile = if has_competitors {
            Fragile::Yes
        } else {
            fragile
        };
        if count == 1
            && is_only_action
            && let Some((child, below)) = self.stack.own_top(version)
        {
            let place = self.stack.place(below);
            if has_competitors {
                self.fork_low = self.fork_low.min(place.0.bytes);
            }
            let children = &[child];
            let is_end = lookahead.is_null();
            let parent = new_parent(language, arena, action, children, place, fragile, is_end);
            return if self.stack.change_top(version, parent, arena) {
                Reduced::Merged
            } else {
                Reduced::Done(version, parent.state)
            };
        }
        let Some(below) = (self.stack).linear_entries(version, count, entries, arena) else {
            return Reduced::NotLinear;
        };
        if has_competitors || !is_only_action {
            self.fork_low = self.fork_low.min(self.stack.place(below).0.bytes);
        }
        let new_version = if is_only_action {
            self.stack.take_entries(version, entries, arena);
            version
        } else {
            self.stack.fork(version, below, entries, arena)
        };
        let extras = entries.iter().rev().take_while(|entry| entry.is_extra);
        let end = entries.len() - extras.count();
        let parent = new_parent(
            language,
            arena,
            action,
            entries.get(..end).unwrap_or_default(),
            self.stack.place(below),
            fragile,
            lookahead.is_null(),
        );
        let next_state = parent.state;
        // Extras on top stay on the stack.
        let first = end.saturating_sub(1);
        match entries.get_mut(first) {
            Some(last) if end > 0 => *last = parent,
            _ => entries.insert(0, parent),
        }
        for extra in entries.iter_mut().skip(first + 1) {
            extra.state = next_state;
        }
        let entries = entries.get(first..).unwrap_or_default();
        if !(self.stack).put_node(new_version, below, entries, version, arena) {
            return Reduced::Done(new_version, next_state);
        }
        if !is_only_action {
            self.stack.remove_version(new_version, arena);
        }
        Reduced::Merged
    }

    /// `ts_parser__reduce`. Returns the first new version, if there is any.
    fn reduce(
        &mut self,
        language: &Tables,
        version: Version,
        action: Reduction,
    ) -> Option<Version> {
        let initial_version_count = self.stack.version_count();
        // A finished tree competes with the versions that are left.
        let has_competitors = initial_version_count > 1 || !self.finished_tree.is_null();
        let mut slices = (self.stack).pop_count(version, action.count, self.lexer.hold.get());
        let slice_count = slices.len();
        let mut removed_version_count = 0;
        let halted_version_count = self.stack.halted_version_count();
        let mut index = 0;
        while let Some(slice) = slices.get_mut(index) {
            let arena = self.lexer.hold.get();
            let original_version = slice.version;
            let slice_version = original_version - removed_version_count;
            let is_same = |slice: &&mut Slice| slice.version == original_version;
            let limit = MAX_VERSION_COUNT + MAX_VERSION_COUNT_OVERFLOW + halted_version_count;
            if slice_version > limit {
                self.stack.remove_version(slice_version, arena);
                release_all(&mut slice.subtrees, arena);
                removed_version_count += 1;
                index += 1;
                while index < slice_count {
                    log!(self, "aborting reduce with too many versions");
                    let Some(slice) = slices.get_mut(index).filter(is_same) else {
                        break;
                    };
                    release_all(&mut slice.subtrees, self.lexer.hold.get());
                    index += 1;
                }
                continue;
            }
            // Extras on top stay on the stack.
            let children = &mut slice.subtrees;
            remove_trailing_extras(children, &mut self.trailing_extras);
            let (symbol, production) = (action.symbol, action.production_id);
            let mut parent =
                Subtree::new_node(arena, symbol, children, production, language.lang());
            // Before a token nobody knows, but another version is likely.
            let is_rival = has_competitors
                || (children.first())
                    .is_some_and(|child| child.child_count() == 0 || child.is_rival());
            index += 1;
            let state = self.stack.state(slice_version);
            // Several ways can lead to the same node. Keep the best one.
            while let Some(slice) = slices.get_mut(index).filter(is_same) {
                let children = &mut slice.subtrees;
                index += 1;
                remove_trailing_extras(children, &mut self.trailing_extras2);
                let is_better = self.select_children(language, state, parent, children);
                let arena = self.lexer.hold.get();
                if is_better {
                    release_all(&mut self.trailing_extras, arena);
                    parent.release(arena);
                    std::mem::swap(&mut self.trailing_extras, &mut self.trailing_extras2);
                    parent =
                        Subtree::new_node(arena, symbol, children, production, language.lang());
                } else {
                    release_all(&mut self.trailing_extras2, arena);
                    release_all(children, arena);
                }
            }
            if has_competitors || action.is_fragile {
                let position = self.stack.position(slice_version).bytes;
                self.fork_low = self.fork_low.min(position);
            }
            let next_state = language.goto_state(state, symbol);
            // SAFETY: the node is new, and the lock is held.
            let header = unsafe { parent.header_mut() };
            if action.end_of_non_terminal_extra && next_state == state {
                header.flags |= flag::EXTRA;
            }
            if action.is_fragile || slice_count > 1 || has_competitors {
                header.flags |= flag::FRAGILE_LEFT | flag::FRAGILE_RIGHT;
                header.parse_state = STATE_NONE;
            } else {
                header.parse_state = state;
            }
            header.flags |= u16::from(is_rival) * flag::RIVAL;
            if header.child_count > 0 {
                // SAFETY: a node with children has this part.
                let parent = unsafe { &mut header.detail.parent };
                parent.dynamic_precedence += action.dynamic_precedence;
            }
            self.stack.push(slice_version, parent, false, next_state);
            if is_rival {
                self.stack.mark_rival(slice_version);
            }
            for &extra in &self.trailing_extras {
                self.stack.push(slice_version, extra, false, next_state);
            }
            for other in 0..slice_version {
                if other != version
                    && (self.stack).merge(other, slice_version, self.lexer.hold.get())
                {
                    removed_version_count += 1;
                    break;
                }
            }
        }
        self.stack.recycle_slices(slices);
        (self.stack.version_count() > initial_version_count).then_some(initial_version_count)
    }

    /// `ts_parser__accept`. Takes over the reference to the lookahead.
    fn accept(&mut self, language: &Tables, version: Version, lookahead: Subtree) {
        self.stack.push(version, lookahead, false, 1);
        let mut slices = self.stack.pop_all(version, self.lexer.hold.get());
        for slice in &mut slices {
            let trees = &mut slice.subtrees;
            let last = (trees.iter().copied().enumerate()).rfind(|(_, tree)| !tree.is_extra());
            let Some((index, tree)) = last else {
                release_all(trees, self.lexer.hold.get());
                continue;
            };
            let arena = self.lexer.hold.get();
            for child in tree.children() {
                child.retain(arena);
            }
            trees.splice(index..=index, tree.children().iter().copied());
            let production = if tree.is_inline() {
                0
            } else {
                tree.header().production_id
            };
            let root = Subtree::new_node(arena, tree.symbol(), trees, production, language.lang());
            tree.release(arena);
            self.accept_count += 1;
            if self.finished_tree.is_null() {
                self.finished_tree = root;
            } else if self.select_tree(language, 1, self.finished_tree, root) {
                self.finished_tree.release(self.lexer.hold.get());
                self.finished_tree = root;
            } else {
                root.release(self.lexer.hold.get());
            }
        }
        if let Some(slice) = slices.first() {
            (self.stack).remove_version(slice.version, self.lexer.hold.get());
        }
        self.stack.recycle_slices(slices);
        self.stack.halt(version);
    }

    /// `ts_parser__process_candidate_recovery_actions`.
    fn add_candidates(
        candidates: &mut Vec<CandidateReduction>,
        language: &Tables,
        index: u16,
    ) -> bool {
        let mut has_shift = false;
        for action in language.entry_at(index).as_slice() {
            // SAFETY: the kind tells which part of the union is there. Only
            // the kind counts for an action to recover.
            unsafe {
                match action.kind {
                    ACTION_SHIFT => has_shift |= !action.shift.extra && !action.shift.repetition,
                    ACTION_RECOVER => has_shift = true,
                    ACTION_REDUCE if action.reduce.child_count > 0 => {
                        let reduce = action.reduce;
                        let new = CandidateReduction {
                            count: reduce.child_count.into(),
                            symbol: reduce.symbol,
                            dynamic_precedence: reduce.dynamic_precedence.into(),
                            production_id: reduce.production_id,
                        };
                        let is_known = (candidates.iter())
                            .any(|old| old.symbol == new.symbol && old.count == new.count);
                        if !is_known {
                            candidates.push(new);
                        }
                    }
                    _ => {}
                }
            }
        }
        has_shift
    }

    /// `ts_parser__do_all_potential_reductions`.
    fn do_all_potential_reductions(
        &mut self,
        language: &Tables,
        starting_version: Version,
        lookahead_symbol: TSSymbol,
    ) -> bool {
        let initial_version_count = self.stack.version_count();
        let mut can_shift_lookahead = false;
        let mut version = starting_version;
        let mut round = 0;
        loop {
            let version_count = self.stack.version_count();
            if version >= version_count {
                return can_shift_lookahead;
            }
            round += 1;
            let arena = self.lexer.hold.get();
            let is_merged = (initial_version_count..version)
                .any(|other| self.stack.merge(other, version, arena));
            if is_merged {
                continue;
            }
            let state = self.stack.state(version);
            let mut has_shift = false;
            let mut candidates = std::mem::take(&mut self.reduce_actions);
            candidates.clear();
            if lookahead_symbol != 0 {
                if lookahead_symbol < SYM_ERROR_REPEAT {
                    let index = language.lookup(state, lookahead_symbol);
                    has_shift = Self::add_candidates(&mut candidates, language, index);
                }
            } else {
                let tokens = 1..language.token_count();
                language.for_each_in_state(state, |symbol, index| {
                    if tokens.contains(&symbol.into()) {
                        has_shift |= Self::add_candidates(&mut candidates, language, index);
                    }
                });
                candidates.sort_by_key(|action| std::cmp::Reverse(action.symbol));
            }
            let mut reduction_version = None;
            for action in &candidates {
                let action = Reduction {
                    symbol: action.symbol,
                    count: action.count,
                    dynamic_precedence: action.dynamic_precedence,
                    production_id: action.production_id,
                    is_fragile: true,
                    end_of_non_terminal_extra: false,
                };
                reduction_version = self.reduce(language, version, action);
            }
            self.reduce_actions = candidates;
            if has_shift {
                can_shift_lookahead = true;
            } else if let (Some(from), true) = (reduction_version, round <= MAX_VERSION_COUNT) {
                (self.stack).renumber_version(from, version, self.lexer.hold.get());
                continue;
            } else if lookahead_symbol != 0 {
                // The next version takes this place.
                self.stack.remove_version(version, self.lexer.hold.get());
                continue;
            }
            version = if version == starting_version {
                version_count
            } else {
                version + 1
            };
        }
    }

    /// `ts_parser__recover_to_state`.
    fn recover_to_state(
        &mut self,
        language: &Tables,
        version: Version,
        depth: u32,
        goal_state: TSStateId,
    ) -> bool {
        let mut slices = self.stack.pop_count(version, depth, self.lexer.hold.get());
        let mut previous_version = None;
        for slice in &mut slices {
            let arena = self.lexer.hold.get();
            let subtrees = &mut slice.subtrees;
            if previous_version == Some(slice.version) {
                release_all(subtrees, arena);
                continue;
            }
            if self.stack.state(slice.version) != goal_state {
                self.stack.halt(slice.version);
                release_all(subtrees, arena);
                continue;
            }
            let mut error_trees = self.stack.pop_error(slice.version, arena);
            if let Some(error) = error_trees.first()
                && error.child_count() > 0
            {
                for child in error.children() {
                    child.retain(arena);
                }
                let children = error.children();
                let nested =
                    Subtree::new_node(arena, SYM_ERROR_REPEAT, children, 0, language.lang());
                subtrees.insert(0, nested);
            }
            release_all(&mut error_trees, arena);
            self.stack.recycle(error_trees);
            remove_trailing_extras(subtrees, &mut self.trailing_extras);
            if !subtrees.is_empty() {
                let error = new_error_node(arena, subtrees, true, language);
                self.stack.push(slice.version, error, false, goal_state);
            }
            for &extra in &self.trailing_extras {
                self.stack.push(slice.version, extra, false, goal_state);
            }
            previous_version = Some(slice.version);
        }
        self.stack.recycle_slices(slices);
        previous_version.is_some()
    }

    /// `ts_parser__recover`. Takes over the reference to the lookahead.
    fn recover(&mut self, language: &Tables, version: Version, lookahead: Subtree) {
        let mut did_recover = false;
        let previous_version_count = self.stack.version_count();
        let position = self.stack.position(version);
        let node_count_since_error = self.stack.node_count_since_error(version);
        let current_error_cost = self.stack.error_cost(version);
        // First look for a state further down that can use the lookahead, and
        // put all above it into an error.
        let mut index = 0;
        while !lookahead.is_error()
            && let Some(entry) = self.stack.summary_entry(version, index)
        {
            index += 1;
            if entry.state == ERROR_STATE || entry.position.bytes == position.bytes {
                continue;
            }
            let depth = entry.depth + u32::from(node_count_since_error > 0);
            let would_merge = (0..previous_version_count).any(|other| {
                self.stack.state(other) == entry.state
                    && self.stack.position(other).bytes == position.bytes
            });
            if would_merge {
                continue;
            }
            let skipped_bytes = position.bytes.wrapping_sub(entry.position.bytes);
            let skipped_rows = (position.extent.row).wrapping_sub(entry.position.extent.row);
            let new_cost = current_error_cost
                .wrapping_add(entry.depth * ERROR_COST_PER_SKIPPED_TREE)
                .wrapping_add(skipped_bytes.wrapping_mul(ERROR_COST_PER_SKIPPED_CHAR))
                .wrapping_add(skipped_rows.wrapping_mul(ERROR_COST_PER_SKIPPED_LINE));
            if self.better_version_exists(version, new_cost) {
                break;
            }
            if language.has_actions(entry.state, lookahead.symbol())
                && self.recover_to_state(language, version, depth, entry.state)
            {
                did_recover = true;
                log!(
                    self,
                    "recover_to_previous state:{}, depth:{depth}",
                    entry.state
                );
                break;
            }
        }
        let mut other = previous_version_count;
        while other < self.stack.version_count() {
            if self.stack.is_active(other) {
                other += 1;
            } else {
                log!(self, "removed paused version:{other}");
                self.stack.remove_version(other, self.lexer.hold.get());
            }
        }
        // At the end of the text, put everything into an error.
        if lookahead.is_eof() {
            log!(self, "recover_eof");
            let parent = new_error_node(self.lexer.hold.get(), &[], false, language);
            self.stack.push(version, parent, false, 1);
            self.accept(language, version, lookahead);
            return;
        }
        // Then also try to skip the lookahead, unless there is enough else.
        let size = lookahead.total_size();
        let new_cost = (current_error_cost + ERROR_COST_PER_SKIPPED_TREE)
            .wrapping_add(size.bytes.wrapping_mul(ERROR_COST_PER_SKIPPED_CHAR))
            .wrapping_add(size.extent.row.wrapping_mul(ERROR_COST_PER_SKIPPED_LINE));
        if did_recover
            && (self.stack.version_count() > MAX_VERSION_COUNT
                || lookahead.has_scanner_state_change())
            || self.better_version_exists(version, new_cost)
        {
            self.stack.halt(version);
            lookahead.release(self.lexer.hold.get());
            return;
        }
        self.skip_lookahead(language, version, lookahead, node_count_since_error > 0);
    }

    /// The end of `ts_parser__recover`.
    fn skip_lookahead(
        &mut self,
        language: &Tables,
        version: Version,
        lookahead: Subtree,
        did_skip: bool,
    ) {
        let mut lookahead = lookahead;
        let arena = self.lexer.hold.get();
        let actions = language.table_entry(1, lookahead.symbol()).as_slice();
        // SAFETY: the kind tells which part of the union is there.
        let is_extra = (actions.last())
            .is_some_and(|action| unsafe { action.kind == ACTION_SHIFT && action.shift.extra });
        if is_extra {
            // SAFETY: `make_mut` gives the only reference.
            lookahead = unsafe { lookahead.make_mut(arena).with_flag(flag::EXTRA, true) };
        }
        log!(
            self,
            "skip_token symbol:{}",
            symbol_name(language, lookahead.symbol())
        );
        let arena = self.lexer.hold.get();
        let mut error =
            Subtree::new_node(arena, SYM_ERROR_REPEAT, &[lookahead], 0, language.lang());
        // Put it together with what was skipped before.
        if did_skip {
            let mut slices = self.stack.pop_count(version, 1, arena);
            for slice in slices.iter_mut().skip(1) {
                release_all(&mut slice.subtrees, arena);
            }
            if let Some(slice) = slices.first_mut() {
                while self.stack.version_count() > slice.version + 1 {
                    self.stack.remove_version(slice.version + 1, arena);
                }
                self.stack.renumber_version(slice.version, version, arena);
                slice.subtrees.push(error);
                error =
                    Subtree::new_node(arena, SYM_ERROR_REPEAT, &slice.subtrees, 0, language.lang());
            }
            self.stack.recycle_slices(slices);
        }
        self.stack.push(version, error, false, ERROR_STATE);
        if lookahead.has_external_tokens() {
            let token = lookahead.last_external_token();
            (self.stack).set_last_external_token(version, token, self.lexer.hold.get());
        }
        self.has_error =
            (0..self.stack.version_count()).all(|version| self.version_status(version).is_in_error);
    }

    /// `ts_parser__handle_error`. Takes over the reference to the lookahead.
    fn handle_error(&mut self, language: &Tables, version: Version, lookahead: Subtree) {
        let previous_version_count = self.stack.version_count();
        // Reduce all that could be reduced with any lookahead.
        self.do_all_potential_reductions(language, version, 0);
        let version_count = self.stack.version_count();
        let position = self.stack.position(version);
        // Open an error in each version. In one of them, try a missing token.
        let mut did_insert_missing_token = false;
        let mut current = version;
        while current < version_count {
            if !did_insert_missing_token {
                did_insert_missing_token =
                    self.insert_missing_token(language, current, position, lookahead);
            }
            self.stack.push(current, Subtree::NULL, false, ERROR_STATE);
            current = if current == version {
                previous_version_count
            } else {
                current + 1
            };
        }
        let arena = self.lexer.hold.get();
        for _ in previous_version_count..version_count {
            let did_merge = self.stack.merge(version, previous_version_count, arena);
            debug_assert!(did_merge);
        }
        (self.stack).record_summary(version, MAX_SUMMARY_DEPTH, arena);
        // Recover with the lookahead at once, so that the tree depends on the
        // text that it depends on.
        let mut lookahead = lookahead;
        if lookahead.child_count() > 0 {
            lookahead = self.breakdown_lookahead(language, lookahead, ERROR_STATE);
        }
        self.recover(language, version, lookahead);
    }

    /// The part of `ts_parser__handle_error` that makes a version with a
    /// missing token.
    fn insert_missing_token(
        &mut self,
        language: &Tables,
        version: Version,
        position: Length,
        lookahead: Subtree,
    ) -> bool {
        let state = self.stack.state(version);
        for symbol in 1..language.token_count() as u16 {
            let next_state = language.next_state(state, symbol);
            if next_state == 0
                || next_state == state
                || !language.has_reduce_action(next_state, lookahead.leaf_symbol())
            {
                continue;
            }
            // Outside of all included ranges, the lexer goes to the next one.
            // The token has to be there.
            self.lexer.reset(position);
            self.lexer.mark_end();
            let padding = self.lexer.token_end().minus(position);
            let arena = self.lexer.hold.get();
            let new_version = self.stack.copy_version(version, arena);
            let leaf = Leaf {
                symbol,
                padding,
                size: Length::ZERO,
                lookahead_bytes: lookahead.total_bytes() + lookahead.lookahead_bytes(),
                parse_state: state,
                flags: flag::MISSING,
            };
            let missing = Subtree::new_leaf(arena, leaf, language.symbol_metadata(symbol));
            self.stack.push(new_version, missing, false, next_state);
            self.stack.mark_rival(new_version);
            if self.do_all_potential_reductions(language, new_version, lookahead.leaf_symbol()) {
                log!(
                    self,
                    "recover_with_missing symbol:{}, state:{}",
                    symbol_name(language, symbol),
                    self.stack.state(new_version)
                );
                return true;
            }
        }
        false
    }

    /// `ts_parser__check_progress`.
    pub(crate) fn check_progress(
        &mut self,
        position: Option<u32>,
        operations: u32,
    ) -> Result<(), Stopped> {
        self.operation_count += operations;
        if self.operation_count >= OP_COUNT_PER_CALLBACK_CHECK {
            self.operation_count = 0;
        }
        if let Some(position) = position {
            self.parse_state.current_byte_offset = position;
            self.parse_state.has_error = self.has_error;
        }
        if self.operation_count != 0 {
            return Ok(());
        }
        self.lexer.hold.give_way();
        if let Some(callback) = self.options.progress_callback {
            self.lexer.hold.unlock();
            // SAFETY: the caller of `ts_parser_parse_with_options` vouches for
            // its function.
            if unsafe { callback(&raw mut self.parse_state) } {
                return Err(Stopped);
            }
        }
        Ok(())
    }

    /// Whether another version, which is gone, was further than this. Then a
    /// version goes on alone up to that place before others have their turn, so
    /// what becomes of several versions depends on the text before.
    #[inline]
    pub(crate) fn is_behind(&self, position: u32) -> bool {
        position < self.last_position
    }

    /// `ts_parser__advance`.
    fn advance(
        &mut self,
        language: &Tables,
        version: Version,
        allow_node_reuse: bool,
    ) -> Result<(), Stopped> {
        let state = self.stack.state(version);
        let position = self.stack.position(version).bytes;
        let last_external_token = self.stack.last_external_token(version);
        let mut entry = NO_ENTRY;
        let mut lookahead = Subtree::NULL;
        let mut states = States {
            state,
            lex_state: self.stack.lex_state(version).unwrap_or(state),
            token: Subtree::NULL,
        };
        if allow_node_reuse && (self.exact_reuse || !self.is_behind(position)) {
            lookahead = self.reuse_node(
                language,
                version,
                &mut states,
                position,
                last_external_token,
                &mut entry,
            );
        }
        let States {
            state,
            lex_state,
            token,
        } = states;
        let did_reuse = !lookahead.is_null();
        if !token.is_null() {
            lookahead = token;
            entry = language.table_entry(state, token.symbol());
        } else if !did_reuse {
            lookahead = self.cached_token(
                language,
                lex_state,
                position,
                last_external_token,
                &mut entry,
            );
            if lex_state != state && !lookahead.is_null() {
                entry = language.table_entry(state, lookahead.symbol());
            }
        }
        let pending = Pending {
            lookahead,
            needs_lex: lookahead.is_null(),
            did_reuse,
            entry,
            lex_state: Some(lex_state),
        };
        self.process(language, version, pending)
    }

    /// Before an action after an edit, take apart what a parse from the start
    /// would not have on the stack or as the lookahead.
    #[cold]
    #[inline(never)]
    fn settle(
        &mut self,
        language: &Tables,
        version: Version,
        lookahead: &mut Subtree,
        entry: &mut TableEntry,
    ) -> Settled {
        let mut settled = Settled::Unchanged;
        if self.stack.lex_state(version).is_some() {
            settled = self.settle_top(language, version, lookahead.leaf_symbol());
            match settled {
                Settled::Unchanged => {}
                Settled::Parts => {
                    let state = self.stack.state(version);
                    *entry = language.table_entry(state, lookahead.leaf_symbol());
                }
                Settled::WentBack => {
                    lookahead.release(self.lexer.hold.get());
                    return settled;
                }
            }
        }
        if lookahead.child_count() > 0 && (!is_simple(*entry) || self.stack.version_count() > 1) {
            *lookahead = self.only_first_leaf(*lookahead);
        }
        settled
    }

    /// The part of `ts_parser__advance` that begins when the lookahead is
    /// there, or is known to come from the lexer.
    fn process(
        &mut self,
        language: &Tables,
        version: Version,
        pending: Pending,
    ) -> Result<(), Stopped> {
        let Pending {
            mut lookahead,
            mut needs_lex,
            did_reuse,
            mut entry,
            mut lex_state,
        } = pending;
        let mut state = self.stack.state(version);
        let position = self.stack.position(version).bytes;
        let last_external_token = self.stack.last_external_token(version);
        // Only an old tree gives nodes that a parse from the start may not have.
        let has_old_nodes = self.is_after_edit && !self.exact_reuse;
        // The lookahead that `fork_reach` has already.
        let mut noted = Subtree::NULL;
        loop {
            if needs_lex {
                needs_lex = false;
                lookahead = self.lex(language, version, lex_state.take().unwrap_or(state));
                // It can be where a released one was.
                noted = Subtree::NULL;
                let mut symbol = SYM_END;
                // At the end of an extra rule there is no lookahead, and the
                // action is that of the end of the text.
                if !lookahead.is_null() {
                    self.set_cached_token(position, last_external_token, lookahead);
                    symbol = lookahead.symbol();
                }
                entry = language.table_entry(state, symbol);
            }
            if let Err(stopped) = self.check_progress(Some(position), 1) {
                self.stopped_at = Some(Pending {
                    lookahead,
                    needs_lex: false,
                    did_reuse,
                    entry,
                    lex_state: None,
                });
                return Err(stopped);
            }
            if lookahead != noted && self.stack.version_count() > 1 && !self.exact_reuse {
                noted = lookahead;
                let end = position.wrapping_add(lookahead.total_bytes());
                let reach = end.saturating_add(lookahead.reach());
                self.fork_reach = self.fork_reach.max(reach);
            }
            if has_old_nodes && !lookahead.is_null() {
                match self.settle(language, version, &mut lookahead, &mut entry) {
                    Settled::Unchanged => {}
                    Settled::Parts => state = self.stack.state(version),
                    Settled::WentBack => return Ok(()),
                }
            }
            if let Action::Reduce { action, fragile } = action_of(entry.as_slice())
                && self.can_reduce_linearly()
            {
                let reduced =
                    self.reduce_linear(language, version, action, fragile, lookahead, true);
                match reduced {
                    Reduced::Done(_, next_state) => {
                        state = next_state;
                        if lookahead.is_null() {
                            needs_lex = true;
                        } else {
                            entry = language.table_entry(state, lookahead.leaf_symbol());
                        }
                        continue;
                    }
                    Reduced::Merged => {
                        lookahead.release(self.lexer.hold.get());
                        self.stack.halt_in(version, state);
                        return Ok(());
                    }
                    Reduced::NotLinear => {}
                }
            }
            // Other versions, now or after a mistake, find the token there in a
            // parse from the start.
            if did_reuse
                && !self.exact_reuse
                && !matches!(action_of(entry.as_slice()), Action::Shift { .. })
            {
                self.set_cached_token(position, last_external_token, first_leaf(lookahead));
            }
            let mut did_reduce = false;
            let mut last_reduction_version = None;
            for action in entry.as_slice() {
                // SAFETY: every action begins with its kind.
                match unsafe { action.kind } {
                    ACTION_SHIFT => {
                        // SAFETY: see the kind.
                        let shift = unsafe { action.shift };
                        if shift.repetition {
                            continue;
                        }
                        let mut next_state = if shift.extra {
                            log!(self, "shift_extra");
                            state
                        } else {
                            log!(self, "shift state:{}", { shift.state });
                            shift.state
                        };
                        let mut is_extra = shift.extra;
                        if lookahead.child_count() > 0 {
                            let extra_state = (lookahead.is_extra() && !self.exact_reuse)
                                .then(|| self.stack.lex_state(version));
                            let node_state = extra_state.flatten().unwrap_or(state);
                            lookahead = self.breakdown_lookahead(language, lookahead, node_state);
                            next_state = language.next_state(state, lookahead.symbol());
                            is_extra |= lookahead.child_count() > 0 && lookahead.is_extra();
                        }

                        let lex_state =
                            self.lex_state_after(language, version, lookahead, is_extra, did_reuse);
                        self.shift(version, next_state, lookahead, is_extra);
                        self.stack.set_lex_state(version, lex_state);

                        if did_reuse {
                            self.reusable_node.advance();
                        }
                        return Ok(());
                    }
                    ACTION_REDUCE => {
                        // SAFETY: see the kind.
                        let reduce = unsafe { action.reduce };
                        log!(
                            self,
                            "reduce sym:{}, child_count:{}",
                            symbol_name(language, reduce.symbol),
                            { reduce.child_count }
                        );
                        let reduction = Reduction {
                            symbol: reduce.symbol,
                            count: reduce.child_count.into(),
                            dynamic_precedence: reduce.dynamic_precedence.into(),
                            production_id: reduce.production_id,
                            is_fragile: entry.count > 1,
                            end_of_non_terminal_extra: lookahead.is_null(),
                        };
                        did_reduce = true;
                        let fragile = if reduction.is_fragile {
                            Fragile::Yes
                        } else {
                            Fragile::No
                        };
                        let reduced = if self.can_reduce_linearly() {
                            self.reduce_linear(language, version, reduce, fragile, lookahead, false)
                        } else {
                            Reduced::NotLinear
                        };
                        let new_version = match reduced {
                            Reduced::Done(new_version, _) => Some(new_version),
                            Reduced::Merged => None,
                            Reduced::NotLinear => self.reduce(language, version, reduction),
                        };
                        last_reduction_version = new_version.or(last_reduction_version);
                    }
                    ACTION_ACCEPT => {
                        log!(self, "accept");
                        self.accept(language, version, lookahead);
                        return Ok(());
                    }
                    ACTION_RECOVER => {
                        if lookahead.child_count() > 0 {
                            lookahead = self.breakdown_lookahead(language, lookahead, ERROR_STATE);
                        }
                        self.recover(language, version, lookahead);
                        if did_reuse {
                            self.reusable_node.advance();
                        }
                        return Ok(());
                    }
                    _ => {}
                }
            }
            // Go on with the last version that a reduction made.
            if let Some(from) = last_reduction_version {
                (self.stack).renumber_version(from, version, self.lexer.hold.get());
                state = self.stack.state(version);
                if lookahead.is_null() {
                    needs_lex = true;
                } else {
                    entry = language.table_entry(state, lookahead.leaf_symbol());
                }
                continue;
            }
            // The reduction went into another version.
            if did_reduce {
                lookahead.release(self.lexer.hold.get());
                self.stack.halt(version);
                return Ok(());
            }
            // Go on with the first element, as C.
            if did_reuse && lookahead.is_list() {
                let mut tree = lookahead;
                while tree.is_list() && self.reusable_node.descend() {
                    tree = self.reusable_node.tree();
                }
                lookahead = self.replace_lookahead(lookahead, tree);
                continue;
            }
            if let Some(word_entry) = self.keyword_as_word(language, state, &mut lookahead) {
                entry = word_entry;
                continue;
            }
            if state == ERROR_STATE {
                self.recover(language, version, lookahead);
                return Ok(());
            }
            // A node from the old tree may be on top that is not right here.
            if self.exact_reuse && self.breakdown_top_of_stack(language, version) {
                state = self.stack.state(version);
                lookahead.release(self.lexer.hold.get());
                needs_lex = true;
                continue;
            }
            // This is a mistake in the text. Wait for the other versions.
            log!(
                self,
                "detect_error lookahead:{}",
                symbol_name(language, lookahead.symbol())
            );
            self.stack.pause(version, lookahead);
            return Ok(());
        }
    }

    /// The part of `ts_parser__advance` that takes a keyword as an ordinary
    /// word, if the keyword does not fit here.
    fn keyword_as_word(
        &mut self,
        language: &Tables,
        state: TSStateId,
        lookahead: &mut Subtree,
    ) -> Option<TableEntry> {
        let word = language.keyword_capture_token();
        if lookahead.is_null() {
            return None;
        }
        let leaf = first_leaf(*lookahead);
        if !leaf.is_keyword()
            || leaf.symbol() == word
            || language.is_reserved_word(state, leaf.symbol())
        {
            return None;
        }
        let entry = language.table_entry(state, word);
        if entry.count == 0 {
            return None;
        }
        if lookahead.child_count() > 0 {
            *lookahead = self.breakdown_lookahead(language, *lookahead, state);
        }
        log!(
            self,
            "switch from_keyword:{}, to_word_token:{}",
            symbol_name(language, lookahead.symbol()),
            symbol_name(language, word)
        );
        // SAFETY: `make_mut` gives the only reference.
        *lookahead = unsafe {
            (lookahead.make_mut(self.lexer.hold.get())).with_symbol(word, language.lang())
        };
        Some(entry)
    }

    /// `ts_parser__condense_stack`.
    fn condense_stack(&mut self, language: &Tables) -> u32 {
        let mut made_changes = false;
        let mut min_error_cost = u32::MAX;
        let mut i = 0;
        'versions: while i < self.stack.version_count() {
            let arena = self.lexer.hold.get();
            if self.stack.is_halted(i) {
                self.stack.remove_version(i, arena);
                continue;
            }
            let status = self.version_status(i);
            if !status.is_in_error && status.cost < min_error_cost {
                min_error_cost = status.cost;
            }
            let mut j = 0;
            while j < i {
                let other = self.version_status(j);
                let arena = self.lexer.hold.get();
                match compare_versions(other, status) {
                    Comparison::TakeLeft => {
                        made_changes = true;
                        self.stack.remove_version(i, arena);
                        continue 'versions;
                    }
                    Comparison::PreferLeft | Comparison::None => {
                        if self.stack.merge(j, i, arena) {
                            made_changes = true;
                            continue 'versions;
                        }
                    }
                    Comparison::PreferRight => {
                        made_changes = true;
                        if self.stack.merge(j, i, arena) {
                            continue 'versions;
                        }
                        self.stack.swap_versions(i, j);
                    }
                    Comparison::TakeRight => {
                        made_changes = true;
                        self.stack.remove_version(j, arena);
                        i -= 1;
                        continue;
                    }
                }
                j += 1;
            }
            i += 1;
        }
        while self.stack.version_count() > MAX_VERSION_COUNT {
            (self.stack).remove_version(MAX_VERSION_COUNT, self.lexer.hold.get());
            made_changes = true;
        }
        // If the best version is paused, go on with it. Remove the others that
        // are paused.
        let mut has_unpaused_version = false;
        let (mut i, mut count) = (0, self.stack.version_count());
        while i < count {
            if !self.stack.is_paused(i) {
                has_unpaused_version = true;
            } else if !has_unpaused_version && self.accept_count < MAX_VERSION_COUNT {
                log!(self, "resume version:{i}");
                min_error_cost = self.stack.error_cost(i);
                let lookahead = self.stack.resume(i);
                self.handle_error(language, i, lookahead);
                has_unpaused_version = true;
            } else {
                self.stack.remove_version(i, self.lexer.hold.get());
                made_changes = true;
                count -= 1;
                continue;
            }
            i += 1;
        }
        if made_changes {
            log!(self, "condense");
        }
        min_error_cost
    }

    /// `ts_parser__balance_subtree`.
    fn balance(&mut self, language: &Tables) -> Result<(), Stopped> {
        // The caller of the callback can count the steps, so go everywhere then.
        let must_count = self.options.progress_callback.is_some();
        // Where whole stretches came from the old tree, the left side can be
        // shorter than its depth. C would take the elements apart then.
        let only_lists = !self.exact_reuse && !self.old_tree.is_null();
        // After a stop, go on where it was.
        if !self.canceled_balancing {
            self.balance_rest = None;
            self.balance_stack.clear();
            let (tree, form, start) = (self.finished_tree, Form::Unknown, 0);
            push_to_balance(&mut self.balance_stack, ToBalance { tree, form, start });
        }
        while let Some(&ToBalance { tree, form, start }) = self.balance_stack.last() {
            self.check_progress(None, 1)?;
            if tree.repeat_depth() > 0
                && form != Form::Balanced
                && let (Some(first), Some(last)) = (tree.children().first(), tree.children().last())
            {
                let (first, last) = (first.repeat_depth(), last.repeat_depth());
                let mut count = first.saturating_sub(last) / 2;
                // After a stop here C computes this again, and can go too far.
                if let Some(rest) = self.balance_rest.take() {
                    count = rest;
                }
                while count > 0 {
                    self.lexer.hold.get();
                    compress(tree, count, language, only_lists && form == Form::Unknown);
                    let result = self.check_progress(None, (count >> 4).max(1));
                    count /= 2;
                    if count == 0 || result.is_err() {
                        self.lexer.hold.get();
                        summarize_stale(tree, language, &mut self.balance_stack);
                    }
                    if result.is_err() {
                        if self.is_after_edit {
                            self.balance_rest = Some(count);
                        } else {
                            self.is_from_start = false;
                        }
                    }
                    result?;
                }
            }
            self.balance_stack.pop();
            // A part that is balanced already can begin with an element.
            let is_part = form != Form::Unknown || tree.is_part_of(tree.symbol());
            let arena = self.lexer.hold.get();
            let mut next_start = start;
            // SAFETY: only nodes with one reference are in `balance_stack`, and
            // the lock is held.
            for child in unsafe { tree.children_mut() } {
                let start = next_start;
                if only_lists {
                    next_start = start.wrapping_add(child.total_bytes());
                }
                let is_inner = is_part && child.symbol() == tree.symbol();
                let is_particular = only_lists
                    && child.child_count() > 0
                    && child.flags() & flag::PARTICULAR != 0
                    && child.has_one_reference();
                let mut form = if is_inner { form } else { Form::Unknown };
                if is_particular && !is_inner && child.symbol() == SYM_ERROR_REPEAT {
                    // Nothing in it comes from a node of the old tree.
                    form = Form::Linear;
                } else if is_particular && !is_inner && child.is_part_of(child.symbol()) {
                    let old = find_list(self.old_tree, start, child.symbol());
                    let same = old
                        .filter(|_| !must_count)
                        .and_then(|old| shape::like(*child, old, language.lang(), arena));
                    if let Some(same) = same {
                        child.release(arena);
                        *child = same;
                        form = Form::Balanced;
                    } else {
                        linearize(child, language, arena);
                        form = Form::Linear;
                    }
                }
                if must_count || is_particular || child.flags() & flag::UNBALANCED != 0 {
                    let tree = *child;
                    push_to_balance(&mut self.balance_stack, ToBalance { tree, form, start });
                }
            }
        }
        Ok(())
    }

    /// `ts_parser_has_outstanding_parse`.
    fn has_outstanding_parse(&mut self) -> bool {
        self.canceled_balancing
            || !self.scanner_payload().is_null()
            || self.stack.state(0) != 1
            || self.stack.node_count_since_error(0) != 0
    }

    /// Keep what is needed to go on after a stop.
    ///
    /// C begins with the first version again, and may read the token again in
    /// another state. That can change the tree if the text has mistakes. A parse
    /// from the start does the same here, and the tree remembers it. After an
    /// edit the parser goes on where it was.
    fn keep_place(
        &mut self,
        language: &Tables,
        version: Version,
        allow_node_reuse: bool,
        before: u32,
    ) {
        let Some(mut pending) = self.stopped_at.take() else {
            return;
        };
        if self.is_after_edit {
            self.paused = Some(Paused {
                version,
                allow_node_reuse,
                before,
                pending,
            });
            return;
        }
        let position = self.stack.position(version).bytes;
        let token = self.cached_token(
            language,
            self.stack.state(version),
            position,
            self.stack.last_external_token(version),
            &mut pending.entry,
        );
        self.is_from_start &= self.stack.version_count() == 1
            && !self.is_behind(position)
            && token == pending.lookahead;
        let arena = self.lexer.hold.get();
        token.release(arena);
        pending.lookahead.release(arena);
    }

    fn forget_place(&mut self) {
        if let Some(paused) = self.paused.take() {
            paused.pending.lookahead.release(self.lexer.hold.get());
        }
    }

    /// `ts_parser_reset`.
    fn reset(&mut self) {
        self.destroy_scanner();
        self.reusable_node.clear();
        self.is_list_on = false;
        self.lexer.reset(Length::ZERO);
        let arena = self.lexer.hold.get();
        self.stack.clear(arena);
        std::mem::take(&mut self.old_tree).release(arena);
        std::mem::take(&mut self.finished_tree).release(arena);
        self.set_cached_token(0, Subtree::NULL, Subtree::NULL);
        self.forget_place();
        self.is_lost = false;
        self.fork_reach = 0;
        self.edits.clear();
        self.fork_low = u32::MAX;
        self.checked_state = Subtree::NULL;
        self.scan_count = 0;
        self.check_count = 0;
        self.did_miss_memory = false;
        self.balance_stack.clear();
        self.accept_count = 0;
        self.has_error = false;
        self.canceled_balancing = false;
        self.options = NO_OPTIONS;
        self.parse_state.payload = null_mut();
        self.parse_state.current_byte_offset = 0;
        self.parse_state.has_error = false;
        self.lexer.hold.replace(SharedArena::default());
    }

    /// `ts_parser_parse`. `None` if the caller stopped it or if something is
    /// missing.
    fn parse(&mut self, old_tree: Option<&TSTree>, input: TSInput) -> Option<Box<TSTree>> {
        let language = self.language.clone()?;
        let language = &*language;
        input.read?;
        if old_tree.is_some_and(|tree| tree.language != language.as_ptr()) {
            return None;
        }
        self.lexer.set_input(input);
        self.operation_count = 0;
        if self.has_outstanding_parse() {
            if !self.is_after_edit {
                // C forgets them too.
                self.included_range_differences.clear();
                self.included_range_difference_index = 0;
            }
            log!(self, "resume_parsing");
        } else {
            self.forget_place();
            self.included_range_differences.clear();
            self.included_range_difference_index = 0;
            self.is_after_edit = old_tree.is_some() && !self.exact_reuse;
            self.is_from_start = old_tree.is_none() || !self.exact_reuse;
            self.begin(language, old_tree);
        }
        self.early_scans = if self.is_after_edit {
            u32::MAX
        } else {
            language.new_scans()
        };
        let mut result = self.run(language);
        self.learn_from_scans(language);
        if result.is_ok() && !self.old_tree.is_null() && self.must_start_again() {
            self.start_again(language, input);
            result = self.run(language);
        }
        self.lexer.clear_input();
        self.lexer.hold.unlock();
        let Ok(()) = result else {
            return None;
        };
        log!(self, "done");
        let mut tree = TSTree::new(
            std::mem::take(&mut self.finished_tree),
            language.lang(),
            self.lexer.ranges.clone(),
            self.lexer.hold.shared().clone(),
        );
        tree.is_from_start = self.is_from_start;
        tree.is_exact = self.exact_reuse;
        self.reset();
        Some(Box::new(tree))
    }

    fn begin(&mut self, language: &Tables, old_tree: Option<&TSTree>) {
        self.create_scanner(language);
        let Some(old_tree) = old_tree else {
            self.reusable_node.clear();
            log!(self, "new_parse");
            return;
        };
        // After an early stop, something may still be in the other arena.
        let arena = self.lexer.hold.get();
        self.stack.clear(arena);
        std::mem::take(&mut self.old_tree).release(arena);
        self.set_cached_token(0, Subtree::NULL, Subtree::NULL);
        self.lexer.hold.replace(old_tree.arena.clone());
        let nodes = old_tree.root.visible_descendant_count();
        if self.must_start_again()
            || !self.exact_reuse
                && (!old_tree.is_useful() || self.lexer.hold.get().is_outgrown(nodes))
        {
            self.lexer.hold.replace(SharedArena::default());
            self.reusable_node.clear();
            log!(self, "new_parse");
            return;
        }
        let arena = self.lexer.hold.get();
        arena.expect_edits(nodes);
        old_tree.root.retain(arena);
        self.old_tree = old_tree.root;
        self.edits.clone_from(&old_tree.edits);
        self.included_range_differences =
            included_range_differences(&old_tree.included_ranges, &self.lexer.ranges);
        self.reusable_node.reset(old_tree.root);
        // A logger gets to see what C does.
        self.is_list_on = !self.exact_reuse
            && self.included_range_differences.is_empty()
            && self.lexer.logger.log.is_none();
        log!(self, "parse_after_edit");
        if self.lexer.logger.log.is_some() {
            for range in self.included_range_differences.clone() {
                let (start, end) = (range.start_byte, range.end_byte);
                log!(self, "different_included_range {start} - {end}");
            }
        }
    }

    /// Whether the old tree does not tell what the scanner would do.
    fn must_start_again(&mut self) -> bool {
        !self.exact_reuse && (self.is_lost || self.has_forgetful_scanner())
    }

    /// Whether the scanner does not save all that it knows, at least in the
    /// trees of this arena.
    fn has_forgetful_scanner(&mut self) -> bool {
        self.did_miss_memory
            || self.lexer.hold.get().has_forgetful_scanner
            || (self.language.as_ref()).is_some_and(|language| language.has_forgetful_scanner())
    }

    /// Keep for later what the scans of this parse told.
    fn learn_from_scans(&mut self, language: &Tables) {
        language.count_scans(self.scan_count);
        let arena = self.lexer.hold.get();
        if std::mem::take(&mut self.did_miss_memory) && !arena.has_forgetful_scanner {
            // The states alone do not show it. It can happen in any text.
            arena.has_forgetful_scanner = true;
            language.set_forgetful_scanner();
        }
    }

    /// Drop the new tree, and parse without the old one.
    fn start_again(&mut self, language: &Tables, input: TSInput) {
        let options = std::mem::replace(&mut self.options, NO_OPTIONS);
        let payload = self.parse_state.payload;
        self.reset();
        self.options = options;
        self.parse_state.payload = payload;
        self.included_range_differences.clear();
        self.lexer.set_input(input);
        self.begin(language, None);
    }

    /// The main loop of `ts_parser_parse`.
    fn run(&mut self, language: &Tables) -> Result<(), Stopped> {
        self.can_remember = self.lexer.is_plain();
        let mut position = 0;
        let mut paused = self.paused.take();
        if paused.is_none() {
            self.last_position = 0;
        }
        let mut version = paused.as_ref().map_or(0, |paused| paused.version);
        while !self.canceled_balancing {
            while version < self.stack.version_count() {
                let allow_node_reuse = (paused.as_ref())
                    .map_or(self.stack.version_count() == 1, |paused| {
                        paused.allow_node_reuse
                    });
                while self.stack.is_active(version) {
                    log!(
                        self,
                        "process version:{version}, version_count:{}, state:{}, row:{}, col:{}",
                        self.stack.version_count(),
                        self.stack.state(version),
                        self.stack.position(version).extent.row,
                        self.stack.position(version).extent.column
                    );
                    let mut before = self.stack.position(version).bytes;
                    let result = if let Some(paused) = paused.take() {
                        before = paused.before;
                        self.process(language, version, paused.pending)
                    } else if allow_node_reuse && self.can_run_flat() {
                        let result = self.run_flat(language);
                        before = self.stack.position(version).bytes;
                        result.and_then(|pending| self.process(language, version, pending))
                    } else {
                        self.advance(language, version, allow_node_reuse)
                    };
                    if result.is_err() {
                        self.keep_place(language, version, allow_node_reuse, before);
                        return result;
                    }
                    // Stop this version when it is further than any other, and
                    // those after the first also when they moved as far.
                    position = self.stack.position(version).bytes;
                    if position > self.last_position
                        || version > 0 && position == self.last_position && position > before
                    {
                        self.last_position = position;
                        break;
                    }
                }
                version += 1;
            }
            version = 0;
            let version_count = self.stack.version_count();
            let min_error_cost = self.condense_stack(language);
            if self.fork_reach > 0 && self.stack.version_count() == 1 {
                let arena = self.lexer.hold.get();
                self.stack.extend_lookahead(self.fork_reach, arena);
                self.fork_reach = 0;
            }
            if self.fork_low != u32::MAX && self.stack.version_count() == 1 {
                self.stack.mark_rivals(self.fork_low);
                self.fork_low = u32::MAX;
            }
            // No version can beat the tree that is there. Without the stack
            // nobody else refers to its nodes, so they can be balanced.
            if !self.finished_tree.is_null() && self.finished_tree.error_cost() < min_error_cost {
                self.stack.clear(self.lexer.hold.get());
                break;
            }
            while let Some(range) =
                (self.included_range_differences).get(self.included_range_difference_index)
                && range.end_byte <= position
            {
                self.included_range_difference_index += 1;
            }
            if version_count == 0 {
                break;
            }
        }
        self.canceled_balancing = match self.balance(language) {
            Ok(()) => false,
            Err(_) => true,
        };
        if self.canceled_balancing {
            return Err(Stopped);
        }
        Ok(())
    }
}

/// As `LOG_LOOKAHEAD` writes the name of a token.
fn escape(name: &str) -> String {
    let mut text = String::new();
    for letter in name.chars() {
        match letter {
            '\t' => text.push_str("\\t"),
            '\n' => text.push_str("\\n"),
            '\u{b}' => text.push_str("\\v"),
            '\u{c}' => text.push_str("\\f"),
            '\r' => text.push_str("\\r"),
            '\\' => text.push_str("\\\\"),
            _ => text.push(letter),
        }
    }
    text
}

/// What is known about a part of a repetition, or a node that is none.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Unknown,
    /// As right after a parse from the start, see [`linearize`].
    Linear,
    /// As after all steps of [`TSParser::balance`], see [`shape::like`].
    Balanced,
}

/// A node that is still to balance.
#[derive(Clone, Copy)]
struct ToBalance {
    tree: Subtree,
    form: Form,
    /// Where it begins, if there is an old tree.
    start: u32,
}

fn push_to_balance(stack: &mut Vec<ToBalance>, node: ToBalance) {
    if node.tree.child_count() > 0 && node.tree.has_one_reference() {
        stack.push(node);
    }
}

/// The repetition of this symbol in the old tree that begins here, if the edits
/// before gave it the shape of a parse from the start.
fn find_list(root: Subtree, start: u32, symbol: TSSymbol) -> Option<Subtree> {
    let (mut tree, mut tree_start) = (root, 0u32);
    while !tree.is_null() {
        if tree_start == start && tree.flags() & flag::PARTICULAR != 0 && tree.is_part_of(symbol) {
            return Some(tree);
        }
        let next = tree.children().iter().find(|child| {
            let end = tree_start.saturating_add(child.total_bytes());
            let is_there = end > start;
            if !is_there {
                tree_start = end;
            }
            is_there
        });
        tree = next.copied()?;
        if tree_start > start {
            return None;
        }
    }
    None
}

/// Put the parts of a repetition together as they are right after a parse from
/// the start: each one has all that is before it as its first child. So the
/// balanced list does not depend on the edits before. `root` is in a node that
/// has one reference, as it has itself.
fn linearize(root: &mut Subtree, language: &Tables, arena: &mut Arena) {
    enum Step {
        Visit(Subtree),
        Pass(Subtree),
    }
    let symbol = root.symbol();
    let (mut parts, mut elements) = (Vec::new(), Vec::new());
    let mut steps = vec![Step::Visit(*root)];
    while let Some(step) = steps.pop() {
        match step {
            Step::Visit(tree) if tree.is_part_of(symbol) => {
                let tree = tree.make_mut(arena);
                if let (Some(&first), Some(&last)) =
                    (tree.children().first(), tree.children().last())
                {
                    steps.extend([Step::Visit(last), Step::Pass(tree), Step::Visit(first)]);
                }
            }
            Step::Visit(tree) => elements.push(tree),
            Step::Pass(tree) => parts.push(tree),
        }
    }
    // The root comes last. What is in the middle of a part stays at its place.
    if let (Some(place), Some(&last)) = (parts.iter().position(|part| *part == *root), parts.last())
        && last != *root
    {
        let (new_root, new_part) = swap_middles(*root, last, arena);
        *root = new_root;
        if let Some(part) = parts.get_mut(place) {
            *part = new_part;
        }
        if let Some(part) = parts.last_mut() {
            *part = new_root;
        }
    }
    let Some(&start) = parts.first() else {
        return;
    };
    let (state, is_rival) = if start.is_list() {
        (start.list_state(), start.is_rival())
    } else {
        (STATE_NONE, true)
    };
    let mut elements = elements.into_iter();
    let mut before = elements.next().unwrap_or_default();
    for (part, element) in parts.into_iter().zip(elements) {
        // SAFETY: each part has one reference, and the caller has the lock.
        unsafe {
            if let [first, .., last] = part.children_mut() {
                (*first, *last) = (before, element);
            }
            let header = part.header_mut();
            if header.flags & flag::LIST != 0 {
                header.parse_state = state;
                header.flags &= !flag::RIVAL;
                header.flags |= flag::RIVAL * u16::from(is_rival);
            }
            part.summarize_children(language.lang());
        }
        before = part;
    }
}

/// Two parts of a list which have changed places, without the children in
/// their middle. Takes over the only references to them. Their first and last
/// children are not right.
fn swap_middles(one: Subtree, other: Subtree, arena: &mut Arena) -> (Subtree, Subtree) {
    // SAFETY: nobody else uses the parts, and the caller has the lock.
    unsafe {
        let (children, others) = (one.children_mut(), other.children_mut());
        if children.len() == others.len() {
            children.swap_with_slice(others);
            return (one, other);
        }
        let (new_one, new_other) = (
            one.with_children(others, arena),
            other.with_children(children, arena),
        );
        one.free_alone(arena);
        other.free_alone(arena);
        (new_one, new_other)
    }
}

/// `ts_subtree_compress`: make a list that leans to the left less deep.
fn compress(tree: Subtree, count: u32, language: &Tables, only_lists: bool) {
    let symbol = tree.symbol();
    let can_change = |tree: Subtree| {
        tree.child_count() >= 2
            && tree.has_one_reference()
            && tree.symbol() == symbol
            && (!only_lists
                || (tree.children().first()).is_some_and(|child| child.symbol() == symbol))
    };
    let mut tree = tree;
    for _ in 0..count {
        if !can_change(tree) {
            break;
        }
        let first_child = |tree: Subtree| {
            let child = tree.children().first().copied();
            child.filter(|child| can_change(*child))
        };
        let Some(child) = first_child(tree) else {
            break;
        };
        let Some(grandchild) = first_child(child) else {
            break;
        };
        // `child` begins after the first part of `grandchild` then.
        let state = match grandchild.children().last() {
            _ if !child.is_list() || !grandchild.is_list() => STATE_NONE,
            Some(part) if part.child_count() > 0 => part.list_state(),
            _ => match grandchild.list_state() {
                STATE_NONE => STATE_NONE,
                state => language.next_state(state, symbol),
            },
        };
        let is_rival = (grandchild.children().last())
            .is_none_or(|part| part.child_count() == 0 || part.is_rival());
        // SAFETY: each of the nodes has one reference, from the node above it,
        // and the caller has the lock. The borrows do not overlap.
        unsafe {
            if let Some(first) = tree.children_mut().first_mut()
                && let Some(middle) = child.children_mut().first_mut()
                && let Some(last) = grandchild.children_mut().last_mut()
            {
                *first = grandchild;
                *middle = *last;
                *last = child;
            }
        }
        // SAFETY: as above.
        unsafe {
            if state != STATE_NONE {
                let header = child.header_mut();
                header.parse_state = state;
                header.flags &= !flag::RIVAL;
                header.flags |= u16::from(is_rival) * flag::RIVAL;
            } else {
                // Others keep their state, as in C, although this one begins at
                // another place now.
                if !child.is_list() {
                    child.header_mut().flags |= flag::RIVAL;
                }
                for changed in [child, grandchild]
                    .into_iter()
                    .filter(|node| node.is_list())
                {
                    changed.header_mut().flags &= !flag::LIST;
                    changed.header_mut().parse_state = STATE_NONE;
                }
            }
        }
        for changed in [tree, child, grandchild] {
            // SAFETY: as above.
            unsafe { changed.header_mut() }.flags |= flag::STALE;
        }
        tree = grandchild;
    }
}

/// The first token of a node.
fn first_leaf(tree: Subtree) -> Subtree {
    let mut leaf = tree;
    while let Some(&child) = leaf.children().first() {
        leaf = child;
    }
    leaf
}

/// Whether the lexer passed over an empty token before one of the first tokens of
/// the node, up to the first one that is not empty.
fn has_passed_over(tree: Subtree) -> bool {
    let mut rest = vec![std::slice::from_ref(&tree)];
    while let Some(trees) = rest.pop() {
        let Some((first, others)) = trees.split_first() else {
            continue;
        };
        rest.push(others);
        if first.child_count() > 0 {
            rest.push(first.children());
        } else if first.is_rival() || first.total_bytes() > 0 {
            return first.is_rival();
        }
    }
    false
}

/// Whether there is only one thing to do for a node from the old tree: what its
/// first token leads to.
fn is_simple(entry: TableEntry) -> bool {
    match action_of(entry.as_slice()) {
        Action::Shift { is_extra, .. } => !is_extra,
        Action::Reduce { .. } => true,
        Action::Other => false,
    }
}

/// Whether a node, which begins in a state, is a stretch of a repetition. That
/// can be a single element: the tables leave out the rule that makes a
/// repetition from that, so it leads to the same state.
fn is_stretch(language: &Tables, (symbol, state): Before, repetition: TSSymbol) -> bool {
    symbol == repetition || {
        let next_state = language.next_state(state, repetition);
        symbol != 0 && next_state != 0 && language.next_state(state, symbol) == next_state
    }
}

/// The children of a node that begins in this state, with the states in which
/// they begin.
fn with_states(
    language: &Tables,
    tree: Subtree,
    state: TSStateId,
) -> impl DoubleEndedIterator<Item = (Subtree, TSStateId)> {
    let mut state = state;
    let children = tree.children().iter().map(|&child| {
        let before = state;
        if !child.is_extra() {
            state = language.next_state(state, child.symbol());
        }
        (child, before)
    });
    children.collect::<Vec<_>>().into_iter()
}

/// Whether a node that begins in this state joins two stretches of a repetition,
/// and was made when there was only one version. Several versions can join their
/// stretches in another order than from left to right.
fn is_join(language: &Tables, tree: Subtree, state: TSStateId) -> bool {
    let is_sure = tree.is_list() || tree.parse_state() != STATE_NONE;
    if !is_sure || tree.is_visible() || tree.child_count() < 2 {
        return false;
    }
    let symbol = tree.symbol();
    let mut parts = with_states(language, tree, state).filter(|(child, _)| !child.is_extra());
    let mut is_part = || {
        (parts.next())
            .is_some_and(|(child, state)| is_stretch(language, (child.symbol(), state), symbol))
    };
    is_part() && is_part() && parts.next().is_none()
}

/// Whether a reduction makes this node from its children.
fn is_reduction_to(tree: Subtree, action: ReduceAction, fragile: Fragile) -> bool {
    let children = tree.children();
    let count = children.iter().filter(|child| !child.is_extra()).count();
    if action.symbol != tree.symbol()
        || usize::from(action.child_count) != count
        || action.production_id != tree.production_id()
        || fragile != Fragile::No && tree.is_visible()
    {
        return false;
    }
    let inside = (children.iter()).fold(0i32, |sum, child| {
        sum.wrapping_add(child.dynamic_precedence())
    });
    inside.wrapping_add(action.dynamic_precedence.into()) == tree.dynamic_precedence()
}

/// Where to go back to if some of these nodes, each the last child of the one
/// before, do not come from a single way: to a node that began when there was
/// only one. It is that child of the last one of so many of the nodes, or the
/// first of the nodes if that number is zero.
fn way_back(edge: &[EdgeNode]) -> Option<(usize, usize)> {
    let is_good = |tree: &Subtree| !tree.is_rival() && tree.total_bytes() > 0;
    let unsure = (edge.iter())
        .position(|node| node.tree.parse_state() == STATE_NONE && !node.tree.is_list())?;
    let (parents, rest) = edge.split_at_checked(unsure)?;
    let mut inner = rest.first()?.tree;
    for (number, parent) in parents.iter().enumerate().rev() {
        let (_, others) = parent.tree.children().split_last()?;
        if is_good(&inner) {
            return Some((number + 1, others.len()));
        }
        let place = (others.iter())
            .rposition(|child| child.child_count() > 0 && !child.is_extra() && is_good(child));
        if let Some(place) = place {
            return Some((number + 1, place));
        }
        inner = parent.tree;
    }
    Some((0, 0))
}

/// The nodes on the right edge of a node that the parser puts into a stack in
/// `state`, and the state behind the last token. `before` is the symbol of the
/// node before it.
fn right_edge(
    language: &Tables,
    state: TSStateId,
    before: Before,
    tree: Subtree,
    edge: &mut Vec<EdgeNode>,
) -> Option<TSStateId> {
    edge.clear();
    let (mut tree, mut state, mut before) = (tree, state, before);
    loop {
        let symbol = tree.symbol();
        let (mut first, mut child_before, mut last) = ((0, 0), (0, 0), (0, 0));
        let (mut count, mut last_child, mut end_state) = (0, Subtree::NULL, state);
        for &child in tree.children() {
            if child.is_extra() {
                continue;
            }
            if child.is_error() || child.symbol() == SYM_ERROR_REPEAT {
                return None;
            }
            child_before = last;
            last = (child.symbol(), end_state);
            if count == 0 {
                first = last;
            }
            count += 1;
            end_state = language.next_state(end_state, child.symbol());
            last_child = child;
        }
        if last_child.is_null() {
            return None;
        }
        let is_join = count == 2
            && is_stretch(language, first, symbol)
            && is_stretch(language, last, symbol)
            && !tree.is_visible();
        let mut child_state = last.1;
        if is_join && is_stretch(language, before, symbol) {
            // The parser joins an element with those before it at once, so all
            // but the very first one begin in the same state.
            child_before = before;
            child_state = state;
            end_state = language.next_state(state, symbol);
        }
        edge.push(EdgeNode {
            tree,
            end_state,
            is_join,
        });
        if last_child.child_count() == 0 {
            return Some(end_state);
        }
        (tree, state, before) = (last_child, child_state, child_before);
    }
}

/// Compute the facts of all nodes that [`compress`] changed, from below. C does
/// that after each step for some of them, but only the last result counts. Each
/// changed node is the first or the last child of another one or of `tree`.
fn summarize_stale(tree: Subtree, language: &Tables, stack: &mut Vec<ToBalance>) {
    let to_balance = |tree| ToBalance {
        tree,
        form: Form::Unknown,
        start: 0,
    };
    let initial_size = stack.len();
    let is_stale = |tree: &&Subtree| !tree.is_inline() && tree.header().flags & flag::STALE != 0;
    if is_stale(&&tree) {
        stack.push(to_balance(tree));
    }
    while stack.len() > initial_size {
        let Some(&ToBalance { tree, .. }) = stack.last() else {
            break;
        };
        let children = tree.children();
        let first = children.first().filter(is_stale);
        if let Some(&child) = first.or_else(|| children.last().filter(is_stale)) {
            stack.push(to_balance(child));
            continue;
        }
        stack.pop();
        // SAFETY: `compress` only changes nodes with one reference, and the
        // caller has the lock.
        unsafe { tree.summarize_children(language.lang()) };
    }
}

// The C interface. A `self_` pointer comes from `ts_parser_new`, and the
// caller does not use the parser from two threads at a time.

/// `ts_parser_new`.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub extern "C" fn ts_parser_new() -> *mut TSParser {
    Box::into_raw(Box::new(TSParser::new()))
}

/// `ts_parser_delete`.
///
/// # Safety
///
/// The parser comes from [`ts_parser_new`] or is null. Nobody uses it again.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_delete(self_: *mut TSParser) {
    if !self_.is_null() {
        // SAFETY: see above.
        let mut parser = unsafe { Box::from_raw(self_) };
        parser.reset();
    }
}

/// Not in Tree-sitter: see [`TSParser::set_exact_reuse`].
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_exact_reuse(self_: *mut TSParser, exact: bool) {
    // SAFETY: see above.
    unsafe { &mut *self_ }.set_exact_reuse(exact);
}

/// `ts_parser_language`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_language(self_: *const TSParser) -> *const TSLanguage {
    // SAFETY: see above.
    (unsafe { &*self_ }.language.as_ref()).map_or(null(), |tables| tables.as_ptr())
}

/// `ts_parser_set_language`.
///
/// # Safety
///
/// The parser is valid. The language is null or valid as long as the parser and
/// its trees.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_language(
    self_: *mut TSParser,
    language: *const TSLanguage,
) -> bool {
    // SAFETY: see above.
    let parser = unsafe { &mut *self_ };
    parser.reset();
    parser.lex_tables = (None, None);
    let old_language = parser.language.take();
    if language.is_null() {
        parser.memo.clear();
        return true;
    }
    // SAFETY: see above.
    let language = unsafe { Lang::new(language) };
    let versions = TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION..=TREE_SITTER_LANGUAGE_VERSION;
    if !versions.contains(&language.abi_version()) || language.lex_fn().is_none() {
        parser.memo.clear();
        return false;
    }
    let tables = Tables::of(language);
    if old_language.is_none_or(|old| !Arc::ptr_eq(&old, &tables)) {
        parser.memo.clear();
        parser.checked_changes.fill(0);
    }
    parser.language = Some(tables);
    true
}

/// `ts_parser_logger`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_logger(self_: *const TSParser) -> TSLogger {
    // SAFETY: see above.
    unsafe { &*self_ }.lexer.logger
}

/// `ts_parser_set_logger`.
///
/// # Safety
///
/// The parser is valid, and the logger stays valid until another one is set.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_logger(self_: *mut TSParser, logger: TSLogger) {
    // SAFETY: see above.
    unsafe { &mut *self_ }.lexer.set_logger(logger);
}

/// `ts_parser_print_dot_graphs`. This library writes no graphs. As in C, the
/// file now belongs to the parser, which closes it.
///
/// # Safety
///
/// The parser is valid. The file is open and nobody else closes it, or the
/// number is negative.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_print_dot_graphs(self_: *mut TSParser, fd: Fd) {
    let _ = self_;
    #[cfg(unix)]
    if fd >= 0 {
        use std::os::fd::{FromRawFd, OwnedFd};
        // SAFETY: see above.
        drop(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    #[cfg(not(unix))]
    let _ = fd;
}

/// `ts_parser_set_included_ranges`.
///
/// # Safety
///
/// The parser is valid, and `ranges` leads to `count` ranges.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_included_ranges(
    self_: *mut TSParser,
    ranges: *const TSRange,
    count: u32,
) -> bool {
    let ranges = if count == 0 || ranges.is_null() {
        &[]
    } else {
        // SAFETY: see above.
        unsafe { std::slice::from_raw_parts(ranges, count as usize) }
    };
    // SAFETY: see above.
    unsafe { &mut *self_ }.lexer.set_ranges(ranges)
}

/// `ts_parser_included_ranges`.
///
/// # Safety
///
/// The parser is valid, and `count` can be written to.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_included_ranges(
    self_: *const TSParser,
    count: *mut u32,
) -> *const TSRange {
    // SAFETY: see above.
    unsafe {
        let ranges = &(&(*self_)).lexer.ranges;
        count.write(ranges.len() as u32);
        ranges.as_ptr()
    }
}

/// `ts_parser_reset`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_reset(self_: *mut TSParser) {
    // SAFETY: see above.
    unsafe { &mut *self_ }.reset();
}

/// `ts_parser_parse`.
///
/// # Safety
///
/// The parser is valid, `old_tree` is null or valid, and the functions of the
/// input give valid text.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_parse(
    self_: *mut TSParser,
    old_tree: *const TSTree,
    input: TSInput,
) -> *mut TSTree {
    // SAFETY: see above.
    let (parser, old_tree) = unsafe { (&mut *self_, old_tree.as_ref()) };
    parser
        .parse(old_tree, input)
        .map_or(null_mut(), Box::into_raw)
}

/// `ts_parser_parse_with_options`.
///
/// # Safety
///
/// As for [`ts_parser_parse`], and the callback can be called.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_parse_with_options(
    self_: *mut TSParser,
    old_tree: *const TSTree,
    input: TSInput,
    parse_options: TSParseOptions,
) -> *mut TSTree {
    // SAFETY: see above.
    unsafe {
        (*self_).options = parse_options;
        (*self_).parse_state.payload = parse_options.payload;
        let result = ts_parser_parse(self_, old_tree, input);
        (*self_).options = NO_OPTIONS;
        result
    }
}

/// `ts_parser_set_wasm_store`. There are no such stores without the feature, so
/// the parser only keeps the pointer.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_wasm_store(self_: *mut TSParser, store: *mut c_void) {
    // SAFETY: see above.
    unsafe { &mut *self_ }.wasm_store = store;
}

/// `ts_parser_take_wasm_store`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_take_wasm_store(self_: *mut TSParser) -> *mut c_void {
    // SAFETY: see above.
    std::mem::replace(&mut unsafe { &mut *self_ }.wasm_store, null_mut())
}

/// `TSStringInput`.
pub(crate) struct StringInput {
    pub(crate) text: *const c_char,
    pub(crate) length: u32,
}

impl StringInput {
    /// The input, which reads from this place for as long as it is in use.
    pub(crate) fn as_input(&mut self, encoding: TSInputEncoding) -> TSInput {
        TSInput {
            payload: (&raw mut *self).cast(),
            read: Some(read_string),
            encoding,
            decode: None,
        }
    }
}

/// `ts_string_input_read`.
unsafe extern "C" fn read_string(
    payload: *mut c_void,
    byte: u32,
    _: TSPoint,
    length: *mut u32,
) -> *const c_char {
    // SAFETY: the payload is a `StringInput` during the whole parse, and the
    // text has that length.
    unsafe {
        let input = &*payload.cast::<StringInput>();
        let left = input.length.saturating_sub(byte);
        length.write(left);
        if left == 0 {
            return c"".as_ptr();
        }
        input.text.add(byte as usize)
    }
}

/// `ts_parser_parse_string`.
///
/// # Safety
///
/// As for [`ts_parser_parse`], and `string` has `length` bytes.
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_parse_string(
    self_: *mut TSParser,
    old_tree: *const TSTree,
    string: *const c_char,
    length: u32,
) -> *mut TSTree {
    // SAFETY: see above.
    unsafe { ts_parser_parse_string_encoding(self_, old_tree, string, length, ENCODING_UTF8) }
}

/// `ts_parser_parse_string_encoding`.
///
/// # Safety
///
/// As for [`ts_parser_parse_string`].
#[cfg_attr(adze_engine_capi, unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_parse_string_encoding(
    self_: *mut TSParser,
    old_tree: *const TSTree,
    string: *const c_char,
    length: u32,
    encoding: TSInputEncoding,
) -> *mut TSTree {
    let mut input = StringInput {
        text: string,
        length,
    };
    let input = input.as_input(encoding);
    // SAFETY: see above. The payload lives until the end of the call.
    unsafe { ts_parser_parse(self_, old_tree, input) }
}

#[cfg(test)]
mod tests;

/// Have a new scanner that knows what was saved with this token do something.
/// Returns the length of what it saves then. `None` if the scanner cannot save
/// or if `action` returns false.
fn with_new_scanner(
    language: &Tables,
    token: Subtree,
    buffer: &mut [u8; TREE_SITTER_SERIALIZATION_BUFFER_SIZE],
    action: impl FnOnce(*mut c_void) -> bool,
) -> Option<usize> {
    let functions = language.external_scanner();
    let (create, destroy) = (functions.create?, functions.destroy?);
    let (serialize, deserialize) = (functions.serialize?, functions.deserialize?);
    let saved = token.scanner_state().map(ScannerState::bytes);
    let (data, size) = saved.map_or((null(), 0), |bytes| (bytes.as_ptr(), bytes.len()));
    // SAFETY: the scanner is new, the bytes come from `serialize`, and the
    // buffer has the size that the interface promises.
    unsafe {
        let scanner = create();
        deserialize(scanner, data.cast(), size as u32);
        let length = action(scanner).then(|| serialize(scanner, buffer.as_mut_ptr().cast()));
        destroy(scanner);
        length.map(|length| length as usize)
    }
}
